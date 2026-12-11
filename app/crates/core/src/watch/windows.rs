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
const REARM_RETRY_INTERVAL: Duration = Duration::from_secs(30);
const MAX_EVENTS_PER_SLICE: usize = 1_000;
const MAX_SLICE_TIME: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
struct RearmIntervals {
    periodic: Duration,
    retry: Duration,
}

pub(super) struct Worker<S = RecommendedWatcher> {
    watch: Arc<Mutex<Option<S>>>,
    callbacks: Arc<CallbackState>,
    wake: mpsc::SyncSender<()>,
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
            RearmIntervals {
                periodic: rearm_interval,
                retry: REARM_RETRY_INTERVAL,
            },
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
        intervals: RearmIntervals,
        db: Option<Arc<LibraryDb>>,
        on_ready: Ready,
        mut subscribe: impl FnMut(&Path, InboxSender) -> Result<S, WatchError> + Send + 'static,
    ) -> Result<Self, WatchError> {
        let root = fs::canonicalize(root)?;
        check_root(&root)?;
        let (wake, wakes) = mpsc::sync_channel(1);
        let worker_wake = wake.clone();
        let (notifications, events) = Inbox::channel(&wake);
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
                    intervals,
                    &worker_callbacks,
                    &on_ready,
                    &wakes,
                    |root| {
                        let (notifications, events) = Inbox::channel(&worker_wake);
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
            wake,
            done,
        })
    }

    pub(super) fn stop(self) {
        self.callbacks.stop();
        let _ = self.wake.try_send(());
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

fn check_root(root: &Path) -> std::io::Result<()> {
    fs::read_dir(root)?.next().transpose()?;
    Ok(())
}

enum SliceState {
    Busy,
    Idle,
    SubscriptionLost,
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
        events: Inbox,
        intervals: RearmIntervals,
        callbacks: &CallbackState,
        on_ready: &Ready,
        wakes: &mpsc::Receiver<()>,
        mut rearm: impl FnMut(&Path) -> Result<Inbox, WatchError>,
    ) {
        let root_id = self.root_id;
        let deliver = |scope| {
            callbacks.run(|| {
                on_ready(WatchBatch { root_id, scope });
            });
        };
        let mut checked_root = Instant::now();
        let mut last_attempt = checked_root;
        let mut rearm_delay = intervals.periodic;
        let mut events = Some(events);
        while !callbacks.is_stopped() {
            // notify 8 的 Windows 后端可能在根目录消失时静默取消订阅。
            if checked_root.elapsed() >= ROOT_CHECK_INTERVAL {
                checked_root = Instant::now();
                if check_root(&self.root).is_err() {
                    deliver(WatchScope::Terminated);
                    return;
                }
            }
            if last_attempt.elapsed() >= rearm_delay {
                if callbacks.is_stopped() {
                    return;
                }
                // 全根检查覆盖旧订阅里未处理的通知，已合并的静默候选仍可按期投递。
                let result = rearm(&self.root);
                last_attempt = Instant::now();
                match result {
                    Ok(replacement) => {
                        log::info!("监控重挂 root={} 原因=定期重挂", root_id.0);
                        events = Some(replacement);
                        rearm_delay = intervals.periodic;
                        deliver(WatchScope::Overflow);
                    }
                    Err(_) => {
                        log::warn!("无法重建根目录监控订阅 root={} code=io", root_id.0);
                        if check_root(&self.root).is_err() {
                            deliver(WatchScope::Terminated);
                            return;
                        }
                        rearm_delay = intervals.retry;
                    }
                }
            }
            let state = events.as_ref().map_or(SliceState::Idle, |events| {
                self.process_slice(events, callbacks, &deliver)
            });
            if matches!(state, SliceState::SubscriptionLost) {
                if check_root(&self.root).is_err() {
                    deliver(WatchScope::Terminated);
                    return;
                }
                // 根仍可访问。剔除失效订阅，并按上次尝试时间保持重试间隔。
                events = None;
                rearm_delay = intervals.retry;
                // 先补查报错前丢失的事件。重订阅成功后再补查失联期间的变化。
                deliver(WatchScope::Overflow);
                continue;
            }
            if let Some(scope) = self.take_ready() {
                deliver(scope);
            }
            if matches!(state, SliceState::Idle) && !callbacks.is_stopped() {
                let max_wait = ROOT_CHECK_INTERVAL
                    .saturating_sub(checked_root.elapsed())
                    .min(rearm_delay.saturating_sub(last_attempt.elapsed()));
                let timeout = self
                    .rescan
                    .into_iter()
                    .chain(self.pending.values().copied())
                    .min()
                    .map_or(max_wait, |at| {
                        self.quiet.saturating_sub(at.elapsed()).min(max_wait)
                    });
                let _ = wakes.recv_timeout(timeout);
            }
        }
    }

    fn process_slice(
        &mut self,
        events: &Inbox,
        callbacks: &CallbackState,
        deliver: &impl Fn(WatchScope),
    ) -> SliceState {
        let slice = Instant::now();
        for _ in 0..MAX_EVENTS_PER_SLICE {
            if callbacks.is_stopped() || slice.elapsed() >= MAX_SLICE_TIME {
                break;
            }
            match events.pop() {
                Some(Notification::Event(event)) => {
                    if self.handle(event) {
                        return SliceState::SubscriptionLost;
                    }
                }
                Some(Notification::Overflow) => {
                    self.pending.clear();
                    self.rescan = None;
                    deliver(WatchScope::Overflow);
                    break;
                }
                Some(Notification::SubscriptionLost) => return SliceState::SubscriptionLost,
                None => return SliceState::Idle,
            }
        }
        SliceState::Busy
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
                log::warn!(
                    "无法读取监控目录快照 root={} code={}",
                    self.root_id.0,
                    error.code().as_str()
                );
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
            let metadata = fs::symlink_metadata(self.root.join(path)).ok();
            // Windows 可能在子路径通知投递后，再报告目录自身的修改。
            if matches!(
                kind,
                EventKind::Modify(ModifyKind::Any | ModifyKind::Metadata(_))
            ) && metadata.as_ref().is_some_and(fs::Metadata::is_dir)
            {
                return;
            }
            let is_dir = metadata.is_some_and(|meta| meta.is_dir() && !crate::scan::linked(&meta));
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
    use notify::event::{AccessKind, CreateKind, Flag, MetadataKind, RemoveKind};

    const REARM_INTERVAL: Duration = Duration::from_secs(600);
    const INTERVALS: RearmIntervals = RearmIntervals {
        periodic: REARM_INTERVAL,
        retry: REARM_RETRY_INTERVAL,
    };
    const WAIT: Duration = Duration::from_secs(5);

    fn test_inbox() -> (InboxSender, Inbox, mpsc::Receiver<()>) {
        let (wake, wakes) = mpsc::sync_channel(1);
        let (send, events) = Inbox::channel(&wake);
        (send, events, wakes)
    }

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
        let (send, events, wakes) = test_inbox();
        send.send(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        send.send(Ok(Event::new(EventKind::Remove(RemoveKind::File))
            .add_path(PathBuf::from("fresh/001.jpg"))));
        send.send(Err(notify::Error::generic("结束测试")));

        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch.scope).unwrap());
        watcher.run(
            events,
            INTERVALS,
            &CallbackState::default(),
            &callback,
            &wakes,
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
    fn backend_error_for_unlistable_root_emits_one_terminal_check() {
        let mut watcher = debouncer();
        watcher.merge("book".into());
        let (send, events, wakes) = test_inbox();
        send.send(Err(notify::Error::generic("终止通知")));
        send.send(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch).unwrap());
        watcher.run(
            events,
            INTERVALS,
            &CallbackState::default(),
            &callback,
            &wakes,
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
    fn backend_error_for_online_root_requests_a_check_before_rearm() {
        let root = tempfile::tempdir().unwrap();
        let (subscribed, subscriptions) = mpsc::channel();
        let (ready, received) = mpsc::channel();
        let worker = Worker::start_with_backend(
            RootId(1),
            root.path().to_owned(),
            Duration::ZERO,
            INTERVALS,
            None,
            Box::new(move |batch| ready.send(batch.scope).unwrap()),
            move |_, sender| {
                let sender = Arc::new(sender);
                subscribed.send(Arc::downgrade(&sender)).unwrap();
                Ok(sender)
            },
        )
        .unwrap();
        let original = subscriptions.recv_timeout(WAIT).unwrap();
        original
            .upgrade()
            .unwrap()
            .send(Err(notify::Error::generic("模拟通知后端报错")));
        assert_eq!(received.recv_timeout(WAIT).unwrap(), WatchScope::Overflow);
        assert!(subscriptions.try_recv().is_err());
        worker.stop();
        assert_eq!(
            received.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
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
            RearmIntervals {
                periodic: Duration::from_millis(500),
                ..INTERVALS
            },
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
    fn online_root_retries_a_failed_rearm_and_requests_one_root_check() {
        let root = tempfile::tempdir().unwrap();
        let intervals = RearmIntervals {
            periodic: Duration::from_millis(600),
            retry: Duration::from_millis(200),
        };
        let (subscribed, subscriptions) = mpsc::channel();
        let (ready, received) = mpsc::channel();
        let mut attempt = 0;
        let worker = Worker::start_with_backend(
            RootId(1),
            root.path().to_owned(),
            Duration::ZERO,
            intervals,
            None,
            Box::new(move |batch| ready.send((Instant::now(), batch.scope)).unwrap()),
            move |root, sender| {
                attempt += 1;
                let sender = Arc::new(sender);
                subscribed
                    .send((Instant::now(), root.to_owned(), Arc::downgrade(&sender)))
                    .unwrap();
                if attempt == 2 {
                    return Err(notify::Error::generic("模拟重订阅暂时失败").into());
                }
                Ok(sender)
            },
        )
        .unwrap();

        let (_, _, original) = subscriptions.recv_timeout(WAIT).unwrap();
        let (failed_at, _, _) = subscriptions.recv_timeout(WAIT).unwrap();
        let (retried_at, path, replacement) = subscriptions.recv_timeout(WAIT).unwrap();
        assert!(retried_at.duration_since(failed_at) >= intervals.retry);
        let (root_check_at, scope) = received.recv_timeout(WAIT).unwrap();
        assert!(root_check_at >= retried_at);
        assert_eq!(scope, WatchScope::Overflow);
        assert!(original.upgrade().is_none());
        replacement.upgrade().unwrap().send(Ok(
            Event::new(EventKind::Remove(RemoveKind::File)).add_path(path.join("new/001.jpg"))
        ));
        assert_eq!(
            received.recv_timeout(WAIT).unwrap().1,
            WatchScope::Directories(vec!["new".into()])
        );

        worker.stop();
        assert_eq!(
            received.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert!(matches!(
            subscriptions.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn stop_wakes_worker_waiting_for_the_next_rearm_attempt() {
        let root = tempfile::tempdir().unwrap();
        let (subscribed, subscriptions) = mpsc::channel();
        let (failed, failures) = mpsc::channel();
        let (ready, received) = mpsc::channel();
        let mut initial = true;
        let worker = Worker::start_with_backend(
            RootId(1),
            root.path().to_owned(),
            Duration::ZERO,
            RearmIntervals {
                periodic: Duration::from_millis(20),
                ..INTERVALS
            },
            None,
            Box::new(move |batch| ready.send(batch.scope).unwrap()),
            move |_, sender| {
                if std::mem::take(&mut initial) {
                    let sender = Arc::new(sender);
                    subscribed.send(Arc::clone(&sender)).unwrap();
                    return Ok(sender);
                }
                failed.send(()).unwrap();
                Err(notify::Error::generic("模拟重订阅持续失败").into())
            },
        )
        .unwrap();
        // 保持通知发送端存活，确保停止不依赖订阅释放时的唤醒。
        let _sender = subscriptions.recv_timeout(WAIT).unwrap();
        failures.recv_timeout(WAIT).unwrap();
        assert_eq!(
            received.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        let stopped_at = Instant::now();
        worker.stop();
        assert!(stopped_at.elapsed() < Duration::from_secs(1));
        assert_eq!(
            received.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert_eq!(
            failures.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn index_copy_events_do_not_request_a_scan() {
        let root = tempfile::tempdir().unwrap();
        let mut watcher = debouncer();
        watcher.root = root.path().to_owned();
        watcher.quiet = Duration::ZERO;
        let directory = watcher.root.join(".benzi");
        let temporary = directory.join("index.json.gz.tmp");
        let index = directory.join("index.json.gz");

        watcher.handle(Event::new(EventKind::Create(CreateKind::Folder)).add_path(directory));
        watcher.handle(Event::new(EventKind::Create(CreateKind::File)).add_path(temporary.clone()));
        watcher.handle(
            Event::new(EventKind::Modify(ModifyKind::Name(
                notify::event::RenameMode::Both,
            )))
            .add_path(temporary)
            .add_path(index),
        );
        assert_eq!(watcher.take_ready(), None);
    }

    #[test]
    fn late_directory_modifications_do_not_repeat_a_batch() {
        let root = tempfile::tempdir().unwrap();
        let mut watcher = debouncer();
        watcher.root = root.path().to_owned();
        watcher.quiet = Duration::ZERO;
        let book = watcher.root.join("book");
        let page = book.join("001.jpg");
        fs::create_dir(&book).unwrap();
        fs::write(&page, b"page").unwrap();
        let expected = Some(WatchScope::Directories(vec!["book".into()]));

        watcher.handle(Event::new(EventKind::Create(CreateKind::Folder)).add_path(book.clone()));
        assert_eq!(watcher.take_ready(), expected);
        for kind in [ModifyKind::Any, ModifyKind::Metadata(MetadataKind::Any)] {
            let event = Event::new(EventKind::Modify(kind));
            watcher.handle(event.clone().add_path(book.clone()));
            assert_eq!(watcher.take_ready(), None);
            watcher.handle(event.add_path(page.clone()));
            assert_eq!(watcher.take_ready(), expected);
        }
    }

    #[test]
    fn delivers_ready_paths_before_draining_a_full_slice() {
        let mut watcher = debouncer();
        watcher.quiet = Duration::ZERO;
        watcher.merge("quiet-book".into());
        let (send, events, wakes) = test_inbox();
        for _ in 0..MAX_EVENTS_PER_SLICE {
            send.send(Ok(Event::new(EventKind::Access(AccessKind::Any))));
        }
        send.send(Err(notify::Error::generic("队尾通知")));
        let (ready, received) = mpsc::channel();
        let callback: Ready = Box::new(move |batch| ready.send(batch.scope).unwrap());
        watcher.run(
            events,
            INTERVALS,
            &CallbackState::default(),
            &callback,
            &wakes,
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
        let (send, events, wakes) = test_inbox();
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
        watcher.run(events, INTERVALS, &callbacks, &callback, &wakes, |_| {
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
        let (send, events, wakes) = test_inbox();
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
        watcher.run(events, INTERVALS, &callbacks, &callback, &wakes, |_| {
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
