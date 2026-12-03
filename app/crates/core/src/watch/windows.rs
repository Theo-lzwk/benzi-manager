use super::{Ready, WatchBatch, WatchError, WatchScope};
use crate::{
    db::{
        repo::{folders, folders::DirKind, RootId},
        LibraryDb,
    },
    pages::skip,
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use windows_file_watcher::{
    ChangeKind, Monitor, Notification, Outcome, Receiver, VolumeChangePolicy, Watch, WatchOptions,
};

pub(super) struct Worker {
    watch: Watch,
    stopped: Arc<AtomicBool>,
    done: mpsc::Receiver<()>,
}

impl Worker {
    pub(super) fn start(
        root_id: RootId,
        root: PathBuf,
        quiet: Duration,
        db: Option<Arc<LibraryDb>>,
        on_ready: Ready,
    ) -> Result<Self, WatchError> {
        let root = fs::canonicalize(root)?;
        let monitor = Monitor::new()?;
        let (session, events) = monitor.session();
        let watch = session.subscribe(
            &root,
            WatchOptions::new()
                .subtree(true)
                .report_liveness(true)
                .on_volume_change(VolumeChangePolicy::Confirm),
        )?;
        await_subscription(&events)?;

        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        let (done_tx, done) = mpsc::channel();
        thread::Builder::new()
            .name("benzi-watch".into())
            .spawn(move || {
                Debouncer {
                    root_id,
                    root,
                    db,
                    directories: BTreeMap::new(),
                    loaded: None,
                    pending: BTreeMap::new(),
                    rescan: None,
                    quiet,
                }
                .run(&events, &stop, &on_ready);
                drop(monitor);
                drop(done_tx);
            })?;
        Ok(Self {
            watch,
            stopped,
            done,
        })
    }

    pub(super) fn stop(self) {
        self.stopped.store(true, Ordering::Release);
        self.watch.cancel();
        let _ = self.done.recv_timeout(Duration::from_millis(900));
    }
}

fn await_subscription(events: &Receiver) -> io::Result<()> {
    let started = Instant::now();
    while let Some(event) =
        events.recv_timeout(Duration::from_secs(5).saturating_sub(started.elapsed()))
    {
        if let Notification::Completion { outcome, .. } = event {
            return match outcome {
                Outcome::Subscribed => Ok(()),
                Outcome::Failed { detail } => Err(io::Error::other(format!("{detail:?}"))),
                _ => Err(io::Error::other("无法建立根目录监控")),
            };
        }
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "等待根目录监控启动超时",
    ))
}

struct Debouncer {
    root_id: RootId,
    root: PathBuf,
    db: Option<Arc<LibraryDb>>,
    directories: BTreeMap<String, DirKind>,
    loaded: Option<Instant>,
    pending: BTreeMap<String, Instant>,
    rescan: Option<Instant>,
    quiet: Duration,
}

impl Debouncer {
    fn run(&mut self, events: &Receiver, stop: &AtomicBool, on_ready: &Ready) {
        while !stop.load(Ordering::Acquire) {
            let max_wait = Duration::from_millis(100);
            let timeout = self
                .rescan
                .or_else(|| self.pending.values().copied().min())
                .map_or(max_wait, |at| {
                    self.quiet.saturating_sub(at.elapsed()).min(max_wait)
                });
            let event = events.recv_timeout(timeout);
            if stop.load(Ordering::Acquire) {
                break;
            }
            let closed = event.map_or_else(|| events.is_disconnected(), |event| self.handle(event));
            if closed {
                on_ready(WatchBatch {
                    root_id: self.root_id,
                    scope: WatchScope::Rescan,
                });
                break;
            }
            if events.has_pending() || stop.load(Ordering::Acquire) {
                continue;
            }
            if let Some(scope) = self.take_ready() {
                on_ready(WatchBatch {
                    root_id: self.root_id,
                    scope,
                });
            }
        }
    }

    fn handle(&mut self, event: Notification) -> bool {
        match event {
            Notification::Batch { changes, .. } => {
                self.refresh_directories();
                for change in changes {
                    self.record(Path::new(&change.name.to_os_string()), change.kind);
                }
            }
            Notification::Desync { cause, .. } if cause.is_terminal() => return true,
            Notification::Desync { .. } | Notification::Suspended { .. } => self.schedule_rescan(),
            Notification::VolumeChanged { .. } | Notification::Completion { .. } => return true,
            _ => {}
        }
        false
    }

    fn refresh_directories(&mut self) {
        let Some(db) = &self.db else { return };
        if self.loaded.is_some_and(|at| at.elapsed() < self.quiet) {
            return;
        }
        self.loaded = Some(Instant::now());
        match db.read(|conn| folders::list_dirs(conn, self.root_id)) {
            Ok(rows) => {
                self.directories = rows
                    .into_iter()
                    .map(|row| (row.snapshot.rel_path, row.snapshot.kind))
                    .collect();
            }
            Err(error) => {
                log::warn!("无法读取监控目录快照：{error}");
                self.schedule_rescan();
            }
        }
    }

    fn record(&mut self, path: &Path, kind: ChangeKind) {
        let mut parts = Vec::new();
        for part in path.components() {
            let Component::Normal(name) = part else {
                self.schedule_rescan();
                return;
            };
            let Some(name) = name.to_str() else {
                self.schedule_rescan();
                return;
            };
            if skip(name) {
                return;
            }
            if name.contains([':', '\0']) {
                self.schedule_rescan();
                return;
            }
            parts.push(name);
        }
        let rel = parts.join("/");
        let parent = rel.rsplit_once('/').map_or("", |(p, _)| p);
        let affected = match kind {
            ChangeKind::Removed | ChangeKind::RenamedOldName => parent,
            ChangeKind::Unknown(_) => {
                self.schedule_rescan();
                return;
            }
            _ => {
                let is_dir = fs::symlink_metadata(self.root.join(path))
                    .is_ok_and(|meta| meta.is_dir() && !crate::scan::linked(&meta));
                if is_dir && kind == ChangeKind::RenamedNewName {
                    parent
                } else {
                    self.candidate(if is_dir { &rel } else { parent })
                }
            }
        };
        self.merge(affected.to_owned());
    }

    fn candidate<'a>(&self, path: &'a str) -> &'a str {
        let ancestors = path.rmatch_indices('/').map(|(i, _)| &path[..i]);
        let mut first_unknown = None;
        for dir in std::iter::once(path).chain(ancestors) {
            match self.directories.get(dir) {
                Some(DirKind::Book | DirKind::Multivolume) => return dir,
                Some(_) => {}
                None => first_unknown = Some(dir),
            }
        }
        first_unknown.unwrap_or(path)
    }

    fn schedule_rescan(&mut self) {
        self.pending.clear();
        self.rescan = Some(Instant::now());
    }

    fn merge(&mut self, path: String) {
        let now = Instant::now();
        if let Some(at) = &mut self.rescan {
            *at = now;
            return;
        }
        let parents = path.rmatch_indices('/').map(|(i, _)| &path[..i]);
        for parent in std::iter::once(path.as_str())
            .chain(parents)
            .chain(std::iter::once(""))
        {
            if let Some(at) = self.pending.get_mut(parent) {
                *at = now;
                return;
            }
        }
        // 一个父子树包含其待扫描的子目录，合并后等到整个父子树静默。
        if path.is_empty() {
            self.pending.clear();
        } else {
            let prefix = format!("{path}/");
            let children: Vec<_> = self
                .pending
                .range(prefix.clone()..)
                .take_while(|(p, _)| p.starts_with(&prefix))
                .map(|(p, _)| p.clone())
                .collect();
            for child in children {
                self.pending.remove(&child);
            }
        }
        self.pending.insert(path, now);
    }

    fn take_ready(&mut self) -> Option<WatchScope> {
        if self.rescan.is_some_and(|at| at.elapsed() >= self.quiet) {
            self.rescan = None;
            return Some(WatchScope::Rescan);
        }
        let mut ready = Vec::new();
        self.pending.retain(|path, at| {
            if at.elapsed() >= self.quiet {
                ready.push(path.clone());
                false
            } else {
                true
            }
        });
        (!ready.is_empty()).then_some(WatchScope::Directories(ready))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_file_watcher::{DesyncCause, WatchId};

    fn debouncer() -> Debouncer {
        Debouncer {
            root_id: RootId(1),
            root: PathBuf::new(),
            db: None,
            directories: BTreeMap::new(),
            loaded: None,
            pending: BTreeMap::new(),
            rescan: None,
            quiet: Duration::from_secs(3),
        }
    }

    #[test]
    fn overflow_replaces_pending_directories_with_one_root_check() {
        let mut watcher = debouncer();
        watcher.merge("book".into());
        assert!(!watcher.handle(Notification::Desync {
            watch: WatchId::from_raw(1),
            cause: DesyncCause::Overflow,
        }));
        watcher.merge("another".into());
        assert!(watcher.take_ready().is_none());
        watcher.rescan = Some(Instant::now() - watcher.quiet);
        assert_eq!(watcher.take_ready(), Some(WatchScope::Rescan));
        assert!(watcher.take_ready().is_none());
    }

    #[test]
    fn stopped_subscription_is_terminal() {
        let mut watcher = debouncer();
        watcher.merge("book".into());
        assert!(watcher.handle(Notification::Desync {
            watch: WatchId::from_raw(1),
            cause: DesyncCause::Stopped,
        }));
    }
}
