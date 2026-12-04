use super::{callback::CallbackState, Ready, WatchBatch, WatchError, WatchScope};
use crate::{
    db::{
        repo::{folders, folders::DirKind, RootId},
        LibraryDb,
    },
    pages::skip,
};
use notify::{
    event::{ModifyKind, RenameMode},
    Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher,
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const ROOT_CHECK_INTERVAL: Duration = Duration::from_secs(3);

pub(super) struct Worker {
    watch: Arc<Mutex<Option<RecommendedWatcher>>>,
    callbacks: Arc<CallbackState>,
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
        fs::read_dir(&root)?.next().transpose()?;
        let (notifications, events) = mpsc::channel();
        let mut watch = notify::recommended_watcher(move |event| {
            let _ = notifications.send(event);
        })?;
        watch.watch(&root, RecursiveMode::Recursive)?;
        let watch = Arc::new(Mutex::new(Some(watch)));
        let worker_watch = Arc::clone(&watch);

        let callbacks = Arc::new(CallbackState::default());
        let worker_callbacks = Arc::clone(&callbacks);
        let (done_tx, done) = mpsc::channel();
        thread::Builder::new()
            .name("benzi-watch".into())
            .spawn(move || {
                let _done = done_tx;
                let _cleanup = CloseWatchOnExit(worker_watch);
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
                .run(&events, &worker_callbacks, &on_ready);
            })?;
        Ok(Self {
            watch,
            callbacks,
            done,
        })
    }

    pub(super) fn stop(self) {
        self.callbacks.stop();
        close_watch(&self.watch);
        let _ = self.done.recv_timeout(Duration::from_millis(900));
    }
}

struct CloseWatchOnExit(Arc<Mutex<Option<RecommendedWatcher>>>);

impl Drop for CloseWatchOnExit {
    fn drop(&mut self) {
        close_watch(&self.0);
    }
}

fn close_watch(watch: &Mutex<Option<RecommendedWatcher>>) {
    let watch = watch.lock().ok().and_then(|mut watch| watch.take());
    drop(watch);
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
    fn run(
        &mut self,
        events: &mpsc::Receiver<notify::Result<Event>>,
        callbacks: &CallbackState,
        on_ready: &Ready,
    ) {
        let root_id = self.root_id;
        let deliver = |scope| {
            callbacks.run(|| {
                on_ready(WatchBatch { root_id, scope });
            });
        };
        let mut checked_root = Instant::now();
        while !callbacks.is_stopped() {
            // notify 8 的 Windows 后端可能在根目录消失时静默取消订阅。
            if checked_root.elapsed() >= ROOT_CHECK_INTERVAL {
                checked_root = Instant::now();
                if fs::read_dir(&self.root)
                    .and_then(|mut entries| entries.next().transpose())
                    .is_err()
                {
                    deliver(WatchScope::Terminated);
                    return;
                }
            }
            let max_wait = Duration::from_millis(100);
            let timeout = self
                .rescan
                .or_else(|| self.pending.values().copied().min())
                .map_or(max_wait, |at| {
                    self.quiet.saturating_sub(at.elapsed()).min(max_wait)
                });
            let mut next = events.recv_timeout(timeout);
            while !callbacks.is_stopped() {
                let terminated = match next {
                    Ok(event) => self.handle(event),
                    Err(mpsc::RecvTimeoutError::Disconnected) => true,
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                };
                if terminated {
                    deliver(WatchScope::Terminated);
                    return;
                }
                // 已排队的事件也可能影响静默期限，先处理完再投递。
                next = events.try_recv().map_err(|error| match error {
                    mpsc::TryRecvError::Empty => mpsc::RecvTimeoutError::Timeout,
                    mpsc::TryRecvError::Disconnected => mpsc::RecvTimeoutError::Disconnected,
                });
            }
            if let Some(scope) = self.take_ready() {
                deliver(scope);
            }
        }
    }

    fn handle(&mut self, event: notify::Result<Event>) -> bool {
        let Ok(event) = event else {
            return true;
        };
        if event.need_rescan() {
            self.schedule_rescan();
            return false;
        }
        if matches!(event.kind, EventKind::Access(_)) {
            return false;
        }
        if event.paths.is_empty() {
            self.schedule_rescan();
        }
        self.refresh_directories();
        for path in event.paths {
            let Ok(path) = path.strip_prefix(&self.root) else {
                self.schedule_rescan();
                continue;
            };
            if path.as_os_str().is_empty() && checks_parent(event.kind) {
                return true;
            }
            self.record(path, event.kind);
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

    fn record(&mut self, path: &Path, kind: EventKind) {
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
        let affected = if checks_parent(kind) {
            parent
        } else {
            let is_dir = fs::symlink_metadata(self.root.join(path))
                .is_ok_and(|meta| meta.is_dir() && !crate::scan::linked(&meta));
            if is_dir && matches!(kind, EventKind::Modify(ModifyKind::Name(RenameMode::To))) {
                parent
            } else {
                self.candidate(if is_dir { &rel } else { parent })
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
            return Some(WatchScope::Overflow);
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

fn checks_parent(kind: EventKind) -> bool {
    matches!(
        kind,
        EventKind::Remove(_)
            | EventKind::Modify(ModifyKind::Name(RenameMode::From | RenameMode::Both))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{Flag, RemoveKind};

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
        assert!(!watcher.handle(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan))));
        watcher.merge("another".into());
        assert!(watcher.take_ready().is_none());
        watcher.rescan = Some(Instant::now() - watcher.quiet);
        assert_eq!(watcher.take_ready(), Some(WatchScope::Overflow));
        assert!(watcher.take_ready().is_none());

        watcher.merge("book".into());
        watcher.quiet = Duration::ZERO;
        assert_eq!(
            watcher.take_ready(),
            Some(WatchScope::Directories(vec!["book".into()]))
        );
    }

    #[test]
    fn terminal_error_emits_one_root_check_and_discards_queued_events() {
        let mut watcher = debouncer();
        watcher.merge("book".into());
        let (send, events) = mpsc::channel();
        send.send(Err(notify::Error::generic("终止通知"))).unwrap();
        send.send(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)))
            .unwrap();
        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch).unwrap());
        watcher.run(&events, &CallbackState::default(), &callback);
        let batch = received.try_recv().unwrap();
        assert_eq!(batch.scope, WatchScope::Terminated);
        let requests = batch.into_scan_requests(PathBuf::new(), 1, Some(10));
        assert_eq!(requests.len(), 1);
        assert!(requests[0].subtree.is_none());
        assert!(received.try_recv().is_err());
        assert!(events.try_recv().is_ok());
    }

    #[test]
    fn callback_panic_releases_the_subscription() {
        let root = tempfile::tempdir().unwrap();
        let (called, received) = mpsc::channel();
        let worker = Worker::start(
            RootId(1),
            root.path().to_owned(),
            Duration::ZERO,
            None,
            Box::new(move |_| {
                called.send(()).unwrap();
                panic!("测试回调提前退出");
            }),
        )
        .unwrap();
        fs::write(root.path().join("synthetic.jpg"), b"page").unwrap();
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            worker.done.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(worker.watch.lock().unwrap().is_none());
    }

    #[test]
    fn removal_of_the_watched_root_is_terminal() {
        let mut watcher = debouncer();
        watcher.root = PathBuf::from(r"C:\synthetic");
        let removed = Event::new(EventKind::Remove(RemoveKind::Folder));
        assert!(!watcher.handle(Ok(removed.clone().add_path(watcher.root.join("book")))));
        assert!(watcher.handle(Ok(removed.add_path(watcher.root.clone()))));
    }
}
