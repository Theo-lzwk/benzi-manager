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
pub use backend::{LibraryRefreshState, LibraryRefreshStatus, ServerBackend};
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
struct Shared {
    closing: AtomicBool,
    cfg: Config,
    backend: Arc<dyn ServerBackend>,
    uuid: String,
    pair: Mutex<Option<network::PendingPair>>,
    limits: Mutex<auth::Limits>,
    images: Mutex<image_cache::Cache>,
    slots: Arc<Semaphore>,
    logins: Arc<Semaphore>,
    dist: Option<std::path::PathBuf>,
}
impl Shared {
    fn new(cfg: Config, backend: Arc<dyn ServerBackend>) -> Result<App, ServerError> {
        let uuid = backend
            .db()
            .read(settings::get_meta)
            .map_err(|_| ServerError::Internal)?
            .db_uuid;
        Ok(Arc::new(Self {
            closing: AtomicBool::new(false),
            cfg,
            backend,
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
        if self.backend.supports_library_refresh() {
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
    pub fn start(mut cfg: Config, backend: Arc<dyn ServerBackend>) -> Result<Self, ServerError> {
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
        let state = Shared::new(cfg, backend)?;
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
    /// 停止接入并等待在途请求。
    pub fn shutdown(&mut self) {
        self.state.closing.store(true, Ordering::Release);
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
