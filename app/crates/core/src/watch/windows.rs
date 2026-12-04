use super::{
    callback::CallbackState,
    inbox::{Inbox, InboxSender, Notification},
    Ready, WatchBatch, WatchError, WatchScope,
};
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
const MAX_EVENTS_PER_SLICE: usize = 1_000;
const MAX_SLICE_TIME: Duration = Duration::from_millis(50);

pub(super) struct Worker<S = RecommendedWatcher> {
    watch: Arc<Mutex<Option<S>>>,
    callbacks: Arc<CallbackState>,
    done: mpsc::Receiver<()>,
}

impl Worker<RecommendedWatcher> {
    pub(super) fn start(
        root_id: RootId,
        root: PathBuf,
        quiet: Duration,
        rearm_interval: Duration,
        db: Option<Arc<LibraryDb>>,
        on_ready: Ready,
    ) -> Result<Self, WatchError> {
        Self::start_with_backend(
            root_id,
            root,
            quiet,
            rearm_interval,
            db,
            on_ready,
            |root, notifications| {
                let mut watch =
                    notify::recommended_watcher(move |event| notifications.send(event))?;
                watch.watch(root, RecursiveMode::Recursive)?;
                Ok(watch)
            },
        )
    }
}

impl<S: Send + 'static> Worker<S> {
    fn start_with_backend(
        root_id: RootId,
        root: PathBuf,
        quiet: Duration,
        rearm_interval: Duration,
        db: Option<Arc<LibraryDb>>,
        on_ready: Ready,
        subscribe: impl Fn(&Path, InboxSender) -> Result<S, WatchError> + Send + 'static,
    ) -> Result<Self, WatchError> {
        let root = fs::canonicalize(root)?;
        fs::read_dir(&root)?.next().transpose()?;
        let (notifications, events) = Inbox::channel();
        let watch = subscribe(&root, notifications)?;
        let watch = Arc::new(Mutex::new(Some(watch)));
        let worker_watch = Arc::clone(&watch);

        let callbacks = Arc::new(CallbackState::default());
        let worker_callbacks = Arc::clone(&callbacks);
        let (done_tx, done) = mpsc::channel();
        thread::Builder::new()
            .name("benzi-watch".into())
            .spawn(move || {
                let _done = done_tx;
                let cleanup = CloseWatchOnExit(worker_watch);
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
                .run(
                    events,
                    rearm_interval,
                    &worker_callbacks,
                    &on_ready,
                    |root| {
                        let (notifications, events) = Inbox::channel();
                        let replacement = subscribe(root, notifications)?;
                        // 停止可能发生在订阅期间。已关闭时直接释放新订阅。
                        if let Ok(mut watch) = cleanup.0.lock() {
                            if let Some(current) = watch.as_mut() {
                                let previous = std::mem::replace(current, replacement);
                                drop(watch);
                                drop(previous);
                            }
                        }
                        Ok(events)
                    },
                );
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

struct CloseWatchOnExit<S>(Arc<Mutex<Option<S>>>);

impl<S> Drop for CloseWatchOnExit<S> {
    fn drop(&mut self) {
        close_watch(&self.0);
    }
}

fn close_watch<S>(watch: &Mutex<Option<S>>) {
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
        mut events: Inbox,
        rearm_interval: Duration,
        callbacks: &CallbackState,
        on_ready: &Ready,
        mut rearm: impl FnMut(&Path) -> Result<Inbox, WatchError>,
    ) {
        let root_id = self.root_id;
        let deliver = |scope| {
            callbacks.run(|| {
                on_ready(WatchBatch { root_id, scope });
            });
        };
        let mut checked_root = Instant::now();
        let mut rearmed = checked_root;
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
            if rearmed.elapsed() >= rearm_interval {
                // 全根检查覆盖旧订阅里未处理的通知，已合并的静默候选仍可按期投递。
                match rearm(&self.root) {
                    Ok(replacement) => events = replacement,
                    Err(error) => {
                        log::warn!("无法重建根目录监控订阅：{error}");
                        deliver(WatchScope::Terminated);
                        return;
                    }
                }
                rearmed = Instant::now();
                deliver(WatchScope::Overflow);
            }
            let mut idle = false;
            let slice = Instant::now();
            for _ in 0..MAX_EVENTS_PER_SLICE {
                if callbacks.is_stopped() {
                    return;
                }
                if slice.elapsed() >= MAX_SLICE_TIME {
                    break;
                }
                match events.pop() {
                    Some(Notification::Event(event)) => {
                        if self.handle(event) {
                            deliver(WatchScope::Terminated);
                            return;
                        }
                    }
                    Some(Notification::Overflow) => {
                        self.pending.clear();
                        self.rescan = None;
                        deliver(WatchScope::Overflow);
                        break;
                    }
                    Some(Notification::Terminated) => {
                        deliver(WatchScope::Terminated);
                        return;
                    }
                    None => {
                        idle = true;
                        break;
                    }
                }
            }
            if let Some(scope) = self.take_ready() {
                deliver(scope);
            }
            if idle && !callbacks.is_stopped() {
                let max_wait = Duration::from_millis(100)
                    .min(rearm_interval.saturating_sub(rearmed.elapsed()));
                let timeout = self
                    .rescan
                    .into_iter()
                    .chain(self.pending.values().copied())
                    .min()
                    .map_or(max_wait, |at| {
                        self.quiet.saturating_sub(at.elapsed()).min(max_wait)
                    });
                if events.wait(timeout) == Err(mpsc::RecvTimeoutError::Disconnected) {
                    deliver(WatchScope::Terminated);
                    return;
                }
            }
        }
    }

    fn handle(&mut self, event: Event) -> bool {
        if matches!(event.kind, EventKind::Access(_)) {
            return false;
        }
        if event.paths.is_empty() {
            self.schedule_rescan();
        }
        self.refresh_directories();
        for (index, path) in event.paths.into_iter().enumerate() {
            let kind = if index == 1
                && matches!(
                    event.kind,
                    EventKind::Modify(ModifyKind::Name(RenameMode::Both))
                ) {
                EventKind::Modify(ModifyKind::Name(RenameMode::To))
            } else {
                event.kind
            };
            let Ok(path) = path.strip_prefix(&self.root) else {
                self.schedule_rescan();
                continue;
            };
            if path.as_os_str().is_empty() && checks_parent(kind) {
                return true;
            }
            self.record(path, kind);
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
            match self.directories.get(&rel) {
                Some(DirKind::Book | DirKind::Multivolume) => parent,
                _ => self.candidate(parent),
            }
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
        self.rescan.get_or_insert_with(Instant::now);
    }

    fn merge(&mut self, path: String) {
        let now = Instant::now();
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
    use crate::watch::inbox::MAX_BACKLOG;
    use notify::event::{AccessKind, Flag, RemoveKind};

    const REARM_INTERVAL: Duration = Duration::from_secs(600);
    const WAIT: Duration = Duration::from_secs(5);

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
    fn rescan_flag_requests_root_check_without_waiting_for_quiet() {
        let mut watcher = debouncer();
        watcher.merge("discarded".into());
        let (send, events) = Inbox::channel();
        send.send(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        send.send(Ok(Event::new(EventKind::Remove(RemoveKind::File))
            .add_path(PathBuf::from("fresh/001.jpg"))));
        send.send(Err(notify::Error::generic("结束测试")));

        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch.scope).unwrap());
        watcher.run(
            events,
            REARM_INTERVAL,
            &CallbackState::default(),
            &callback,
            |_| panic!("不应重订阅"),
        );
        assert_eq!(received.try_recv().unwrap(), WatchScope::Overflow);
        assert_eq!(received.try_recv().unwrap(), WatchScope::Terminated);
        assert!(received.try_recv().is_err());
        assert!(!watcher.pending.contains_key("discarded"));
        assert!(watcher.pending.contains_key("fresh"));
    }

    #[test]
    fn fallback_root_check_preserves_independent_directory_deadlines() {
        let mut watcher = debouncer();
        watcher.schedule_rescan();
        watcher
            .pending
            .insert("quiet".into(), Instant::now() - watcher.quiet);
        assert_eq!(
            watcher.take_ready(),
            Some(WatchScope::Directories(vec!["quiet".into()]))
        );

        watcher.rescan = Some(Instant::now() - watcher.quiet);
        watcher.schedule_rescan();
        watcher.merge("busy".into());
        assert_eq!(watcher.take_ready(), Some(WatchScope::Overflow));
        assert!(watcher.pending.contains_key("busy"));
    }

    #[test]
    fn terminal_error_emits_one_root_check_and_discards_queued_events() {
        let mut watcher = debouncer();
        watcher.merge("book".into());
        let (send, events) = Inbox::channel();
        send.send(Err(notify::Error::generic("终止通知")));
        send.send(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch).unwrap());
        watcher.run(
            events,
            REARM_INTERVAL,
            &CallbackState::default(),
            &callback,
            |_| panic!("不应重订阅"),
        );
        let batch = received.try_recv().unwrap();
        assert_eq!(batch.scope, WatchScope::Terminated);
        let requests = batch.into_scan_requests(PathBuf::new(), 1, Some(10));
        assert_eq!(requests.len(), 1);
        assert!(requests[0].subtree.is_none());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn rearm_replaces_a_silent_subscription_before_requesting_a_root_check() {
        let root = tempfile::tempdir().unwrap();
        let (subscribed, subscriptions) = mpsc::channel();
        let (ready, received) = mpsc::channel();
        let worker = Worker::start_with_backend(
            RootId(1),
            root.path().to_owned(),
            Duration::from_millis(20),
            Duration::from_millis(500),
            None,
            Box::new(move |batch| ready.send(batch.scope).unwrap()),
            move |root, sender| {
                let sender = Arc::new(sender);
                subscribed
                    .send((root.to_owned(), Arc::downgrade(&sender)))
                    .unwrap();
                Ok(sender)
            },
        )
        .unwrap();
        let (_, silent) = subscriptions.recv_timeout(WAIT).unwrap();
        assert_eq!(received.recv_timeout(WAIT).unwrap(), WatchScope::Overflow);
        let (path, replacement) = subscriptions.try_recv().unwrap();
        assert!(silent.upgrade().is_none());
        replacement.upgrade().unwrap().send(Ok(
            Event::new(EventKind::Remove(RemoveKind::File)).add_path(path.join("new/001.jpg"))
        ));
        assert_eq!(
            received.recv_timeout(WAIT).unwrap(),
            WatchScope::Directories(vec!["new".into()])
        );
        worker.stop();
    }

    #[test]
    fn delivers_ready_paths_before_draining_a_full_slice() {
        let mut watcher = debouncer();
        watcher.quiet = Duration::ZERO;
        watcher.merge("quiet-book".into());
        let (send, events) = Inbox::channel();
        for _ in 0..MAX_EVENTS_PER_SLICE {
            send.send(Ok(Event::new(EventKind::Access(AccessKind::Any))));
        }
        send.send(Err(notify::Error::generic("队尾通知")));
        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch.scope).unwrap());
        watcher.run(
            events,
            REARM_INTERVAL,
            &CallbackState::default(),
            &callback,
            |_| panic!("不应重订阅"),
        );
        assert_eq!(
            received.try_recv().unwrap(),
            WatchScope::Directories(vec!["quiet-book".into()])
        );
        assert_eq!(received.try_recv().unwrap(), WatchScope::Terminated);
    }

    #[test]
    fn backlog_overflow_discards_pending_paths_and_resumes_delivery() {
        let mut watcher = debouncer();
        watcher.quiet = Duration::ZERO;
        watcher.merge("discarded".into());
        let (send, events) = Inbox::channel();
        send.send(Ok(Event::new(EventKind::Remove(RemoveKind::File))
            .add_path(PathBuf::from("queued/001.jpg"))));
        for _ in 0..MAX_BACKLOG {
            send.send(Ok(Event::new(EventKind::Access(AccessKind::Any))));
        }
        let (ready, received) = mpsc::channel();
        let callbacks = Arc::new(CallbackState::default());
        let stop = Arc::clone(&callbacks);
        let callback: Ready = Box::new(move |batch| {
            if batch.scope == WatchScope::Overflow {
                send.send(Ok(Event::new(EventKind::Remove(RemoveKind::File))
                    .add_path(PathBuf::from("fresh/001.jpg"))));
            } else {
                stop.stop();
            }
            ready.send(batch.scope).unwrap();
        });
        watcher.run(events, REARM_INTERVAL, &callbacks, &callback, |_| {
            panic!("不应重订阅")
        });
        assert_eq!(received.try_recv().unwrap(), WatchScope::Overflow);
        assert_eq!(
            received.try_recv().unwrap(),
            WatchScope::Directories(vec!["fresh".into()])
        );
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn terminal_error_survives_backlog_overflow() {
        let mut watcher = debouncer();
        let (send, events) = Inbox::channel();
        for _ in 0..=MAX_BACKLOG {
            send.send(Ok(Event::new(EventKind::Access(AccessKind::Any))));
        }
        send.send(Err(notify::Error::generic("终止通知")));

        let (ready, received) = mpsc::channel();
        let callbacks = Arc::new(CallbackState::default());
        let stop = Arc::clone(&callbacks);
        let callback: Ready = Box::new(move |batch| {
            ready.send(batch.scope).unwrap();
            stop.stop();
        });
        watcher.run(events, REARM_INTERVAL, &callbacks, &callback, |_| {
            panic!("不应重订阅")
        });
        assert_eq!(received.try_recv().unwrap(), WatchScope::Terminated);
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn callback_panic_releases_the_subscription() {
        let root = tempfile::tempdir().unwrap();
        let (called, received) = mpsc::channel();
        let worker = Worker::start(
            RootId(1),
            root.path().to_owned(),
            Duration::ZERO,
            REARM_INTERVAL,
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
        assert!(!watcher.handle(removed.clone().add_path(watcher.root.join("book"))));
        assert!(watcher.handle(removed.add_path(watcher.root.clone())));
    }
}
