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
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, MutexGuard,
    },
};

struct TauriServerBackend(Arc<Service>, Arc<AtomicBool>, Option<tauri::AppHandle>);
impl ServerBackend for TauriServerBackend {
    fn check_update(&self) -> Option<serde_json::Value> {
        if !self.1.load(Ordering::Acquire) {
            return None;
        }
        // 停服会持有 manager 锁等待请求结束，请求不能再获取该锁。
        let app = self.2.as_ref()?;
        tauri::async_runtime::block_on(crate::updater::remote_check(app)).ok()
    }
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
    fn trash_works(&self, work_ids: &[WorkId]) -> Result<(usize, usize), ErrorCode> {
        let mut trashed = 0;
        let mut failed = 0;
        for work in work_ids {
            if !self.1.load(Ordering::Acquire) {
                return Err(ErrorCode::Cancelled);
            }
            let ids = self.0.db.read(|c| {
                let mut stmt =
                    c.prepare("SELECT id FROM editions WHERE work_id=? AND status='ok'")?;
                let ids = stmt
                    .query_map([work], |r| r.get::<_, i64>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(ids)
            });
            let Ok(ids) = ids else {
                failed += 1;
                continue;
            };
            if ids.is_empty() {
                failed += 1
            }
            for id in ids {
                if !self.1.load(Ordering::Acquire) {
                    return Err(ErrorCode::Cancelled);
                }
                if self
                    .0
                    .edition_trash_for(
                        wire::EditionArgs {
                            edition_id: wire::EditionId(id),
                        },
                        Some(*work),
                    )
                    .is_ok()
                {
                    trashed += 1
                } else {
                    failed += 1
                }
            }
        }
        Ok((trashed, failed))
    }
    fn notify_work_updated(&self, id: WorkId) {
        self.0.events.updated(wire::WorkId(id.0))
    }
    fn notify_suggestions_changed(&self) {
        self.0.events.suggestions_changed(&self.0.db)
    }
    fn notify_favorites_changed(&self) {
        self.0.events.send(Event::Favorites)
    }
}
#[derive(Default)]
pub(crate) struct RemoteServerManager {
    app: Option<tauri::AppHandle>,
    handle: Option<RemoteServerHandle>,
    active: Option<Arc<AtomicBool>>,
    last_error: Option<String>,
    closed: bool,
    ready: bool,
    pin: Option<String>,
}
impl RemoteServerManager {
    fn stop_handle(&mut self) {
        if let Some(flag) = self.active.take() {
            flag.store(false, Ordering::Release);
        }
        self.handle.take();
    }
    fn launch(&mut self, service: &Arc<Service>, cfg: Config) {
        self.last_error = None;
        if self.closed || !self.ready || !cfg.enabled {
            return;
        }
        let flag = Arc::new(AtomicBool::new(true));
        match RemoteServerHandle::start(
            cfg,
            Arc::new(TauriServerBackend(
                service.clone(),
                flag.clone(),
                self.app.clone(),
            )),
        ) {
            Ok(h) => {
                self.active = Some(flag);
                self.handle = Some(h);
            }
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
            guest_enabled: Some(cfg.guest_enabled),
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
        set_password(cfg, p, false)?;
    }
    Ok(pin)
}
fn set_password(cfg: &mut Config, p: &str, reader: bool) -> Result<(), IpcError> {
    let other = if reader {
        &cfg.password_hash
    } else {
        &cfg.guest_password_hash
    };
    if other
        .as_deref()
        .is_some_and(|hash| benzi_server::verify_password(hash, p))
    {
        return Err(IpcError::new(
            wire::ErrorCode::InvalidArgument,
            "访客密码不能与管理员密码相同",
        ));
    }
    let hash = Some(benzi_server::hash_password(p).map_err(|_| invalid())?);
    // 用户配置文件未加载时 DPAPI 可能不可用。仍保存慢哈希，清除旧密文，绝不回退到明文。
    let protected = benzi_platform::protect_secret(p).ok();
    if reader {
        cfg.guest_password_hash = hash;
        cfg.guest_pin_protected = protected
    } else {
        cfg.password_hash = hash;
        cfg.pin_protected = protected
    }
    Ok(())
}
impl Service {
    pub(crate) fn remote_pin_reveal(
        &self,
        args: wire::RemotePinRevealArgs,
    ) -> Result<wire::RemotePinResult, IpcError> {
        let cfg = self.db.read(remote::get).map_err(database)?;
        let blob = match args.role {
            wire::RemoteRole::Admin => cfg.pin_protected,
            wire::RemoteRole::Reader if cfg.guest_enabled => cfg.guest_pin_protected,
            _ => return Err(invalid()),
        };
        Ok(wire::RemotePinResult {
            pin: blob
                .as_deref()
                .and_then(|s| benzi_platform::unprotect_secret(s).ok().flatten()),
        })
    }
    fn manager(&self) -> Result<MutexGuard<'_, RemoteServerManager>, IpcError> {
        self.remote.lock().map_err(|_| error(ErrorCode::Internal))
    }
    pub(crate) fn attach_updater(&self, app: tauri::AppHandle) {
        if let Ok(mut m) = self.manager() {
            m.app = Some(app);
        }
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
            m.app = None;
            m.stop_handle();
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
            guest_enabled: a.guest_enabled.unwrap_or(old.guest_enabled),
            ..old.clone()
        };
        cfg.normalize().map_err(database)?;
        let generated_pin = password(&mut cfg, a.new_password.as_deref())?;
        if let Some(p) = a.guest_password.as_deref() {
            if !cfg.guest_enabled {
                return Err(invalid());
            }
            set_password(&mut cfg, p, true)?;
        } else if cfg.guest_enabled && cfg.guest_password_hash.is_none() {
            let guest = benzi_server::generate_pin().map_err(|_| error(ErrorCode::Internal))?;
            set_password(&mut cfg, &guest, true)?;
        }
        let revoke = (a.new_password.is_some() || a.guest_password.is_some())
            && a.revoke_sessions_on_password_change;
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
        let reader = args.role == Some(wire::RemoteRole::Reader);
        if reader && !cfg.guest_enabled {
            return Err(invalid());
        }
        set_password(&mut cfg, &pin, reader)?;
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
        // 先发取消信号并等旧口令请求结束，再原子写入新口令和注销会话。
        m.stop_handle();
        let saved = cfg.clone();
        if let Err(e) = self.db.write(move |tx| {
            if !saved.guest_enabled {
                tx.execute("DELETE FROM remote_sessions WHERE role='reader'", [])?;
            }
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
            .pairing_for(
                &args.base_url,
                args.force_refresh.unwrap_or_default(),
                args.role == Some(wire::RemoteRole::Reader),
            )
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
        let now = now_ms();
        Ok(self
            .db
            .read(move |c| remote::list(c, now))
            .map_err(database)?
            .into_iter()
            .map(|s| wire::RemoteSessionDto {
                id: s.id,
                role: if s.role == "reader" {
                    wire::RemoteRole::Reader
                } else {
                    wire::RemoteRole::Admin
                },
                online: remote::is_online(s.last_seen_at, now),
                permanent: remote::is_permanent(s.expires_at),
                device_id: s.device_id,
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
