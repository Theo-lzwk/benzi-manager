use crate::{
    dto,
    error::{database, error, io as io_error, job, with_cause},
    events::{Event, Events},
    jobs, logging, paths,
    watch::{self, Check, Watchers},
};
use benzi_core::{
    config::AppInfo,
    db::{
        repo::{jobs as repo_jobs, roots, settings, EditionId, RootId, VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
    jobs::{Scheduler, SchedulerConfig},
    pages::EditionSource,
    volumes::{
        PlatformVolumeProbe, VolumeEvent, VolumeMonitor, VolumeMonitorError, VolumeProbe,
        DEFAULT_INTERVAL,
    },
    watch::{RootWatcher, WatchBatch},
};
use benzi_ipc::{IpcError, ServicesState, ServicesStatus};
use rusqlite::{params, OptionalExtension};
use std::{
    collections::HashSet,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub(crate) struct AppState {
    pub(crate) info: AppInfo,
    pub(crate) schema_version: u32,
    pub(crate) logs_opener: logging::LogsOpener,
    pub(crate) data_dir_opener: fn(&Path) -> Result<(), IpcError>,
    pub(crate) explorer_launcher: Option<crate::reveal::Launcher>,
    service: Result<Arc<Service>, IpcError>,
    lock: Option<File>,
    window_fault: OnceLock<IpcError>,
}

impl AppState {
    pub(crate) fn open_logged(
        info: Result<AppInfo, benzi_core::config::ConfigError>,
        started: Instant,
        sink: impl Fn(Event) + Send + 'static,
    ) -> Self {
        let info = match info {
            Ok(info) => info,
            Err(cause) => {
                let error = with_cause(ErrorCode::Io, &cause);
                logging::startup_error("解析运行目录", &error);
                return Self::fault(
                    AppInfo {
                        install_mode: benzi_core::config::InstallMode::Portable,
                        version: env!("CARGO_PKG_VERSION"),
                        data_dir: PathBuf::new(),
                        library: None,
                        library_readable: false,
                    },
                    0,
                    error,
                );
            }
        };
        Self::open_for_window(
            info,
            sink,
            Arc::new(PlatformVolumeProbe),
            started,
            logging::install,
            logging::startup_error,
        )
    }

    pub(crate) fn open_for_window(
        info: AppInfo,
        sink: impl Fn(Event) + Send + 'static,
        probe: Arc<dyn VolumeProbe>,
        started: Instant,
        data_ready: impl FnOnce(&Path),
        report_error: impl Fn(&str, &IpcError),
    ) -> Self {
        Self::open_inner(info.clone(), sink, probe, started, data_ready, report_error)
            .unwrap_or_else(|error| Self::fault(info, 0, error))
    }

    fn fault(info: AppInfo, schema_version: u32, error: IpcError) -> Self {
        Self {
            info,
            schema_version,
            logs_opener: logging::open_logs,
            data_dir_opener: crate::reveal::data_dir,
            explorer_launcher: crate::reveal::LAUNCHER,
            service: Err(error),
            lock: None,
            window_fault: OnceLock::new(),
        }
    }

    #[cfg(test)]
    pub(crate) fn open(
        info: AppInfo,
        sink: impl Fn(Event) + Send + 'static,
    ) -> Result<Self, IpcError> {
        Self::open_with_probe(info, sink, Arc::new(PlatformVolumeProbe))
    }

    #[cfg(test)]
    pub(crate) fn open_with_probe(
        info: AppInfo,
        sink: impl Fn(Event) + Send + 'static,
        probe: Arc<dyn VolumeProbe>,
    ) -> Result<Self, IpcError> {
        Self::open_inner(info, sink, probe, Instant::now(), |_| {}, |_, _| {})
    }

    fn open_inner(
        mut info: AppInfo,
        sink: impl Fn(Event) + Send + 'static,
        probe: Arc<dyn VolumeProbe>,
        started: Instant,
        data_ready: impl FnOnce(&Path),
        report_error: impl Fn(&str, &IpcError),
    ) -> Result<Self, IpcError> {
        info.data_dir = paths::resolve(&info.data_dir)
            .map_err(io_error)
            .inspect_err(|e| report_error("规范化数据目录", e))?;
        let mut entries =
            match paths::check_data_dir(&info.data_dir, info.library.as_deref(), probe.as_ref())
                .inspect_err(|e| report_error("主库与根目录清单预检", e))?
            {
                paths::DataPreflight::Verified(entries) => entries,
                paths::DataPreflight::DatabaseFault {
                    schema_version,
                    error,
                } => {
                    report_error("主库与根目录清单预检", &error);
                    return Ok(Self::fault(info, schema_version, error));
                }
            };
        fs::create_dir_all(&info.data_dir)
            .map_err(io_error)
            .inspect_err(|e| report_error("创建数据目录", e))?;
        data_ready(&info.data_dir);
        let lock = paths::lock(&info.data_dir).inspect_err(|e| report_error("锁定数据目录", e))?;
        let restore_failed = match crate::backup::apply_pending(&info.data_dir, probe.as_ref()) {
            crate::backup::Restore::Done(restored) => {
                entries = restored;
                false
            }
            crate::backup::Restore::Nothing => false,
            crate::backup::Restore::Failed(e) => {
                report_error("恢复备份", &e);
                true
            }
            crate::backup::Restore::Fatal(e) => {
                // 数据目录不可信：不打开主库，避免新建空库或继续写入。
                report_error("恢复备份", &e);
                drop(lock);
                let schema_version = paths::read_existing_db(&info.data_dir.join("library.db"))
                    .ok()
                    .and_then(|db| paths::schema_version(&db).ok())
                    .unwrap_or_default();
                return Ok(Self::fault(info, schema_version, e));
            }
        };
        let library = LibraryDb::open(&info.data_dir)
            .map(Arc::new)
            .map_err(database)
            .inspect_err(|e| report_error("打开或迁移主库", e));
        let schema_version = library
            .as_ref()
            .ok()
            .and_then(|db| db.read(paths::schema_version).ok())
            .or_else(|| {
                paths::read_existing_db(&info.data_dir.join("library.db"))
                    .ok()
                    .and_then(|db| paths::schema_version(&db).ok())
            })
            .unwrap_or_default();
        let service = library.and_then(|library| {
            library.write(resume_index_decisions).map_err(database)?;
            let mut manifest = paths::RootsManifest::new(entries);
            manifest
                .try_sync(&library, &info.data_dir, probe.as_ref())
                .inspect_err(|e| report_error("同步根目录清单", e))?;
            let thumbs = ThumbsDb::open(&info.data_dir)
                .map(Arc::new)
                .map_err(database)
                .inspect_err(|e| report_error("打开或迁移缩略图库", e))?;
            let events = Events::start(sink)
                .map_err(io_error)
                .inspect_err(|e| report_error("启动事件服务", e))?;
            let service = Service::new(library, thumbs, &info, events, probe, manifest, started);
            service
                .backups
                .failed
                .store(restore_failed, Ordering::Release);
            Ok(service)
        });
        Ok(Self {
            info,
            schema_version,
            logs_opener: logging::open_logs,
            data_dir_opener: crate::reveal::data_dir,
            explorer_launcher: crate::reveal::LAUNCHER,
            service,
            lock: Some(lock),
            window_fault: OnceLock::new(),
        })
    }

    pub(crate) fn verified_data_dir(&self) -> Option<&Path> {
        self.lock.as_ref().map(|_| self.info.data_dir.as_path())
    }

    pub(crate) fn webview_data_dir(&self) -> Option<PathBuf> {
        self.verified_data_dir().map(|data| data.join("webview2"))
    }

    pub(crate) fn set_window_fault(&self, error: IpcError) {
        let _ = self.window_fault.set(error);
    }

    pub(crate) fn services_status(&self) -> ServicesStatus {
        if let Some(error) = self.window_fault.get() {
            return failed_services(error.clone());
        }
        match &self.service {
            Ok(service) => service.services.get().cloned().unwrap_or(ServicesStatus {
                state: ServicesState::Starting,
                error: None,
            }),
            Err(error) => failed_services(error.clone()),
        }
    }

    pub(crate) fn service(&self) -> Result<Arc<Service>, IpcError> {
        if let Some(error) = self.window_fault.get() {
            return Err(error.clone());
        }
        self.service.clone()
    }

    pub(crate) fn start(&self) {
        if let Ok(service) = self.service() {
            service.start();
        }
    }

    pub(crate) fn shutdown(&self) {
        if let Ok(service) = &self.service {
            service.shutdown();
        }
    }
}

fn failed_services(error: IpcError) -> ServicesStatus {
    ServicesStatus {
        state: ServicesState::Failed,
        error: Some(error),
    }
}

pub(crate) struct Service {
    pub(crate) remote: Mutex<crate::remote::RemoteServerManager>,
    pub(crate) gloss: crate::gloss::Translator,
    pub(crate) backups: crate::backup::Backups,
    pub(crate) import_session: crate::local_import::ImportSession,
    pub(crate) vocabulary: Mutex<crate::online::Vocabulary>,
    pub(crate) copies: crate::index_copies::Copies,
    pub(crate) db: Arc<LibraryDb>,
    pub(crate) page_thumbs: benzi_core::thumbs::PageThumbCache,
    pub(crate) catalogs: Arc<benzi_core::pages::CatalogCache>,
    pub(crate) thumbs: Arc<ThumbsDb>,
    pub(crate) data_dir: PathBuf,
    pub(crate) library_dir: Option<PathBuf>,
    pub(crate) events: Events,
    pub(crate) probe: Arc<dyn VolumeProbe>,
    pub(crate) roots_gate: Mutex<paths::RootsManifest>,
    pub(crate) removing_roots: Arc<Mutex<HashSet<RootId>>>,
    started: Instant,
    services: OnceLock<ServicesStatus>,
    monitor: OnceLock<Result<Arc<VolumeMonitor>, IpcError>>,
    scheduler: OnceLock<Result<Arc<Scheduler>, IpcError>>,
    notes: Sender<Note>,
    receiver: Mutex<Option<Receiver<Note>>>,
    watchers: Mutex<Watchers<RealWatchFactory>>,
    stopping: AtomicBool,
}

pub(crate) struct RootRemoval<'a> {
    service: &'a Service,
    root: RootId,
}

impl<'a> RootRemoval<'a> {
    pub(crate) fn mark(service: &'a Service, root: RootId) -> Result<Self, IpcError> {
        service
            .removing_roots
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?
            .insert(root);
        Ok(Self { service, root })
    }
}

impl Drop for RootRemoval<'_> {
    fn drop(&mut self) {
        if let Ok(mut roots) = self.service.removing_roots.lock() {
            roots.remove(&self.root);
        }
    }
}

enum Note {
    Volume(VolumeEvent),
    Watch(WatchBatch, u64),
    Stop,
    Changed,
}

struct RealWatchFactory {
    db: Arc<LibraryDb>,
    notes: Sender<Note>,
}

impl watch::Factory for RealWatchFactory {
    type Watch = RootWatcher;

    fn readable(&self, path: &Path) -> bool {
        paths::listable(path).is_ok()
    }

    fn start(&self, root: RootId, path: &Path, generation: u64) -> Option<Self::Watch> {
        let notes = self.notes.clone();
        match RootWatcher::start_with_db(
            root,
            path.to_owned(),
            self.db.clone(),
            None,
            Box::new(move |batch| {
                let _ = notes.send(Note::Watch(batch, generation));
            }),
        ) {
            Ok(watcher) => Some(watcher),
            Err(e) => {
                let code = match e {
                    benzi_core::watch::WatchError::Database(e) => e.code(),
                    benzi_core::watch::WatchError::Unsupported => ErrorCode::NotImplemented,
                    _ => ErrorCode::Io,
                };
                log::warn!("根监控启动失败 root={} code={}", root.0, code.as_str());
                None
            }
        }
    }
}

impl Service {
    fn new(
        db: Arc<LibraryDb>,
        thumbs: Arc<ThumbsDb>,
        info: &AppInfo,
        events: Events,
        probe: Arc<dyn VolumeProbe>,
        manifest: paths::RootsManifest,
        started: Instant,
    ) -> Arc<Self> {
        let (notes, receiver) = mpsc::channel();
        let service = Arc::new(Self {
            remote: Default::default(),
            gloss: Default::default(),
            backups: Default::default(),
            import_session: Default::default(),
            vocabulary: Default::default(),
            copies: Default::default(),
            watchers: Mutex::new(Watchers::new(RealWatchFactory {
                db: db.clone(),
                notes: notes.clone(),
            })),
            db,
            page_thumbs: Default::default(),
            catalogs: Arc::default(),
            thumbs,
            data_dir: info.data_dir.clone(),
            library_dir: info.library.clone(),
            events,
            probe,
            roots_gate: Mutex::new(manifest),
            removing_roots: Arc::new(Mutex::new(HashSet::new())),
            services: OnceLock::new(),
            started,
            monitor: OnceLock::new(),
            scheduler: OnceLock::new(),
            notes,
            receiver: Mutex::new(Some(receiver)),
            stopping: AtomicBool::new(false),
        });
        // 首次从书架或手机搜索时也可用本地译名。缺失、损坏或路径受限均不阻断启动。
        if service.data_dir.join("ehtag").exists() {
            let _ = service.local_dictionary();
        }
        service
    }

    fn start(self: &Arc<Self>) {
        let Some(receiver) = self.receiver.lock().ok().and_then(|mut r| r.take()) else {
            return;
        };
        let service = self.clone();
        if let Err(e) = thread::Builder::new()
            .name("benzi-supervisor".into())
            .spawn(move || service.supervise(receiver))
        {
            let error = with_cause(ErrorCode::Internal, &e);
            let _ = self.monitor.set(Err(error.clone()));
            let _ = self.scheduler.set(Err(error.clone()));
            self.publish_services(Err(error));
        }
    }

    fn publish_services(&self, result: Result<(), IpcError>) {
        let status = match result {
            Ok(()) => {
                log::info!(
                    "后台服务就绪 用时={:.3}s",
                    self.started.elapsed().as_secs_f64()
                );
                ServicesStatus {
                    state: ServicesState::Ready,
                    error: None,
                }
            }
            Err(e) => {
                logging::startup_error("初始化卷监控或任务调度", &e);
                failed_services(e)
            }
        };
        if self.services.set(status.clone()).is_ok() {
            self.events.send(Event::Services(status));
        }
    }

    fn supervise(self: Arc<Self>, receiver: Receiver<Note>) {
        let notes = self.notes.clone();
        let monitor = VolumeMonitor::start(
            self.db.clone(),
            self.probe.clone(),
            DEFAULT_INTERVAL,
            Box::new(move |event| {
                let _ = notes.send(Note::Volume(event));
            }),
        )
        .map(Arc::new)
        .map_err(|e| match e {
            VolumeMonitorError::Database(e) => database(e),
            VolumeMonitorError::Platform(e) => crate::error::platform(e),
            e => with_cause(ErrorCode::Internal, &e),
        });
        let _ = self.monitor.set(monitor.clone());
        let gate = self.roots_gate.lock();
        let scheduler = monitor.and_then(|monitor| {
            if self.stopping.load(Ordering::Acquire) {
                return Err(error(ErrorCode::Cancelled));
            }
            if gate.is_err() {
                return Err(error(ErrorCode::Internal));
            }
            let needs_hash = self
                .thumbs
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM covers WHERE dhash IS NULL)",
                        [],
                        |row| row.get::<_, bool>(0),
                    )?)
                })
                .map_err(database)?;
            self.db
                .write(move |tx| {
                    prepare_jobs(tx)?;
                    if needs_hash {
                        repo_jobs::enqueue(tx, &jobs::gc_job(), now_ms())?;
                    }
                    Ok(())
                })
                .map_err(database)?;
            let (opts, log_level_configured) = self
                .db
                .read(|conn| {
                    let view = conn.unchecked_transaction()?;
                    Ok((
                        settings::get(&view)?,
                        settings::log_level_configured(&view)?,
                    ))
                })
                .map_err(database)?;
            if log_level_configured {
                logging::set_level(opts.log_level);
            }
            let events = self.events.clone();
            Scheduler::start(
                self.db.clone(),
                jobs::handlers(&self),
                monitor,
                SchedulerConfig {
                    cover_limit: cover_limit(&opts),
                    ..SchedulerConfig::default()
                },
                Box::new(move |summary| events.send(Event::Jobs(dto::jobs(summary)))),
            )
            .map(Arc::new)
            .map_err(job)
        });
        let _ = self.scheduler.set(scheduler.clone());
        crate::index_copies::Copies::start(&self);
        drop(gate);
        if scheduler.is_ok() {
            self.start_remote();
        }
        self.publish_services(scheduler.map(drop));
        let mut next_backup = Instant::now();
        while !self.stopping.load(Ordering::Acquire) {
            if Instant::now() >= next_backup {
                if self.schedule_backup().is_err() {
                    log::warn!("检查自动备份失败");
                }
                next_backup = Instant::now() + Duration::from_secs(3600);
            }
            let deadline = self
                .watchers
                .lock()
                .ok()
                .and_then(|w| w.deadline())
                .map_or(next_backup, |d| d.min(next_backup));
            let result = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            if self.stopping.load(Ordering::Acquire) {
                break;
            }
            let response = match result {
                Ok(Note::Volume(event)) => self.handle_volume(event),
                Ok(Note::Watch(batch, generation)) => {
                    self.watch_update(|w| w.batch(batch, generation, Instant::now()))
                }
                Ok(Note::Changed) => Ok(()),
                Ok(Note::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => Ok(()),
            };
            let retry = self.watch_update(|w| w.retry_due(Instant::now()));
            if let Err(e) = response.and(retry) {
                log::warn!(
                    "后台状态更新失败 code={}",
                    crate::error::core_code(e.code).as_str()
                );
            }
        }
        self.stop_workers();
    }

    pub(crate) fn shutdown(&self) {
        if !self.stopping.swap(true, Ordering::AcqRel) {
            self.stop_remote();
            self.gloss.stop();
            self.stop_workers();
            self.copies.shutdown();
            let _ = self.notes.send(Note::Stop);
            self.events.stop();
        }
    }

    fn stop_workers(&self) {
        if let Ok(monitor) = self.monitor() {
            monitor.stop_shared();
        }
        if let Ok(mut watches) = self.watchers.lock() {
            watches.stop();
        }
        if let Ok(scheduler) = self.scheduler() {
            if let Err(e) = scheduler.shutdown(Duration::from_secs(2)) {
                log::warn!("调度器关闭 code={}", e.code().as_str());
            }
        }
    }

    pub(crate) fn monitor(&self) -> Result<Arc<VolumeMonitor>, IpcError> {
        self.monitor
            .get()
            .cloned()
            .unwrap_or_else(|| Err(error(ErrorCode::Busy)))
    }

    pub(crate) fn scheduler(&self) -> Result<Arc<Scheduler>, IpcError> {
        self.scheduler
            .get()
            .cloned()
            .unwrap_or_else(|| Err(error(ErrorCode::Busy)))
    }

    pub(crate) fn refresh_volume_status(&self) {
        if let Ok(monitor) = self.monitor() {
            if let Err(e) = monitor.check_now() {
                log::warn!("无法刷新卷状态 code={}", e.code());
            }
        }
    }

    pub(crate) fn refresh_watches(&self) -> Result<(), IpcError> {
        let checks = self
            .watchers
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?
            .refresh(Instant::now());
        let _ = self.notes.send(Note::Changed);
        self.queue_checks(checks)
    }

    pub(crate) fn wake(&self) {
        if let Ok(scheduler) = self.scheduler() {
            scheduler.wake();
        }
    }

    pub(crate) fn is_online(&self, volume: VolumeId) -> bool {
        self.monitor().ok().and_then(|m| m.mount(volume)).is_some()
    }

    pub(crate) fn watch_online(&self, root: RootId, volume: VolumeId, path: PathBuf) {
        if !self.stopping.load(Ordering::Acquire) {
            if let Ok(mut watchers) = self.watchers.lock() {
                watchers.online(root, volume, path, Instant::now(), false);
            }
            let _ = self.notes.send(Note::Changed);
        }
    }

    pub(crate) fn stop_watching(&self, root: RootId) -> Result<(), IpcError> {
        self.watchers
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?
            .remove(root);
        let _ = self.notes.send(Note::Changed);
        Ok(())
    }

    fn watch_update(
        &self,
        update: impl FnOnce(&mut Watchers<RealWatchFactory>) -> Vec<Check>,
    ) -> Result<(), IpcError> {
        let _roots = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        if self.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let checks = {
            let mut watchers = self
                .watchers
                .lock()
                .map_err(|_| error(ErrorCode::Internal))?;
            update(&mut watchers)
        };
        self.queue_checks(checks)
    }

    fn queue_checks(&self, checks: Vec<Check>) -> Result<(), IpcError> {
        if checks.is_empty() {
            return Ok(());
        }
        let checks = self
            .db
            .write(move |tx| {
                let mut queued = Vec::with_capacity(checks.len());
                for check in checks {
                    let mut spec = jobs::scan_job(
                        check.root,
                        check.volume,
                        benzi_ipc::ScanMode::Incremental,
                        check.subtree,
                    );
                    if let Some(key) = &spec.dedupe_key {
                        let running = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM jobs WHERE dedupe_key=?1 AND state='running')",
                        [key],
                        |r| r.get::<_, bool>(0),
                    )?;
                        if running {
                            // 运行中的扫描可能已经经过这个范围，保留一次后续检查。
                            spec.dedupe_key = Some(format!("{key}:follow-up:"));
                        }
                    }
                    repo_jobs::enqueue(tx, &spec, now_ms())?;
                    queued.push((check.root, check.reason));
                }
                Ok(queued)
            })
            .map_err(database)?;
        for (root, reason) in checks {
            log::info!("监控补查 root={} 原因={reason}", root.0);
        }
        self.wake();
        Ok(())
    }

    fn handle_volume(&self, event: VolumeEvent) -> Result<(), IpcError> {
        self.catalogs.clear();
        self.wake();
        let volume = event.volume_id;
        let found = self
            .db
            .read(|conn| {
                Ok(roots::list_volumes(conn)?
                    .into_iter()
                    .find(|v| v.id == volume))
            })
            .map_err(database)?;
        if let Some(found) = found {
            self.events
                .send(Event::Volume(dto::volume(found, event.mount.as_deref())?));
        }
        let works = self.db.read(|conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT DISTINCT e.work_id FROM editions e JOIN roots r ON r.id=e.root_id WHERE r.volume_id=?1 LIMIT 1001",
            )?;
            let rows = stmt.query_map([volume], |r| r.get(0).map(benzi_ipc::WorkId))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        }).map_err(database)?;
        self.events.changes(vec![], works, vec![]);

        let _roots = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        if self.stopping.load(Ordering::Acquire) {
            return Ok(());
        }
        let enabled = self
            .db
            .read(|conn| {
                let mut stmt = conn.prepare_cached(
                    "SELECT id,rel_path FROM roots WHERE volume_id=?1 AND enabled",
                )?;
                let rows = stmt.query_map([volume], |r| {
                    Ok((r.get::<_, RootId>(0)?, r.get::<_, String>(1)?))
                })?;
                Ok(rows.collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()?)
            })
            .map_err(database)?;
        {
            let mut watchers = self
                .watchers
                .lock()
                .map_err(|_| error(ErrorCode::Internal))?;
            if event.mount.is_none() {
                watchers.offline(volume);
            }
            for change in event.roots {
                // 按最新快照校验旧通知，避免删除后或换盘后重挂旧路径。
                let latest = self
                    .monitor()
                    .ok()
                    .and_then(|m| m.resolve_root_path(change.root_id));
                if latest != change.path {
                    continue;
                }
                let Some(rel) = enabled.get(&change.root_id) else {
                    watchers.remove(change.root_id);
                    continue;
                };
                if let Some(path) = change.path {
                    if !watchers.is_attached(change.root_id, &path) {
                        self.queue_checks(vec![Check {
                            root: change.root_id,
                            volume,
                            subtree: None,
                            reason: "卷重新可用或挂载点变化",
                        }])?;
                        watchers.online(change.root_id, volume, path, Instant::now(), false);
                    }
                } else if let Some(mount) = &event.mount {
                    let path =
                        benzi_platform::volume_path(mount, rel).map_err(crate::error::platform)?;
                    watchers.unavailable(change.root_id, path, Instant::now());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn edition_now(
        &self,
        id: EditionId,
    ) -> Result<
        Option<(
            benzi_core::db::repo::editions::Edition,
            benzi_core::pages::EditionSource,
        )>,
        DbError,
    > {
        self.db.read(|conn| {
            let view = conn.unchecked_transaction()?;
            let edition = benzi_core::db::repo::editions::get(&view, id)?;
            let source = benzi_core::query::edition_source(&view, id)?;
            Ok(edition.zip(source))
        })
    }

    pub(crate) fn volume_serial(&self, volume: VolumeId) -> Result<Option<u32>, DbError> {
        self.db.read(|conn| {
            Ok(conn
                .query_row("SELECT serial FROM volumes WHERE id=?1", [volume], |r| {
                    r.get(0)
                })
                .optional()?)
        })
    }

    pub(crate) fn fresh_mount(&self, volume: VolumeId) -> Result<Option<PathBuf>, ErrorCode> {
        let Some(serial) = self.volume_serial(volume).map_err(|e| e.code())? else {
            return Ok(None);
        };
        let mounts = self
            .probe
            .mounted_volumes()
            .map_err(|e| ErrorCode::parse(e.code()).unwrap_or(ErrorCode::Io))?;
        Ok(mounts
            .volumes
            .into_iter()
            .find(|v| v.serial == serial)
            .map(|v| v.mount))
    }

    pub(crate) fn root_mount(&self, source: &EditionSource) -> Result<PathBuf, ErrorCode> {
        source.validate().map_err(|e| e.code())?;
        self.available_mount(source.volume_id, &source.root_rel_path)
    }

    pub(crate) fn available_mount(
        &self,
        volume: VolumeId,
        rel: &str,
    ) -> Result<PathBuf, ErrorCode> {
        let mount = self.fresh_mount(volume)?.ok_or(ErrorCode::LibraryOffline)?;
        let root =
            benzi_platform::volume_path(&mount, rel).map_err(|_| ErrorCode::PathNotAllowed)?;
        let resolved_mount = mount
            .canonicalize()
            .map_err(|_| ErrorCode::LibraryOffline)?;
        let root = root.canonicalize().map_err(root_access_error)?;
        if !paths::within(&root, &resolved_mount) {
            log::warn!("拒绝访问卷挂载点之外的资料根目录");
            return Err(ErrorCode::PathNotAllowed);
        }
        paths::listable(&root).map_err(root_access_error)?;
        Ok(mount)
    }
}

fn root_access_error(error: std::io::Error) -> ErrorCode {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => ErrorCode::RootMissing,
        ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
        _ => ErrorCode::Io,
    }
}

pub(crate) fn cover_limit(settings: &settings::Settings) -> usize {
    settings.thumb_threads.map_or_else(
        || SchedulerConfig::default().cover_limit,
        |count| count as usize,
    )
}

fn resume_index_decisions(tx: &rusqlite::Transaction<'_>) -> Result<(), DbError> {
    // 上次退出时未答复的提示按普通登记继续；已请求的恢复由持久任务继续。
    let pending = tx.prepare("SELECT id FROM roots WHERE EXISTS(SELECT 1 FROM settings WHERE key='index.pending.'||roots.id)
        AND NOT EXISTS(SELECT 1 FROM jobs WHERE kind='restore_index' AND target_id=roots.id AND state IN ('queued','running'))")?
        .query_map([],|r|r.get::<_,RootId>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for root in pending {
        benzi_core::index_copy::finish_registration(tx, root)?;
    }
    Ok(())
}

fn prepare_jobs(tx: &rusqlite::Transaction<'_>) -> Result<(), DbError> {
    tx.execute(
        "UPDATE jobs SET state='cancelled',updated_at=?1,finished_at=?1
         WHERE state IN ('queued','running') AND (
             (target_kind='root' AND NOT EXISTS (SELECT 1 FROM roots WHERE id=jobs.target_id)) OR
             (target_kind='edition' AND NOT EXISTS (SELECT 1 FROM editions WHERE id=jobs.target_id)) OR
             (target_kind='work' AND NOT EXISTS (SELECT 1 FROM works WHERE id=jobs.target_id)))",
        params![now_ms()],
    )?;
    tx.execute(
        "UPDATE jobs SET resource = (
            SELECT 'io:' || r.volume_id FROM editions e JOIN roots r ON r.id=e.root_id
            WHERE e.id=jobs.target_id
         )
         WHERE kind='cover' AND target_kind='edition' AND state IN ('queued','running')",
        [],
    )?;
    Ok(())
}

pub(crate) fn work_ids(conn: &rusqlite::Connection, root: RootId) -> Result<Vec<WorkId>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT DISTINCT work_id FROM editions WHERE root_id=?1")?;
    let rows = stmt.query_map([root], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
