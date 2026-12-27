//! 并行扫描资料根目录，将结果交给主库的专用写线程。
mod discover;
mod error;
mod ingest;
mod listing;
mod reconcile;
pub(crate) use listing::{linked, valid as valid_relative};

pub use crate::db::repo::scans::{ScanMode, ScanOutcome, ScanStats};
use crate::{
    db::{
        repo::{
            folders, roots,
            scans::{self, ScanIssue},
            RootId, ScanRunId, VolumeId,
        },
        LibraryDb, MAX_BATCH_SIZE,
    },
    error::{DbError, ErrorCode},
};
pub use error::ScanError;
use rayon::ThreadPool;
use rusqlite::Transaction;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub struct ScanRequest {
    pub root_id: RootId,
    pub root_path: PathBuf,
    pub mode: ScanMode,
    pub threads: usize,
    pub subtree: Option<String>,
    /// 已解析根目录所属的卷序列号，在扫描开始和发布前核对。
    pub expected_serial: Option<u32>,
}
#[derive(Debug, Clone)]
pub struct ScanProgress {
    pub root_id: RootId,
    pub mode: ScanMode,
    pub phase: &'static str,
    pub dirs_done: usize,
    pub dirs_total: Option<usize>,
    pub editions_found: usize,
}
#[derive(Debug)]
pub struct ScanSummary {
    pub scan_id: ScanRunId,
    pub root_id: RootId,
    pub mode: ScanMode,
    pub status: ScanOutcome,
    pub duration_ms: i64,
    pub stats: ScanStats,
    pub files_listed: usize,
    pub unsupported_archives: usize,
}

fn now() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}
fn issue(path: &str, code: ErrorCode) -> ScanIssue {
    ScanIssue {
        rel_path: path.into(),
        code,
        detail: None,
    }
}

struct Session<'a> {
    defer_fingerprints: bool,
    db: &'a LibraryDb,
    req: &'a ScanRequest,
    cancel: &'a AtomicBool,
    can_publish: Option<&'a PublishGuard>,
    progress: &'a dyn Fn(ScanProgress),
    original_path: &'a Path,
    serial_of: &'a dyn Fn(&Path) -> Result<u32, benzi_platform::PlatformError>,
    last: Option<Instant>,
    pool: ThreadPool,
    summary: ScanSummary,
    volume: VolumeId,
    found: usize,
}
impl Session<'_> {
    fn check_volume(&self) -> Result<(), ScanError> {
        check_volume(self.req.expected_serial, self.original_path, self.serial_of)
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    fn report(&mut self, phase: &'static str, total: Option<usize>) {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(250))
        {
            return;
        }
        self.last = Some(Instant::now());
        (self.progress)(ScanProgress {
            root_id: self.req.root_id,
            mode: self.req.mode,
            phase,
            dirs_done: self.summary.stats.dirs_checked as usize,
            dirs_total: total,
            editions_found: self.found,
        });
    }
    fn issues(&self, issues: Vec<ScanIssue>) -> Result<(), ScanError> {
        let scan = self.summary.scan_id;
        self.write_batches(issues, move |tx, rows| scans::append_issues(tx, scan, rows))
    }
    fn write_batches<T: Send + 'static>(
        &self,
        rows: impl IntoIterator<Item = T>,
        write: impl Fn(&Transaction<'_>, &[T]) -> Result<(), DbError> + Send + Sync + 'static,
    ) -> Result<(), ScanError> {
        let write = Arc::new(write);
        let mut rows = rows.into_iter();
        loop {
            let batch: Vec<_> = rows.by_ref().take(MAX_BATCH_SIZE).collect();
            if batch.is_empty() {
                return Ok(());
            }
            let write = Arc::clone(&write);
            self.write(move |tx| write(tx, &batch))?;
        }
    }
    fn write<R: Send + 'static>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
    ) -> Result<R, ScanError> {
        write_scan(self.db, self.req.root_id, self.can_publish, write)
    }
    fn execute(&mut self) -> Result<(), ScanError> {
        let root = self.req.root_id;
        let rules = self.db.read(|c| folders::list_rules(c, root))?;
        let ignore = rules
            .into_iter()
            .filter_map(|r| {
                (r.rule.meaning == folders::FolderMeaning::Ignore).then_some(r.rule.rel_path)
            })
            .collect::<BTreeSet<_>>();
        if self.req.mode == ScanMode::Verify {
            return ingest::verify(self, &ignore);
        }
        let known: BTreeMap<_, _> = self
            .db
            .read(|c| folders::list_dirs(c, root))?
            .into_iter()
            .map(|d| (d.snapshot.rel_path.clone(), d))
            .collect();
        if known.keys().any(|p| !listing::valid(p)) {
            return Err(ScanError::Invalid);
        }
        let changes = discover::discover(self, &known, &ignore)?;
        ingest::apply(self, changes, &known, &ignore)
    }
}

// 同一主库上的重新关联可能跨根，避免两个扫描同时消费同一个失效候选。
static ACTIVE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
struct Lease(PathBuf);
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut set) = ACTIVE.lock() {
            set.remove(&self.0);
        }
    }
}
/// 在调用方的后台线程上运行一次扫描；回调由该线程节流发送。
pub fn run_scan(
    db: &LibraryDb,
    req: &ScanRequest,
    cancel: &AtomicBool,
    progress: &dyn Fn(ScanProgress),
) -> Result<ScanSummary, ScanError> {
    run_scan_with_volume_probe(db, req, cancel, progress, &|path| {
        benzi_platform::volume_of(path).map(|info| info.serial)
    })
}

/// 运行扫描，使用调用方提供的卷序列号查询完成身份核验。
pub fn run_scan_with_volume_probe(
    db: &LibraryDb,
    req: &ScanRequest,
    cancel: &AtomicBool,
    progress: &dyn Fn(ScanProgress),
    serial_of: &dyn Fn(&Path) -> Result<u32, benzi_platform::PlatformError>,
) -> Result<ScanSummary, ScanError> {
    run_scan_inner(db, req, cancel, progress, serial_of, None)
}

type PublishGuard = Arc<dyn Fn() -> bool + Send + Sync>;

/// 为可并发删除根目录的调用方，在每个发布事务内再次核查根目录。
pub fn run_scan_guarded(
    db: &LibraryDb,
    req: &ScanRequest,
    cancel: &AtomicBool,
    can_publish: PublishGuard,
    progress: &dyn Fn(ScanProgress),
) -> Result<ScanSummary, ScanError> {
    run_scan_inner(
        db,
        req,
        cancel,
        progress,
        &|path| benzi_platform::volume_of(path).map(|info| info.serial),
        Some(&can_publish),
    )
}

fn write_scan<R: Send + 'static>(
    db: &LibraryDb,
    root: RootId,
    guard: Option<&PublishGuard>,
    write: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
) -> Result<R, ScanError> {
    let guard = guard.cloned();
    db.write(move |tx| {
        if let Some(check) = guard {
            if !check()
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1)",
                    [root],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Ok(None);
            }
        }
        write(tx).map(Some)
    })?
    .ok_or(ScanError::Cancelled)
}

fn run_scan_inner(
    db: &LibraryDb,
    req: &ScanRequest,
    cancel: &AtomicBool,
    progress: &dyn Fn(ScanProgress),
    serial_of: &dyn Fn(&Path) -> Result<u32, benzi_platform::PlatformError>,
    can_publish: Option<&PublishGuard>,
) -> Result<ScanSummary, ScanError> {
    let scope = req.subtree.as_deref().unwrap_or("");
    if !listing::valid(scope)
        || scope.split('/').any(crate::pages::skip)
        || req.threads == 0
        || req.threads > u32::MAX as usize
    {
        return Err(ScanError::Invalid);
    }
    root_available(req)?;
    let original_path = &req.root_path;
    let request = ScanRequest {
        root_path: fs::canonicalize(original_path).map_err(|error| {
            if req.expected_serial.is_some() {
                ScanError::Offline
            } else {
                error.into()
            }
        })?,
        ..req.clone()
    };
    let req = &request;
    check_volume(req.expected_serial, original_path, serial_of)?;
    let key = db.path().to_owned();
    if !ACTIVE
        .lock()
        .map_err(|_| DbError::Closed)?
        .insert(key.clone())
    {
        return Err(ScanError::Busy);
    }
    let _lease = Lease(key);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(req.threads)
        .build()?;
    let root = req.root_id;
    let mode = req.mode;
    let threads = req.threads as u32;
    let volume = db.read(|c| {
        Ok(
            c.query_row("SELECT volume_id FROM roots WHERE id=?1", [root], |r| {
                r.get(0)
            })?,
        )
    })?;
    let start = Instant::now();
    let id = write_scan(db, root, can_publish, move |tx| {
        scans::start(tx, root, mode, threads, now())
    })?;
    let mut s = Session {
        defer_fingerprints: db.read(|c| crate::index_copy::pending(c, root))?,
        db,
        req,
        cancel,
        can_publish,
        progress,
        original_path,
        serial_of,
        last: None,
        pool,
        volume,
        found: 0,
        summary: ScanSummary {
            scan_id: id,
            root_id: root,
            mode,
            status: ScanOutcome::Ok,
            duration_ms: 0,
            stats: ScanStats::default(),
            files_listed: 0,
            unsupported_archives: 0,
        },
    };
    let result = s.execute();
    s.summary.duration_ms = start.elapsed().as_millis() as i64;
    let duration = s.summary.duration_ms;
    s.summary.stats.issues = db.read(|c| {
        Ok(c.query_row(
            "SELECT count(*) FROM scan_issues WHERE scan_id=?1",
            [id],
            |r| r.get(0),
        )?)
    })?;
    let stats = s.summary.stats;
    let status = if result.is_err() {
        ScanOutcome::Failed
    } else if s.summary.status == ScanOutcome::Cancelled {
        ScanOutcome::Cancelled
    } else if stats.issues > 0 {
        ScanOutcome::Partial
    } else {
        ScanOutcome::Ok
    };
    s.summary.status = status;
    let whole = req.subtree.is_none();
    let subtree = req.subtree.clone();
    s.write(move |tx| {
        let time = now();
        scans::finish(tx, id, status, time, duration, stats)?;
        if matches!(status, ScanOutcome::Ok | ScanOutcome::Partial) && mode != ScanMode::Verify {
            crate::local_import::scanned(tx, root, subtree.as_deref())?;
        }
        if whole && status == ScanOutcome::Ok && mode != ScanMode::Verify {
            roots::update_scan_times(
                tx,
                root,
                (mode == ScanMode::Full).then_some(time),
                Some(time),
            )?;
        }
        Ok(())
    })?;
    result?;
    Ok(s.summary)
}

fn root_available(req: &ScanRequest) -> Result<(), ScanError> {
    fs::read_dir(&req.root_path)
        .and_then(|mut iter| iter.next().transpose().map(drop))
        .map_err(|e| {
            if req.expected_serial.is_none() && e.kind() == std::io::ErrorKind::NotFound {
                e.into()
            } else {
                ScanError::Offline
            }
        })
}

fn check_volume(
    expected: Option<u32>,
    path: &Path,
    serial_of: &dyn Fn(&Path) -> Result<u32, benzi_platform::PlatformError>,
) -> Result<(), ScanError> {
    if expected.is_some_and(|serial| !matches!(serial_of(path), Ok(actual) if actual == serial)) {
        return Err(ScanError::Offline);
    }
    Ok(())
}
