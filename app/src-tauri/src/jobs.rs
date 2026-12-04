use crate::events::Event;
use crate::state::{now_ms, Service};
use benzi_core::{
    db::{
        repo::{editions, jobs as repo, settings, EditionId, RootId, VolumeId, WorkId},
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    fingerprint::{folder_fp, FP_ALGO},
    jobs::{
        default_io_limit, Job, JobContext, JobError, JobHandler, JobKind, JobOutcome, JobResource,
        JobSpec, JobTarget,
    },
    scan::{self, ScanOutcome, ScanRequest},
    thumbs::{self, CoverJobHandler, ThumbsGcHandler},
};
use benzi_ipc::{
    JobId, ScanMode, ScanPhase, ScanProgress, ScanStatus, ScanSummary, ThumbReady, ThumbReadyItem,
};
use rusqlite::OptionalExtension;
use serde_json::json;
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

pub(crate) fn scan_job(
    root: RootId,
    volume: VolumeId,
    mode: ScanMode,
    subtree: Option<String>,
) -> JobSpec {
    let (kind, priority) = match mode {
        ScanMode::Full => (JobKind::ScanFull, 2),
        ScanMode::Incremental => (JobKind::ScanIncremental, 2),
        ScanMode::Verify => (JobKind::Verify, 3),
    };
    let mut key = format!("{}:{}", kind.as_str(), root.0);
    if let Some(path) = &subtree {
        key.push(':');
        key.push_str(path);
    }
    JobSpec {
        kind,
        priority,
        resource: JobResource::Io(volume),
        target: Some(JobTarget::Root(root)),
        dedupe_key: Some(key),
        payload: subtree.map(|path| json!({ "subtree": path })),
        max_attempts: 3,
        not_before: None,
    }
}

pub(crate) fn gc_job() -> JobSpec {
    JobSpec {
        kind: JobKind::ThumbsGc,
        priority: 3,
        resource: JobResource::Db,
        target: None,
        dedupe_key: None,
        payload: None,
        max_attempts: 3,
        not_before: None,
    }
}

fn exists(db: &LibraryDb, target: Option<JobTarget>) -> Result<bool, DbError> {
    let (sql, id) = match target {
        Some(JobTarget::Root(id)) => ("SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1)", id.0),
        Some(JobTarget::Edition(id)) => ("SELECT EXISTS(SELECT 1 FROM editions WHERE id=?1)", id.0),
        Some(JobTarget::Work(id)) => ("SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)", id.0),
        None => return Ok(true),
    };
    db.read(|conn| Ok(conn.query_row(sql, [id], |r| r.get(0))?))
}

type DoJob = dyn Fn(&Service, &Job, &JobContext) -> Result<JobOutcome, JobError> + Send + Sync;

struct Handler {
    name: &'static str,
    service: Weak<Service>,
    run: Box<DoJob>,
}

impl JobHandler for Handler {
    fn kind(&self) -> &'static str {
        self.name
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        let service = self
            .service
            .upgrade()
            .ok_or(JobError::Code(ErrorCode::Cancelled))?;
        if ctx.is_cancelled() || !exists(&service.db, job.task.target)? {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let result = (self.run)(&service, job, ctx);
        if job.task.target.is_some() && !exists(&service.db, job.task.target)? {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        result
    }
}

pub(crate) fn handlers(service: &Arc<Service>) -> Vec<Arc<dyn JobHandler>> {
    let wrap = |name, run: Box<DoJob>| -> Arc<dyn JobHandler> {
        Arc::new(Handler {
            name,
            service: Arc::downgrade(service),
            run,
        })
    };
    let mount = Arc::downgrade(service);
    let events = service.events.clone();
    let cover = CoverJobHandler::new(
        service.db.clone(),
        service.thumbs.clone(),
        move |id| mount.upgrade()?.fresh_mount(id).ok().flatten(),
        move |id, rev| {
            events.send(Event::Thumbs(ThumbReady {
                items: vec![ThumbReadyItem {
                    edition_id: benzi_ipc::EditionId(id.0),
                    rev: rev.into(),
                }],
            }))
        },
    );
    let gc = ThumbsGcHandler::new(service.db.clone(), service.thumbs.clone());
    let scan_gate = Arc::new(Mutex::new(()));
    let mut handlers = Vec::new();
    for (name, mode) in [
        ("scan_full", ScanMode::Full),
        ("scan_incremental", ScanMode::Incremental),
        ("verify", ScanMode::Verify),
    ] {
        let gate = scan_gate.clone();
        handlers.push(wrap(
            name,
            Box::new(move |service, job, ctx| {
                let Ok(_scan) = gate.try_lock() else {
                    return Ok(JobOutcome::Requeue);
                };
                scan_root(service, job, ctx, mode)
            }),
        ));
    }
    handlers.extend([
        wrap("fingerprint", Box::new(fingerprint)),
        wrap(
            "cover",
            Box::new(move |service, job, ctx| {
                let Some(JobTarget::Edition(id)) = job.task.target else {
                    return Err(JobError::Code(ErrorCode::InvalidArgument));
                };
                let source = service
                    .db
                    .read(|conn| benzi_core::query::edition_source(conn, id))?
                    .ok_or(JobError::Code(ErrorCode::Cancelled))?;
                if service
                    .root_mount(&source)
                    .map_err(JobError::Code)?
                    .is_none()
                {
                    return Ok(JobOutcome::Requeue);
                }
                cover.run(job, ctx)
            }),
        ),
        wrap("thumbs_gc", Box::new(move |_, job, ctx| gc.run(job, ctx))),
        // TODO(T-P1-008)：应用文件夹规则。
        wrap(
            "apply_folder_rules",
            Box::new(|_, _, _| Ok(JobOutcome::Done)),
        ),
    ]);
    handlers
}

#[derive(PartialEq, Eq)]
struct Publication {
    work: WorkId,
    root: RootId,
    status: editions::EditionStatus,
    rel: String,
    bytes: i64,
    mtime: i64,
    pages: i64,
    fingerprint: Option<Vec<u8>>,
}

fn visible_editions(
    db: &LibraryDb,
    root: RootId,
    include_missing: bool,
) -> Result<BTreeMap<EditionId, Publication>, DbError> {
    db.read(|conn| {
        let sql = if include_missing {
            "SELECT id, work_id, root_id, status, rel_path, size_bytes, mtime_ns, page_count, fp
             FROM editions WHERE root_id=?1 OR status='missing'"
        } else {
            "SELECT id, work_id, root_id, status, rel_path, size_bytes, mtime_ns, page_count, fp
             FROM editions WHERE root_id=?1"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map([root], |row| {
            Ok((
                row.get(0)?,
                Publication {
                    work: row.get(1)?,
                    root: row.get(2)?,
                    status: row.get(3)?,
                    rel: row.get(4)?,
                    bytes: row.get(5)?,
                    mtime: row.get(6)?,
                    pages: row.get(7)?,
                    fingerprint: row.get(8)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn publish_scan(
    service: &Service,
    root: RootId,
    before: BTreeMap<EditionId, Publication>,
) -> Result<(), JobError> {
    let after = visible_editions(&service.db, root, false)?;
    let mut added = Vec::new();
    let mut updated = Vec::new();
    let mut covers = Vec::new();
    for (id, edition) in after {
        let old = before.get(&id);
        let work = benzi_ipc::WorkId(edition.work.0);
        if old.is_none() {
            added.push(work);
        } else if old != Some(&edition) {
            updated.push(work);
        }
        if edition.status == editions::EditionStatus::Ok
            && old.is_none_or(|last| {
                last.status != edition.status
                    || last.fingerprint != edition.fingerprint
                    || last.bytes != edition.bytes
                    || last.mtime != edition.mtime
            })
        {
            covers.push(id);
        }
    }
    service.events.changes(added, updated, vec![]);
    if !covers.is_empty() {
        if let Ok(scheduler) = service.scheduler() {
            thumbs::enqueue_covers(&scheduler, &covers)?;
        } else {
            service.db.write(move |tx| {
                for id in covers {
                    repo::enqueue(tx, &thumbs::cover_job(id, 3), now_ms())?;
                }
                Ok(())
            })?;
        }
    }
    service.wake(); // 扫描器在写入版本的同一事务中生成指纹任务。
    Ok(())
}

fn scan_root(
    service: &Service,
    job: &Job,
    ctx: &JobContext,
    mode: ScanMode,
) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Root(root)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (volume, rel, serial, seek_penalty, enabled) = service
        .db
        .read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT r.volume_id,r.rel_path,v.serial,v.seek_penalty,r.enabled
         FROM roots r JOIN volumes v ON v.id=r.volume_id WHERE r.id=?1",
                    [root],
                    |r| {
                        Ok((
                            r.get::<_, VolumeId>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, u32>(2)?,
                            r.get::<_, Option<bool>>(3)?,
                            r.get::<_, bool>(4)?,
                        ))
                    },
                )
                .optional()?)
        })?
        .ok_or(JobError::Code(ErrorCode::Cancelled))?;
    if !enabled || ctx.is_cancelled() {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    let Some(mount) = service.fresh_mount(volume).map_err(JobError::Code)? else {
        return Ok(JobOutcome::Requeue);
    };
    let path = benzi_platform::volume_path(&mount, &rel)
        .map_err(|e| JobError::Code(ErrorCode::parse(e.code()).unwrap_or(ErrorCode::Io)))?;
    let settings = service.db.read(settings::get)?;
    let req = ScanRequest {
        root_id: root,
        root_path: path,
        mode: match mode {
            ScanMode::Full => scan::ScanMode::Full,
            ScanMode::Incremental => scan::ScanMode::Incremental,
            ScanMode::Verify => scan::ScanMode::Verify,
        },
        threads: settings
            .scan_threads
            .map_or_else(|| default_io_limit(seek_penalty), |n| n as usize),
        subtree: job
            .task
            .payload
            .as_ref()
            .and_then(|p| p.get("subtree"))
            .and_then(|p| p.as_str())
            .map(str::to_owned),
        expected_serial: Some(serial),
    };
    let before = visible_editions(&service.db, root, true)?;
    let start = Instant::now();
    let checkpoint = Cell::new(start);
    let result = scan::run_scan(&service.db, &req, ctx.cancel_flag(), &|p| {
        if checkpoint.get().elapsed() >= Duration::from_secs(5) && !ctx.is_cancelled() {
            checkpoint.set(Instant::now());
            // 重启时重新检查整个请求范围，断点记录上一轮已达到的阶段。
            if let Err(e) = ctx.save_checkpoint(json!({
                "phase": p.phase,
                "dirsDone": p.dirs_done,
                "editionsFound": p.editions_found,
            })) {
                log::warn!("保存扫描断点失败：{e}");
            }
        }
        let phase = match p.phase {
            "listing" => ScanPhase::Listing,
            "ingesting" => ScanPhase::Ingesting,
            "fingerprinting" => ScanPhase::Fingerprinting,
            _ => ScanPhase::Checking,
        };
        service.events.send(Event::Progress(ScanProgress {
            job_id: JobId(job.id.0),
            root_id: benzi_ipc::RootId(root.0),
            mode,
            phase,
            dirs_done: p.dirs_done as u64,
            dirs_total: p.dirs_total.map(|n| n as u64),
            editions_found: p.editions_found as u64,
        }));
    });
    let (status, stats) = match &result {
        Ok(summary) => (
            match summary.status {
                ScanOutcome::Ok => ScanStatus::Ok,
                ScanOutcome::Partial => ScanStatus::Partial,
                ScanOutcome::Failed => ScanStatus::Failed,
                ScanOutcome::Cancelled => ScanStatus::Cancelled,
            },
            summary.stats,
        ),
        Err(_) if ctx.is_cancelled() => (ScanStatus::Cancelled, scan::ScanStats::default()),
        Err(_) => (ScanStatus::Failed, scan::ScanStats::default()),
    };
    service.events.send(Event::Finished(ScanSummary {
        job_id: JobId(job.id.0),
        root_id: benzi_ipc::RootId(root.0),
        mode,
        status,
        duration_ms: start.elapsed().as_millis() as u64,
        added: stats.editions_added as u64,
        updated: stats.editions_updated as u64,
        missing: stats.editions_missing as u64,
        relinked: stats.editions_relinked as u64,
        issues: stats.issues as u64,
    }));
    if exists(&service.db, Some(JobTarget::Root(root)))? {
        publish_scan(service, root, before)?;
    }
    if status == ScanStatus::Cancelled {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    match result {
        Ok(_) => Ok(JobOutcome::Done),
        Err(e) if matches!(e.code(), ErrorCode::Busy | ErrorCode::LibraryOffline) => {
            Ok(JobOutcome::Requeue)
        }
        Err(e) => Err(JobError::Code(e.code())),
    }
}

fn fingerprint(service: &Service, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Edition(id)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (edition, source) = service
        .edition_now(id)?
        .ok_or(JobError::Code(ErrorCode::Cancelled))?;
    if edition.status != editions::EditionStatus::Ok || edition.fingerprint.is_some() {
        return Ok(JobOutcome::Done);
    }
    let Some(mount) = service.root_mount(&source).map_err(JobError::Code)? else {
        return Ok(JobOutcome::Requeue);
    };
    let location = source
        .resolve(&mount)
        .map_err(|e| JobError::Code(e.code()))?;
    let fp = match source.format {
        editions::EditionFormat::Folder => folder_fp(&location.path),
        editions::EditionFormat::Zip | editions::EditionFormat::Cbz => {
            benzi_core::fingerprint::zip_fp(&location.path)
        }
    }
    .map_err(|e| JobError::Code(e.code()))?;
    if ctx.is_cancelled() {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    if service
        .root_mount(&source)
        .map_err(JobError::Code)?
        .as_ref()
        != Some(&mount)
    {
        return Ok(JobOutcome::Requeue);
    }
    let work = edition.work_id;
    let saved = service.db.write(move |tx| {
        let current = editions::get(tx, id)?.ok_or(DbError::NotFound)?;
        if current.status != edition.status
            || current.file != edition.file
            || current.location != edition.location
            || current.fingerprint != edition.fingerprint
        {
            return Ok(false);
        }
        editions::set_fingerprint(
            tx,
            id,
            Some(editions::Fingerprint {
                bytes: fp,
                algorithm: FP_ALGO,
            }),
            now_ms(),
        )?;
        repo::enqueue(tx, &thumbs::cover_job(id, 3), now_ms())?;
        Ok(true)
    })?;
    if !saved {
        return Ok(JobOutcome::Requeue);
    }
    service.wake();
    service.events.updated(benzi_ipc::WorkId(work.0));
    Ok(JobOutcome::Done)
}
