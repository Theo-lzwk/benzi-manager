//! 独立跨端服务。同步宿主可直接托管后台运行时。
#![forbid(unsafe_code)]
mod assets;
mod auth;
mod backend;
mod dto;
mod image_cache;
pub mod network;
mod routes;
#[cfg(test)]
mod tests;
pub use auth::{generate_pin, hash_password, verify as verify_password};
pub use backend::{
    LibraryRefreshState, LibraryRefreshStatus, LibrarySummary, ServerBackend, ServerHost,
};
pub use benzi_core::db::repo::remote::Config;
use benzi_core::db::repo::{remote, settings};
use std::{
    net::{SocketAddr, TcpListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{oneshot, Semaphore};

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("跨端设置无效")]
    Invalid,
    #[error("跨端服务无法启动")]
    Internal,
    #[error("无法监听端口，请检查端口占用或系统权限")]
    Io(#[from] std::io::Error),
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
type App = Arc<Shared>;
enum Source {
    Single(Arc<dyn ServerBackend>),
    Hosted(
        Arc<dyn ServerHost>,
        Arc<benzi_core::remote_access::RemoteAccess>,
    ),
}
/// 业务层只收到本次请求已核准的实例，不允许自行重新选库。
struct Business<'a> {
    shared: &'a App,
    backend: Arc<dyn ServerBackend>,
    cache_scope: String,
    version_required: bool,
}
struct Shared {
    closing: AtomicBool,
    cfg: Config,
    source: Source,
    uuid: String,
    pair: Mutex<Option<network::PendingPair>>,
    limits: Mutex<auth::Limits>,
    images: Mutex<image_cache::Cache>,
    slots: Arc<Semaphore>,
    logins: Arc<Semaphore>,
    dist: Option<std::path::PathBuf>,
}
impl Shared {
    #[cfg(test)]
    fn new(cfg: Config, backend: Arc<dyn ServerBackend>) -> Result<App, ServerError> {
        Self::from_source(cfg, Source::Single(backend))
    }
    fn from_source(cfg: Config, source: Source) -> Result<App, ServerError> {
        let uuid = match &source {
            Source::Hosted(_, access) => access
                .gate()
                .and_then(|g| g.server_id())
                .map_err(|_| ServerError::Internal)?,
            Source::Single(backend) => {
                backend
                    .db()
                    .read(settings::get_meta)
                    .map_err(|_| ServerError::Internal)?
                    .db_uuid
            }
        };
        Ok(Arc::new(Self {
            closing: AtomicBool::new(false),
            cfg,
            source,
            uuid,
            pair: Mutex::default(),
            limits: Mutex::default(),
            images: Mutex::default(),
            slots: Arc::new(Semaphore::new(4)),
            logins: Arc::new(Semaphore::new(2)),
            dist: std::env::var_os("BENZI_MOBILE_DIST_DIR").map(Into::into),
        }))
    }
    fn capabilities(&self) -> Vec<&'static str> {
        let mut caps = vec!["comic", "integerRatings", "tagRemoval"];
        let refresh = match &self.source {
            Source::Single(backend) => backend.supports_library_refresh(),
            Source::Hosted(host, _) => {
                caps.push("multiLibrary");
                if host.supports_reading_tags() {
                    caps.push("readingTags");
                }
                host.supports_library_refresh()
            }
        };
        if refresh {
            caps.push("libraryRefresh");
        }
        caps
    }
}
pub struct RemoteServerHandle {
    state: App,
    addr: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl RemoteServerHandle {
    /// 在独立线程中启动已启用且有密码的配置。端口零仅供临时监听。
    pub fn start(cfg: Config, backend: Arc<dyn ServerBackend>) -> Result<Self, ServerError> {
        Self::listen(cfg, Source::Single(backend))
    }
    /// 启动绑定全局权限库的监听。调用方此时不得持有权限锁。
    pub fn start_host(cfg: Config, host: Arc<dyn ServerHost>) -> Result<Self, ServerError> {
        let access = host.access();
        Self::listen(cfg, Source::Hosted(host, access))
    }
    fn listen(mut cfg: Config, source: Source) -> Result<Self, ServerError> {
        if !cfg.enabled || cfg.password_hash.is_none() {
            return Err(ServerError::Invalid);
        }
        let port = cfg.port;
        if port == 0 {
            cfg.port = 18420
        }
        cfg.normalize().map_err(|_| ServerError::Invalid)?;
        let listener = TcpListener::bind((
            if cfg.bind_mode == "lan" {
                "0.0.0.0"
            } else {
                "127.0.0.1"
            },
            port,
        ))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        cfg.port = addr.port();
        let state = Shared::from_source(cfg, source)?;
        let app = routes::router(state.clone());
        let (stop, rx) = oneshot::channel();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let listener = {
            let _guard = runtime.enter();
            tokio::net::TcpListener::from_std(listener)?
        };
        let thread = std::thread::Builder::new()
            .name("remote".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let (drain, signal) = oneshot::channel();
                    let service = app.into_make_service_with_connect_info::<SocketAddr>();
                    let server = axum::serve(listener, service).with_graceful_shutdown(async {
                        let _ = signal.await;
                    });
                    let mut task = tokio::spawn(async move { server.await });
                    tokio::select! {
                        _ = rx => {
                            let _ = drain.send(());
                            let _ = tokio::time::timeout(Duration::from_secs(3),task).await;
                        },
                        _ = &mut task => {}
                    }
                });
                runtime.shutdown_timeout(Duration::from_secs(2));
            })?;
        Ok(Self {
            state,
            addr,
            stop: Some(stop),
            thread: Some(thread),
        })
    }
    /// 真实监听地址。
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }
    /// 复用有效配对码或强制刷新。
    pub fn pairing(
        &self,
        base: &str,
        force_refresh: bool,
    ) -> Result<network::Pairing, ServerError> {
        self.pairing_for(base, force_refresh, false)
    }
    /// 为指定角色生成一次性配对码。
    pub fn pairing_for(
        &self,
        base: &str,
        force_refresh: bool,
        reader: bool,
    ) -> Result<network::Pairing, ServerError> {
        network::create(&self.state, base, force_refresh, reader)
    }
    /// 标记本次监听停止接入，允许宿主在权限锁内调用。
    pub fn begin_shutdown(&self) {
        self.state.closing.store(true, Ordering::Release);
    }
    /// 停止接入并等待在途请求，调用方应先释放权限锁。
    pub fn shutdown(&mut self) {
        if self.stop.is_none() {
            return;
        }
        self.begin_shutdown();
        if let Source::Hosted(_, access) = &self.state.source {
            // 等待已进入临界区的工作线程，排队的请求在锁内检查 closing。
            drop(access.gate());
        }
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Drop for RemoteServerHandle {
    fn drop(&mut self) {
        self.shutdown()
    }
}
