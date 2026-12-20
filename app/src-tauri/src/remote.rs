//! 桌面宿主只负责生命周期、配置和变更通知。
use crate::{
    error::{database, error},
    events::Event,
    state::{now_ms, Service},
};
use benzi_core::{
    db::{
        repo::{remote, VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    pages::{CatalogCache, EditionSource},
    thumbs::PageThumbCache,
};
use benzi_ipc::{
    self as wire, IpcError, RemoteAddressKind, RemoteBindMode, RemoteServerStatus,
    RemoteSettingsArgs, RemoteSettingsResult,
};
use benzi_server::{
    network::{self, Kind},
    Config, RemoteServerHandle, ServerBackend,
};
use std::{
    path::PathBuf,
    sync::{Arc, MutexGuard},
};

struct TauriServerBackend(Arc<Service>);
impl ServerBackend for TauriServerBackend {
    fn db(&self) -> Arc<LibraryDb> {
        self.0.db.clone()
    }
    fn thumbs(&self) -> Arc<ThumbsDb> {
        self.0.thumbs.clone()
    }
    fn catalogs(&self) -> Arc<CatalogCache> {
        self.0.catalogs.clone()
    }
    fn page_thumbs(&self) -> &PageThumbCache {
        &self.0.page_thumbs
    }
    fn volume_mount(&self, id: VolumeId) -> Option<PathBuf> {
        self.0.monitor().ok()?.mount(id)
    }
    fn root_mount(&self, s: &EditionSource) -> Result<PathBuf, ErrorCode> {
        self.0.root_mount(s)
    }
    fn notify_work_updated(&self, id: WorkId) {
        self.0.events.updated(wire::WorkId(id.0))
    }
    fn notify_favorites_changed(&self) {
        self.0.events.send(Event::Favorites)
    }
}
#[derive(Default)]
pub(crate) struct RemoteServerManager {
    handle: Option<RemoteServerHandle>,
    last_error: Option<String>,
    closed: bool,
    ready: bool,
    pin: Option<String>,
}
impl RemoteServerManager {
    fn launch(&mut self, service: &Arc<Service>, cfg: Config) {
        self.last_error = None;
        if self.closed || !self.ready || !cfg.enabled {
            return;
        }
        match RemoteServerHandle::start(cfg, Arc::new(TauriServerBackend(service.clone()))) {
            Ok(h) => self.handle = Some(h),
            Err(e) => self.last_error = Some(e.to_string()),
        }
    }
    fn status(&self, service: &Service, cfg: Config) -> Result<RemoteServerStatus, IpcError> {
        let addresses = network::addresses(&cfg)
            .into_iter()
            .map(|a| {
                let (kind, label) = match a.kind {
                    Kind::Lan => (RemoteAddressKind::Lan, "局域网"),
                    Kind::Tailscale => (RemoteAddressKind::Tailscale, "Tailscale"),
                    Kind::External => (RemoteAddressKind::External, "外部地址"),
                    Kind::Loopback => (RemoteAddressKind::Loopback, "仅本机"),
                    Kind::Other => (RemoteAddressKind::Other, "其他网络"),
                };
                wire::RemoteAddressCandidate {
                    kind,
                    label: label.into(),
                    url: a.url,
                    recommended: a.recommended,
                }
            })
            .collect();
        Ok(RemoteServerStatus {
            running: self.handle.is_some(),
            enabled: cfg.enabled,
            bind_mode: if cfg.bind_mode == "lan" {
                RemoteBindMode::Lan
            } else {
                RemoteBindMode::Loopback
            },
            port: cfg.port,
            external_url: cfg.external_url,
            trust_proxy: cfg.trust_proxy,
            server_name: cfg.server_name,
            has_password: cfg.password_hash.is_some(),
            active_sessions: service.remote_sessions_list()?.len() as u32,
            addresses,
            last_error: self.last_error.clone(),
        })
    }
}
fn invalid() -> IpcError {
    error(ErrorCode::InvalidArgument)
}
fn password(cfg: &mut Config, new: Option<&str>) -> Result<Option<String>, IpcError> {
    let pin = if cfg.enabled && cfg.password_hash.is_none() && new.is_none() {
        Some(benzi_server::generate_pin().map_err(|_| error(ErrorCode::Internal))?)
    } else {
        None
    };
    if let Some(p) = new.or(pin.as_deref()) {
        cfg.password_hash = Some(benzi_server::hash_password(p).map_err(|_| invalid())?)
    }
    Ok(pin)
}
impl Service {
    fn manager(&self) -> Result<MutexGuard<'_, RemoteServerManager>, IpcError> {
        self.remote.lock().map_err(|_| error(ErrorCode::Internal))
    }
    pub(crate) fn start_remote(self: &Arc<Self>) {
        if let Ok(mut m) = self.manager() {
            if m.closed {
                return;
            }
            m.ready = true;
            let Ok(mut cfg) = self.db.read(remote::get) else {
                m.last_error = Some("无法读取跨端设置".into());
                return;
            };
            if cfg.enabled && cfg.password_hash.is_none() {
                let Ok(pin) = password(&mut cfg, None) else {
                    return;
                };
                let saved = cfg.clone();
                if self
                    .db
                    .write(move |tx| remote::set(tx, saved, now_ms()))
                    .is_err()
                {
                    return;
                }
                m.pin = pin;
            }
            m.launch(self, cfg)
        }
    }
    pub(crate) fn stop_remote(&self) {
        if let Ok(mut m) = self.manager() {
            m.closed = true;
            m.handle.take();
        }
    }
    pub(crate) fn remote_status(&self) -> Result<RemoteServerStatus, IpcError> {
        self.manager()?
            .status(self, self.db.read(remote::get).map_err(database)?)
    }
    pub(crate) fn remote_settings_set(
        self: &Arc<Self>,
        a: RemoteSettingsArgs,
    ) -> Result<RemoteSettingsResult, IpcError> {
        let mut m = self.manager()?;
        if m.closed {
            return Err(error(ErrorCode::Internal));
        }
        let old = self.db.read(remote::get).map_err(database)?;
        let mut cfg = Config {
            enabled: a.enabled,
            bind_mode: match a.bind_mode {
                RemoteBindMode::Lan => "lan",
                RemoteBindMode::Loopback => "loopback",
            }
            .into(),
            port: a.port,
            external_url: a.external_url,
            trust_proxy: a.trust_proxy,
            server_name: a.server_name,
            password_hash: old.password_hash.clone(),
        };
        cfg.normalize().map_err(database)?;
        let generated_pin = password(&mut cfg, a.new_password.as_deref())?;
        let revoke = a.new_password.is_some() && a.revoke_sessions_on_password_change;
        self.save_remote(
            &mut m,
            old,
            cfg,
            generated_pin,
            revoke,
            a.new_password.is_some(),
        )
    }

    pub(crate) fn remote_pin_regenerate(
        self: &Arc<Self>,
        args: wire::RemotePinRegenerateArgs,
    ) -> Result<RemoteSettingsResult, IpcError> {
        let mut m = self.manager()?;
        if m.closed {
            return Err(error(ErrorCode::Internal));
        }
        let old = self.db.read(remote::get).map_err(database)?;
        let mut cfg = old.clone();
        let pin = benzi_server::generate_pin().map_err(|_| error(ErrorCode::Internal))?;
        password(&mut cfg, Some(&pin))?;
        self.save_remote(&mut m, old, cfg, Some(pin), args.revoke_sessions, true)
    }

    fn save_remote(
        self: &Arc<Self>,
        m: &mut RemoteServerManager,
        old: Config,
        cfg: Config,
        generated_pin: Option<String>,
        revoke: bool,
        changed: bool,
    ) -> Result<RemoteSettingsResult, IpcError> {
        // 先等旧口令请求结束，再原子写入新口令和注销会话。
        m.handle.take();
        let saved = cfg.clone();
        if let Err(e) = self.db.write(move |tx| {
            remote::set(tx, saved, now_ms())?;
            if revoke {
                remote::revoke(tx, None)?;
            }
            Ok(())
        }) {
            m.launch(self, old);
            return Err(database(e));
        }
        if changed {
            m.pin = None;
        }
        if generated_pin.is_some() {
            m.pin = generated_pin;
        }
        m.launch(self, cfg.clone());
        Ok(RemoteSettingsResult {
            status: m.status(self, cfg)?,
            generated_pin: m.pin.take(),
        })
    }
    pub(crate) fn remote_pairing_create(
        &self,
        args: wire::RemotePairingArgs,
    ) -> Result<wire::RemotePairingDto, IpcError> {
        let m = self.manager()?;
        let pair = m
            .handle
            .as_ref()
            .ok_or_else(invalid)?
            .pairing(&args.base_url, args.force_refresh.unwrap_or_default())
            .map_err(|_| invalid())?;
        Ok(wire::RemotePairingDto {
            pair_url: pair.url,
            expires_at: pair.expires_at,
            ttl_secs: 300,
            qr: wire::QrMatrixDto {
                size: pair.qr.size,
                modules: pair.qr.modules,
            },
        })
    }
    pub(crate) fn remote_sessions_list(&self) -> Result<Vec<wire::RemoteSessionDto>, IpcError> {
        Ok(self
            .db
            .read(|c| remote::list(c, now_ms()))
            .map_err(database)?
            .into_iter()
            .map(|s| wire::RemoteSessionDto {
                id: s.id,
                device_name: s.device_name,
                user_agent: s.user_agent,
                created_at: s.created_at,
                last_seen_at: s.last_seen_at,
                expires_at: s.expires_at,
            })
            .collect())
    }
    pub(crate) fn remote_sessions_revoke(
        &self,
        a: wire::RemoteRevokeArgs,
    ) -> Result<u32, IpcError> {
        self.db
            .write(move |tx| remote::revoke(tx, a.session_id))
            .map_err(database)
    }
}
#[test]
fn remote_pin_only_once() {
    let mut cfg = Config::default();
    assert!(password(&mut cfg, None).unwrap().is_none());
    cfg.enabled = true;
    let pin = password(&mut cfg, None).unwrap().unwrap();
    assert_eq!(pin.len(), 6);
    assert!(pin.bytes().all(|c| c.is_ascii_digit()));
    assert!(cfg
        .password_hash
        .as_ref()
        .unwrap()
        .starts_with("pbkdf2$sha256$100000$"));
    assert!(password(&mut cfg, None).unwrap().is_none());
    assert!(password(&mut cfg, Some("      ")).is_err());
}
