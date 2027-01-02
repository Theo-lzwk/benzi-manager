use crate::{
    dto,
    error::{database, error, io as io_error, job, with_cause},
    events::{Delivery, Event, Events},
    jobs,
    libraries::{Opened, RuntimePool, Shutdown},
    logging, paths,
    registry::{Catalog, Record},
    selection::{Context, WindowSelection, WriteBarrier, MAIN},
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

#[cfg(test)]
#[path = "selection/tests.rs"]
pub(crate) mod selection_tests;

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
    // 仅供旧测试比较启动对象，生产入口一律通过窗口请求或固定的旧共享归属。
    #[cfg(test)]
    service: Result<std::sync::Weak<Service>, IpcError>,
    pool: Arc<RuntimePool>,
    management: Mutex<()>,
    desktop: Result<WindowSelection, IpcError>,
    pub(crate) catalog: Option<Arc<crate::registry::Catalog>>,
    lock: Option<File>,
    window_fault: OnceLock<IpcError>,
}

impl AppState {
    pub(crate) fn open_logged(
        info: Result<AppInfo, benzi_core::config::ConfigError>,
        started: Instant,
        sink: impl Fn(Delivery) + Send + 'static,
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
        Self::open_inner(
            info.clone(),
            sink,
            Arc::new(PlatformVolumeProbe),
            started,
            logging::install,
            logging::startup_error,
        )
        .unwrap_or_else(|error| Self::fault(info, 0, error))
    }

    #[cfg(test)]
    pub(crate) fn open_for_window(
        info: AppInfo,
        sink: impl Fn(Event) + Send + 'static,
        probe: Arc<dyn VolumeProbe>,
        started: Instant,
        data_ready: impl FnOnce(&Path),
        report_error: impl Fn(&str, &IpcError),
    ) -> Self {
        Self::open_inner(
            info.clone(),
            move |d| sink(d.event),
            probe,
            started,
            data_ready,
            report_error,
        )
        .unwrap_or_else(|error| Self::fault(info, 0, error))
    }

    fn fault(info: AppInfo, schema_version: u32, error: IpcError) -> Self {
        Self {
            info,
            schema_version,
            logs_opener: logging::open_logs,
            data_dir_opener: crate::reveal::data_dir,
            explorer_launcher: crate::reveal::LAUNCHER,
            desktop: Err(error.clone()),
            pool: Arc::default(),
            management: Mutex::new(()),
            #[cfg(test)]
            service: Err(error),
            catalog: None,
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
        // 旧服务测试使用一个预建的单库夹具。新装生产入口由 open_for_window 独立覆盖。
        Self::open_inner(
            info,
            move |d| sink(d.event),
            probe,
            Instant::now(),
            |data| {
                if !data.join("registry.json").exists()
                    && !crate::libraries::has_legacy_assets(data).unwrap()
                {
                    drop(LibraryDb::open(data).unwrap());
                }
            },
            |_, _| {},
        )
    }

    fn open_inner(
        mut info: AppInfo,
        sink: impl Fn(Delivery) + Send + 'static,
        probe: Arc<dyn VolumeProbe>,
        started: Instant,
        data_ready: impl FnOnce(&Path),
        report_error: impl Fn(&str, &IpcError),
    ) -> Result<Self, IpcError> {
        let absolute = std::path::absolute(&info.data_dir).map_err(io_error)?;
        paths::check_directory(&absolute)?;
        info.data_dir = paths::resolve(&absolute)
            .map_err(io_error)
            .inspect_err(|e| report_error("规范化数据目录", e))?;
        if let paths::DataPreflight::DatabaseFault {
            schema_version,
            error,
        } = paths::check_data_dir(&info.data_dir, info.library.as_deref(), probe.as_ref())
            .inspect_err(|e| report_error("主库与根目录清单预检", e))?
        {
            report_error("主库与根目录清单预检", &error);
            return Ok(Self::fault(info, schema_version, error));
        }
        let initial = match crate::libraries::preflight(&info.data_dir, probe.as_ref()) {
            Ok(index) => index,
            Err(error) => {
                report_error("资料库登记预检", &error);
                return Ok(Self::fault(info, 0, error));
            }
        };
        fs::create_dir_all(&info.data_dir)
            .map_err(io_error)
            .inspect_err(|e| report_error("创建数据目录", e))?;
        let lock = paths::lock(&info.data_dir).inspect_err(|e| report_error("锁定数据目录", e))?;
        let index = crate::libraries::preflight(&info.data_dir, probe.as_ref())?;
        if index != initial {
            return Err(error(ErrorCode::Conflict));
        }
        let index = crate::partition::startup(
            &info.data_dir,
            info.library.as_deref(),
            probe.as_ref(),
            index,
        )
        .inspect_err(|e| report_error("核验资料库拆分和恢复", e))?;
        data_ready(&info.data_dir);
        let (index, opened) =
            match crate::libraries::open(&info.data_dir, index, probe.as_ref(), &report_error) {
                Ok(result) => result,
                Err(e) => {
                    report_error("打开或迁移主库", &e);
                    let schema_version = paths::read_existing_db(&info.data_dir.join("library.db"))
                        .ok()
                        .and_then(|db| paths::schema_version(&db).ok())
                        .unwrap_or_default();
                    let mut state = Self::fault(info, schema_version, e);
                    state.lock = Some(lock);
                    return Ok(state);
                }
            };
        let catalog = Arc::new(Catalog::new(
            info.data_dir.clone(),
            index,
            probe.clone(),
            lock,
            info.library.clone(),
        ));
        let Some(opened) = opened else {
            let mut state = Self::fault(
                info,
                0,
                error(ErrorCode::NotFound).with_detail("请选择或新建资料库"),
            );
            state
                .pool
                .remote
                .initialize(&state.pool, &catalog, None, &report_error);
            state.pool.events.install(sink);
            let mut window = WindowSelection::empty(MAIN, catalog.clone(), state.shutdown_signal());
            window.attach(state.pool.events.clone());
            state.desktop = Ok(window);
            state.catalog = Some(catalog);
            return Ok(state);
        };
        let scoped = opened.info(&info);
        info.library.clone_from(&scoped.library);
        info.library_readable = scoped.library_readable;
        let schema_version = opened.db.read(paths::schema_version).map_err(database)?;
        let record = opened.record.clone();
        let mut state = Self::fault(info, schema_version, error(ErrorCode::NotFound));
        state.catalog = Some(catalog.clone());
        state.pool.events.install(sink);
        state
            .pool
            .remote
            .initialize(&state.pool, &catalog, Some(&opened), &report_error);
        let service = Service::build(opened, catalog.clone(), &state.pool, started, &report_error);
        let result = service.and_then(|service| {
            state.pool.insert_initial(service.clone());
            let desktop = WindowSelection::initial(MAIN, &state, &record.library_uid)
                .inspect_err(|e| report_error("绑定主窗口资料库", e))?;
            Ok((service, desktop))
        });
        match result {
            Ok((_service, mut desktop)) => {
                #[cfg(test)]
                {
                    state.service = Ok(Arc::downgrade(&_service));
                }
                desktop.attach(state.pool.events.clone());
                state.desktop = Ok(desktop);
            }
            Err(e) => {
                state.pool.shutdown();
                catalog.released(&record);
                #[cfg(test)]
                {
                    state.service = Err(e.clone());
                }
                state.desktop = Err(e);
            }
        }
        Ok(state)
    }

    pub(crate) fn verified_data_dir(&self) -> Option<&Path> {
        (self.catalog.is_some() || self.lock.is_some()).then_some(self.info.data_dir.as_path())
    }

    pub(crate) fn webview_data_dir(&self) -> Option<PathBuf> {
        self.verified_data_dir().map(|data| data.join("webview2"))
    }

    pub(crate) fn set_window_fault(&self, error: IpcError) {
        self.pool.events.select(None);
        let _ = self.window_fault.set(error);
    }

    /// 只信宿主收到的主文档加载开始事件。读取启动信息和迟到的加载完成都不改变选择。
    pub(crate) fn page_load(&self, label: &str, event: tauri::webview::PageLoadEvent) {
        if label != MAIN || event != tauri::webview::PageLoadEvent::Started {
            return;
        }
        let Ok(window) = self.desktop() else { return };
        if let Err(e) = window.document_started(label) {
            logging::startup_error("重新绑定窗口资料库", &e);
            self.set_window_fault(e);
        }
    }

    #[cfg(test)]
    pub(crate) fn services_status(&self) -> ServicesStatus {
        match self.service() {
            Ok(service) => service.services_status(),
            Err(error) => failed_services(error),
        }
    }

    #[cfg(test)]
    pub(crate) fn service(&self) -> Result<Arc<Service>, IpcError> {
        if let Some(error) = self.window_fault.get() {
            return Err(error.clone());
        }
        self.service
            .as_ref()
            .map_err(Clone::clone)?
            .upgrade()
            .filter(|s| !s.is_stopping())
            .ok_or_else(|| error(ErrorCode::Cancelled))
    }

    pub(crate) fn management_guard(&self) -> Result<std::sync::MutexGuard<'_, ()>, IpcError> {
        let guard = self
            .management
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        self.pool.shutdown.check()?;
        Ok(guard)
    }

    pub(crate) fn running_library(&self, uid: &str) -> Result<Option<Arc<Service>>, IpcError> {
        self.desktop()?;
        self.pool.running(uid)
    }

    #[cfg(test)]
    pub(crate) fn legacy_service(&self) -> Result<Arc<Service>, IpcError> {
        let catalog = self
            .catalog
            .as_ref()
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let uid = catalog
            .guard()?
            .legacy()
            .ok_or_else(|| error(ErrorCode::NotFound))?
            .library_uid
            .clone();
        self.running_library(&uid)?
            .filter(|s| s.record.layout == crate::registry::Layout::Legacy)
            .ok_or_else(|| error(ErrorCode::NotFound))
    }

    #[cfg(test)]
    pub(crate) fn detach_library(
        &self,
        label: &str,
        expected: Option<&Context>,
        revision: u64,
        uid: &str,
    ) -> Result<(), IpcError> {
        self.detach_library_checked(label, expected, revision, uid, None)
    }

    /// 管理入口已串行化。停服期间不持有窗口锁、池锁、登记锁或数据库连接。
    pub(crate) fn detach_library_checked(
        &self,
        label: &str,
        expected: Option<&Context>,
        revision: u64,
        uid: &str,
        shared_sessions: Option<&[i64]>,
    ) -> Result<(), IpcError> {
        let window = self.desktop()?;
        let catalog = self
            .catalog
            .as_ref()
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        if window.context(label)?.as_ref() != expected {
            return Err(error(ErrorCode::Conflict));
        }
        self.pool
            .detach(catalog, revision, uid, shared_sessions, || {
                window.retire(label, uid)
            })
    }

    /// 同进程下的空窗口、已选窗口和在途准备共享同一只读关停标志。
    pub(crate) fn shutdown_signal(&self) -> Shutdown {
        self.pool.shutdown.clone()
    }

    /// 按已登记的 UID 准备，预开库不接管任何进程级设置和监听。
    pub(crate) fn open_library(&self, uid: &str) -> Result<Arc<Service>, IpcError> {
        if let Some(error) = self.window_fault.get() {
            return Err(error.clone());
        }
        let catalog = self
            .catalog
            .as_ref()
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        self.pool.open(catalog, uid)
    }

    /// 主动释放与后台空闲回收走同一条路径。
    pub(crate) fn release_idle(&self, uid: &str) -> Result<bool, IpcError> {
        self.pool.release_idle(uid)
    }

    /// 仅由宿主提供调用窗口，未选库与启动失败分别返回空状态和原错误。
    pub(crate) fn desktop(&self) -> Result<&WindowSelection, IpcError> {
        if let Some(error) = self.window_fault.get() {
            return Err(error.clone());
        }
        self.desktop.as_ref().map_err(Clone::clone)
    }

    pub(crate) fn attach_updater(&self, app: std::sync::Weak<tauri::AppHandle>) {
        self.pool.attach_updater(app);
    }

    pub(crate) fn start_for_window(&self, label: &str) {
        let Ok(desktop) = self.desktop() else { return };
        let current = desktop.context(label).and_then(|context| {
            context
                .map(|c| desktop.request(label, &c, false))
                .transpose()
        });
        match current {
            Ok(Some(request)) => request.run(|s| s.start(None)),
            Ok(None) => {}
            Err(e) => return self.set_window_fault(e),
        }
        self.pool.remote.start();
    }

    pub(crate) fn remote(&self) -> &crate::remote::Remote {
        &self.pool.remote
    }

    #[cfg(test)]
    pub(crate) fn start(&self) {
        self.start_for_window(MAIN);
    }

    pub(crate) fn shutdown(&self) {
        self.pool.shutdown();
    }
}

fn failed_services(error: IpcError) -> ServicesStatus {
    ServicesStatus {
        state: ServicesState::Failed,
        error: Some(error),
    }
}

pub(crate) struct Service {
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) record: Record,
    pub(crate) writes: WriteBarrier,
    pub(crate) remote: Arc<crate::remote::Remote>,
    pub(crate) gloss: crate::gloss::Translator,
    pub(crate) backups: crate::backup::Backups,
    pub(crate) import_session: crate::local_import::ImportSession,
    pub(crate) vocabulary: Arc<crate::online::Vocabulary>,
    pub(crate) copies: crate::index_copies::Copies,
    pub(crate) db: Arc<LibraryDb>,
    pub(crate) page_thumbs: benzi_core::thumbs::PageThumbCache,
    pub(crate) catalogs: Arc<benzi_core::pages::CatalogCache>,
    pub(crate) thumbs: Arc<ThumbsDb>,
    pub(crate) data_dir: PathBuf,
    pub(crate) events: Events,
    pub(crate) probe: Arc<dyn VolumeProbe>,
    pub(crate) roots_gate: Mutex<paths::RootsManifest>,
    pub(crate) removing_roots: Arc<Mutex<HashSet<RootId>>>,
    pub(crate) removing_editions: Mutex<HashSet<i64>>,
    pub(crate) offline_pack_change: Mutex<()>,
    log_level: Mutex<Option<settings::LogLevel>>,
    started: Instant,
    services: OnceLock<ServicesStatus>,
    monitor: OnceLock<Result<Arc<VolumeMonitor>, IpcError>>,
    scheduler: OnceLock<Result<Arc<Scheduler>, IpcError>>,
    notes: Sender<Note>,
    receiver: Mutex<Option<Receiver<Note>>>,
    watchers: Mutex<Watchers<RealWatchFactory>>,
    stopping: AtomicBool,
    process_shutdown: Shutdown,
    stopped: OnceLock<()>,
    supervisor: Mutex<Option<thread::JoinHandle<()>>>,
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
    /// 启动库和后来按需打开的库共用同一套数据库、缓存、监控初始化。
    pub(crate) fn build(
        opened: Opened,
        catalog: Arc<Catalog>,
        pool: &RuntimePool,
        started: Instant,
        report_error: &impl Fn(&str, &IpcError),
    ) -> Result<Arc<Self>, IpcError> {
        let db = Arc::new(opened.db);
        if pool.remote.initialized() && crate::remote::revoking(&catalog.data, &opened.record)? {
            crate::remote::revoke_access(&catalog.data, &opened.record, &db)?;
        }
        // 已取得目录独占锁和唯一运行对象。此时尚无调度器、自动增量或监控。
        // 扫描开始和结束分开提交，强退遗留的历史不会由下一次扫描复用。
        // 保留调度器作业，由原有恢复流程完成或重试。
        db.write(|tx| {
            tx.execute(
                "UPDATE scan_runs SET status='cancelled',finished_at=?1 WHERE status='running'",
                [now_ms()],
            )?;
            resume_index_decisions(tx)
        })
        .map_err(database)?;
        let mut manifest = paths::RootsManifest::new(opened.roots.clone());
        manifest
            .try_sync(&db, &opened.dir, catalog.probe.as_ref())
            .inspect_err(|e| report_error("同步根目录清单", e))?;
        let thumbs = ThumbsDb::open(&opened.dir)
            .map(Arc::new)
            .map_err(database)
            .inspect_err(|e| report_error("打开或迁移缩略图库", e))?;
        let log_level = db
            .read(|conn| {
                Ok(settings::log_level_configured(conn)?
                    .then(|| settings::get(conn))
                    .transpose()?
                    .map(|s| s.log_level))
            })
            .map_err(database)?;
        let events = Events::scoped(&opened.record, pool.events.clone())
            .map_err(io_error)
            .inspect_err(|e| report_error("启动事件服务", e))?;
        catalog.publish(&opened.record, &opened.roots)?;
        let (notes, receiver) = mpsc::channel();
        let service = Arc::new(Self {
            probe: catalog.probe.clone(),
            catalog,
            record: opened.record,
            writes: WriteBarrier::default(),
            remote: pool.remote.clone(),
            gloss: Default::default(),
            backups: Default::default(),
            import_session: Default::default(),
            vocabulary: pool.vocabulary.clone(),
            copies: Default::default(),
            watchers: Mutex::new(Watchers::new(RealWatchFactory {
                db: db.clone(),
                notes: notes.clone(),
            })),
            db,
            page_thumbs: Default::default(),
            catalogs: Arc::default(),
            thumbs,
            data_dir: opened.dir,
            events,
            roots_gate: Mutex::new(manifest),
            removing_roots: Arc::new(Mutex::new(HashSet::new())),
            removing_editions: Mutex::default(),
            offline_pack_change: Mutex::new(()),
            log_level: Mutex::new(log_level),
            services: OnceLock::new(),
            started,
            monitor: OnceLock::new(),
            scheduler: OnceLock::new(),
            notes,
            receiver: Mutex::new(Some(receiver)),
            stopping: AtomicBool::new(false),
            process_shutdown: pool.shutdown.clone(),
            stopped: OnceLock::new(),
            supervisor: Mutex::default(),
        });
        service
            .backups
            .failed
            .store(opened.restore_failed, Ordering::Release);
        // 首次从书架或手机搜索时也可用本地译名。缺失、损坏或路径受限均不阻断启动。
        service.register_dictionary();
        Ok(service)
    }

    pub(crate) fn services_status(&self) -> ServicesStatus {
        self.services.get().cloned().unwrap_or(ServicesStatus {
            state: ServicesState::Starting,
            error: None,
        })
    }

    /// 设置属于本库，进程仅采用已提交的主窗口所选库。预开、失败和后台保存不覆盖当前值。
    pub(crate) fn update_log_level(&self, level: settings::LogLevel) {
        let mut current = self.log_level.lock().unwrap_or_else(|e| e.into_inner());
        *current = Some(level);
        self.events.apply_log_level(*current);
    }

    pub(crate) fn activate(self: &Arc<Self>) {
        let level = self.log_level.lock().unwrap_or_else(|e| e.into_inner());
        self.events.apply_log_level(*level);
        drop(level);
    }

    /// 非启动库准备完成前不交给窗口，且不接管全局日志或跨端监听。
    pub(crate) fn start_scoped(self: &Arc<Self>) -> Result<(), IpcError> {
        let (send, recv) = mpsc::channel();
        self.start(Some(send));
        recv.recv().map_err(|_| error(ErrorCode::Internal))?
    }

    fn start(self: &Arc<Self>, ready: Option<Sender<Result<(), IpcError>>>) {
        let mut supervisor = self.supervisor.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_stopping() {
            return;
        }
        let Some(receiver) = self.receiver.lock().ok().and_then(|mut r| r.take()) else {
            return;
        };
        let service = self.clone();
        match thread::Builder::new()
            .name("benzi-supervisor".into())
            .spawn(move || service.supervise(receiver, ready))
        {
            Ok(worker) => *supervisor = Some(worker),
            Err(e) => {
                let error = with_cause(ErrorCode::Internal, &e);
                let _ = self.monitor.set(Err(error.clone()));
                let _ = self.scheduler.set(Err(error.clone()));
                self.publish_services(Err(error));
            }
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

    fn supervise(
        self: Arc<Self>,
        receiver: Receiver<Note>,
        ready: Option<Sender<Result<(), IpcError>>>,
    ) {
        let primary = ready.is_none();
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
            if self.is_stopping() {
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
            let opts = self.db.read(settings::get).map_err(database)?;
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
        if scheduler.is_ok() {
            crate::index_copies::Copies::start(&self);
        }
        drop(gate);
        let status = scheduler.map(drop);
        if primary && status.is_ok() {
            let level = self.log_level.lock().unwrap_or_else(|e| e.into_inner());
            self.events.apply_log_level(*level);
            drop(level);
        }
        self.publish_services(status.clone());
        // 空闲时只由运行对象池保留服务。睡眠中的监控线程不得长期持有自己的运行对象。
        let weak = Arc::downgrade(&self);
        drop(self);
        if let Some(ready) = ready {
            let failed = status.is_err();
            let _ = ready.send(status);
            if failed {
                return;
            }
        }
        let mut next_backup = Instant::now();
        while let Some(service) = weak.upgrade() {
            if service.is_stopping() {
                break;
            }
            if Instant::now() >= next_backup {
                if service.schedule_backup().is_err() {
                    log::warn!("检查自动备份失败");
                }
                next_backup = Instant::now() + Duration::from_secs(3600);
            }
            let deadline = service
                .watchers
                .lock()
                .ok()
                .and_then(|w| w.deadline())
                .map_or(next_backup, |d| d.min(next_backup));
            drop(service);
            let result = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
            let Some(service) = weak.upgrade() else { break };
            if service.is_stopping() {
                break;
            }
            let response = match result {
                Ok(Note::Volume(event)) => service.handle_volume(event),
                Ok(Note::Watch(batch, generation)) => {
                    service.watch_update(|w| w.batch(batch, generation, Instant::now()))
                }
                Ok(Note::Changed) => Ok(()),
                Ok(Note::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => Ok(()),
            };
            let retry = service.watch_update(|w| w.retry_due(Instant::now()));
            if let Err(e) = response.and(retry) {
                log::warn!(
                    "后台状态更新失败 code={}",
                    crate::error::core_code(e.code).as_str()
                );
            }
        }
    }

    /// 先拒绝新请求，再由 shutdown 等待各窗口写入结束。
    pub(crate) fn begin_stop(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    pub(crate) fn shutdown(&self) {
        self.begin_stop();
        self.stopped.get_or_init(|| {
            self.writes.drain();
            self.gloss.stop();
            let _ = self.notes.send(Note::Stop);
            let supervisor = self
                .supervisor
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            if let Some(worker) = supervisor {
                let _ = worker.join();
            }
            self.stop_workers();
            self.copies.shutdown();
            self.events.stop();
        });
    }

    /// 已开始关停的运行对象不能再被窗口选中。
    pub(crate) fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire) || self.process_shutdown.is_set()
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
        if !self.is_stopping() {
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
        if self.is_stopping() {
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
        if self.is_stopping() {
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
        checked_mount(mount, rel)
    }
}

/// 热库和请求级只读挂载使用同一条目录边界检查。
pub(crate) fn checked_mount(mount: PathBuf, rel: &str) -> Result<PathBuf, ErrorCode> {
    let root = benzi_platform::volume_path(&mount, rel).map_err(|_| ErrorCode::PathNotAllowed)?;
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
