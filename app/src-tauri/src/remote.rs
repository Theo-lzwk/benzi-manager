//! 桌面宿主只负责生命周期、配置和变更通知。
mod cold;
mod host;
mod permissions;
use crate::{
    error::{database, error},
    events::Event,
    registry::{self, Layout, Record},
    state::{now_ms, Service},
};
use benzi_core::{
    db::{
        repo::{jobs as repo_jobs, remote, roots, JobId, RootId, VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
    pages::{CatalogCache, EditionSource},
    thumbs::PageThumbCache,
};
use benzi_ipc::{
    self as wire, IpcError, RemoteAddressKind, RemoteBindMode, RemoteServerStatus,
    RemoteSettingsArgs, RemoteSettingsResult,
};
use benzi_server::{
    network::{self, Kind},
    Config, LibraryRefreshState, LibraryRefreshStatus, RemoteServerHandle, ServerBackend,
};
pub(crate) use host::Remote;
use rusqlite::{params, OptionalExtension};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, MutexGuard,
    },
};

struct TauriServerBackend(
    Arc<Service>,
    Arc<AtomicBool>,
    Option<std::sync::Weak<tauri::AppHandle>>,
);
impl ServerBackend for TauriServerBackend {
    fn reading_active(&self) -> bool {
        self.1.load(Ordering::Acquire) && !self.0.is_stopping()
    }

    fn reading_dictionary(&self) -> Arc<benzi_core::online::Dictionary> {
        self.0
            .vocabulary
            .attach_search(&self.0.catalog.data, &self.0.db)
    }

    fn check_update(&self) -> Option<serde_json::Value> {
        if !self.1.load(Ordering::Acquire) || self.0.is_stopping() {
            return None;
        }
        // 停服会持有 manager 锁等待请求结束，请求不能再获取该锁。
        let app = self.2.as_ref()?.upgrade()?;
        tauri::async_runtime::block_on(crate::updater::remote_check(&app, &self.0.db)).ok()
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
    fn supports_library_refresh(&self) -> bool {
        true
    }
    fn trigger_library_refresh(&self) -> Result<LibraryRefreshStatus, ErrorCode> {
        if !self.1.load(Ordering::Acquire) {
            return Err(ErrorCode::Cancelled);
        }
        let availability = collect_root_availability(&self.0)?;
        if availability.online.is_empty() {
            return Err(ErrorCode::LibraryOffline);
        }
        let online_roots = availability.online;
        let roots_offline = availability.offline;
        let active = self.1.clone();
        let removing = self.0.removing_roots.clone();
        let now = now_ms();
        let outcome = self
            .0
            .db
            .write(move |tx| {
                if !active.load(Ordering::Acquire) {
                    return Ok(Err(ErrorCode::Cancelled));
                }
                let mut job_ids = Vec::with_capacity(online_roots.len());
                let mut reused = 0usize;
                let mut any_running = false;
                for (root_id, volume_id) in online_roots {
                    if !crate::jobs::root_is_active(&removing, root_id) {
                        continue;
                    }
                    if !roots::get(tx, root_id)?.is_some_and(|r| r.enabled) {
                        continue;
                    }
                    let spec = crate::jobs::scan_job(
                        root_id,
                        volume_id,
                        wire::ScanMode::Incremental,
                        None,
                    );
                    let queued_full: Option<JobId> = tx
                        .query_row(
                            "SELECT id FROM jobs WHERE kind='scan_full' AND state='queued'
                             AND target_kind='root' AND target_id=?1 ORDER BY id LIMIT 1",
                            [root_id],
                            |row| row.get(0),
                        )
                        .optional()?;
                    let active_inc = spec
                        .dedupe_key
                        .as_deref()
                        .map(|key| repo_jobs::active_id(tx, key))
                        .transpose()?
                        .flatten();
                    let was_active = queued_full.is_some() || active_inc.is_some();
                    let job_id = repo_jobs::enqueue(tx, &spec, now)?;
                    if repo_jobs::get(tx, job_id)?
                        .is_some_and(|job| job.state == repo_jobs::JobState::Running)
                    {
                        any_running = true;
                    }
                    if was_active {
                        reused += 1;
                    }
                    job_ids.push(job_id.0);
                }
                if job_ids.is_empty() {
                    return Ok(Err(ErrorCode::LibraryOffline));
                }
                let total_jobs = job_ids.len() as u32;
                let roots_online = total_jobs;
                Ok(Ok(LibraryRefreshStatus {
                    state: if any_running {
                        LibraryRefreshState::Running
                    } else {
                        LibraryRefreshState::Queued
                    },
                    deduped: reused == job_ids.len(),
                    job_ids,
                    roots_total: roots_online.saturating_add(roots_offline),
                    roots_online,
                    roots_offline,
                    completed_jobs: 0,
                    total_jobs,
                    failed_jobs: 0,
                    added_works: None,
                }))
            })
            .map_err(|e| e.code())?;
        let status = outcome?;
        self.0.wake();
        Ok(status)
    }
    fn library_refresh_status(&self, job_ids: &[i64]) -> Result<LibraryRefreshStatus, ErrorCode> {
        if !self.1.load(Ordering::Acquire) {
            return Err(ErrorCode::Cancelled);
        }
        if job_ids.is_empty() || job_ids.len() > 64 || job_ids.iter().any(|id| *id <= 0) {
            return Err(ErrorCode::InvalidArgument);
        }
        let availability = collect_root_availability(&self.0)?;
        let roots_total = availability.total;
        let roots_offline = availability.offline;
        let roots_online = availability.online.len() as u32;
        let mut ids = job_ids.to_vec();
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(*id));
        self.0
            .db
            .read(move |conn| {
                let mut running = 0u32;
                let mut queued = 0u32;
                let mut done = 0u32;
                let mut failed = 0u32;
                let mut had_partial = false;
                let mut added_works = Some(0u64);
                for &id in &ids {
                    let Some(job) = repo_jobs::get(conn, JobId(id))? else {
                        return Err(DbError::NotFound);
                    };
                    if !matches!(
                        job.task.kind,
                        repo_jobs::JobKind::ScanIncremental | repo_jobs::JobKind::ScanFull
                    ) {
                        return Err(DbError::NotFound);
                    }
                    match job.state {
                        repo_jobs::JobState::Running => running = running.saturating_add(1),
                        repo_jobs::JobState::Queued => queued = queued.saturating_add(1),
                        repo_jobs::JobState::Done => {
                            done = done.saturating_add(1);
                            // 旧任务或已回收的扫描记录无法确定计数，不能借用同根的后续扫描。
                            let checkpoint = job.checkpoint.as_ref();
                            let scan_id = checkpoint.and_then(|c| c["scanId"].as_i64());
                            let scan_status: Option<String> = match (job.task.target, scan_id) {
                                (Some(repo_jobs::JobTarget::Root(root)), Some(scan)) => conn
                                    .query_row(
                                        "SELECT status FROM scan_runs WHERE id=?1 AND root_id=?2",
                                        params![scan, root],
                                        |row| row.get(0),
                                    )
                                    .optional()?,
                                _ => None,
                            };
                            had_partial |= scan_status.as_deref() == Some("partial");
                            added_works = added_works.and_then(|sum| {
                                if scan_status.as_deref() != Some("ok") {
                                    return None;
                                }
                                sum.checked_add(checkpoint?["addedWorks"].as_u64()?)
                            });
                        }
                        repo_jobs::JobState::Failed | repo_jobs::JobState::Cancelled => {
                            failed = failed.saturating_add(1);
                        }
                    }
                }
                let total_jobs = ids.len() as u32;
                let completed_jobs = done.saturating_add(failed);
                let state = if running > 0 {
                    LibraryRefreshState::Running
                } else if queued > 0 {
                    LibraryRefreshState::Queued
                } else if failed == total_jobs {
                    LibraryRefreshState::Failed
                } else if failed > 0 || had_partial {
                    LibraryRefreshState::PartialFailure
                } else {
                    LibraryRefreshState::Done
                };
                Ok(LibraryRefreshStatus {
                    state,
                    job_ids: ids,
                    deduped: false,
                    roots_total,
                    roots_online,
                    roots_offline,
                    completed_jobs,
                    total_jobs,
                    failed_jobs: failed,
                    added_works: added_works.filter(|_| state == LibraryRefreshState::Done),
                })
            })
            .map_err(|e| e.code())
    }
}

struct RootAvailability {
    online: Vec<(RootId, VolumeId)>,
    total: u32,
    offline: u32,
}

fn collect_root_availability(service: &Service) -> Result<RootAvailability, ErrorCode> {
    let monitor = service.monitor().map_err(|_| ErrorCode::Busy)?;
    let all_roots = service.db.read(roots::list).map_err(|e| e.code())?;
    let mut online = Vec::new();
    let mut offline = 0u32;
    for root in all_roots {
        if !root.enabled || !crate::jobs::root_is_active(&service.removing_roots, root.id) {
            continue;
        }
        let is_online = monitor
            .root_availability(root.id, root.volume_id)
            .ok()
            .is_some_and(|path| {
                crate::paths::listable(&path).is_ok()
                    && service
                        .available_mount(root.volume_id, &root.rel_path)
                        .is_ok()
            });
        if is_online {
            online.push((root.id, root.volume_id));
        } else {
            offline = offline.saturating_add(1);
        }
    }
    let total = (online.len() as u32).saturating_add(offline);
    Ok(RootAvailability {
        online,
        total,
        offline,
    })
}
#[derive(Default)]
pub(crate) struct RemoteServerManager {
    app: Option<std::sync::Weak<tauri::AppHandle>>,
    handle: Option<RemoteServerHandle>,
    active: Option<Arc<AtomicBool>>,
    last_error: Option<String>,
    closed: bool,
    ready: bool,
    pin: Option<String>,
}
impl RemoteServerManager {
    pub(crate) fn running(&self) -> bool {
        self.handle.is_some()
    }

    fn stop_handle(&mut self) {
        if let Some(flag) = self.active.take() {
            flag.store(false, Ordering::Release);
        }
        if let Some(h) = self.handle.take() {
            h.begin_shutdown();
            drop(h);
        }
    }
    fn launch(&mut self, host: &host::Host, cfg: Config) {
        self.last_error = None;
        if self.closed || !self.ready || !cfg.enabled || host.stopping() {
            return;
        }
        let flag = Arc::new(AtomicBool::new(true));
        match RemoteServerHandle::start_host(cfg, host.listener(flag.clone(), self.app.clone())) {
            Ok(h) if host.stopping() => {
                flag.store(false, Ordering::Release);
                drop(h);
            }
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
            running: self.running(),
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
pub(crate) const REVOKING: &str = "revoking-remote.json";

/// 仅原共享库存在旧授权。确认前无写入；落盘后即使异常退出也不得重新启用旧会话。
#[derive(serde::Serialize, serde::Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Revocation {
    library_uid: String,
    data_generation: u64,
}

impl From<&Record> for Revocation {
    fn from(record: &Record) -> Self {
        Self {
            library_uid: record.library_uid.clone(),
            data_generation: record.data_generation,
        }
    }
}

pub(crate) fn revoking(data: &Path, record: &Record) -> Result<bool, IpcError> {
    if record.layout != Layout::Legacy {
        return Ok(false);
    }
    match registry::load::<Revocation>(&data.join(REVOKING))? {
        None => Ok(false),
        Some(saved) if saved == Revocation::from(record) => Ok(true),
        Some(_) => Err(registry::recovery("待撤销共享的资料库身份或数据代次不符")),
    }
}

pub(crate) fn begin_revocation(data: &Path, record: &Record) -> Result<(), IpcError> {
    if record.layout == Layout::Legacy && !revoking(data, record)? {
        registry::write(&data.join(REVOKING), &Revocation::from(record))?;
    }
    Ok(())
}

/// 停服后登录事务也会检查 closing，撤销在同一写队列中排在已受理的登录之后。
/// 只清登录材料和开关，保留端口、展示名等配置。异常时保留标记供重启续做。
pub(crate) fn revoke_access(data: &Path, record: &Record, db: &LibraryDb) -> Result<(), IpcError> {
    let pending = revoking(data, record)?;
    if record.layout == Layout::Legacy && !pending {
        return Err(error(ErrorCode::Conflict));
    }
    db.write_checkpointed(|tx| {
        remote::revoke(tx, None)?;
        tx.execute(
            "DELETE FROM settings WHERE key IN ('remote.enabled','remote.guest_enabled',
            'remote.password_hash','remote.pin_protected','remote.guest_password_hash','remote.guest_pin_protected')",
            [],
        )?;
        Ok(())
    })
    .map_err(database)?;
    if pending {
        // 检查点已完整回填，再核实标记未被替换，才结束重启续做。
        if !revoking(data, record)? {
            return Err(error(ErrorCode::Conflict));
        }
        std::fs::remove_file(data.join(REVOKING)).map_err(crate::error::io)?;
    }
    Ok(())
}

impl Service {
    fn check_remote(&self) -> Result<(), IpcError> {
        if self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        self.catalog.guard()?.running(&self.record)?;
        self.remote.host()?;
        Ok(())
    }

    pub(crate) fn remote_pin_reveal(
        &self,
        args: wire::RemotePinRevealArgs,
    ) -> Result<wire::RemotePinResult, IpcError> {
        self.check_remote()?;
        let cfg = self.remote.gate()?.config().map_err(database)?;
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
        self.check_remote()?;
        let manager = self
            .remote
            .manager
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        if manager.closed || self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        Ok(manager)
    }
    pub(crate) fn remote_status(&self) -> Result<RemoteServerStatus, IpcError> {
        let manager = self.manager()?;
        let cfg = self.remote.gate()?.config().map_err(database)?;
        manager.status(self, cfg)
    }
    pub(crate) fn remote_settings_set(
        self: &Arc<Self>,
        a: RemoteSettingsArgs,
    ) -> Result<RemoteSettingsResult, IpcError> {
        let mut m = self.manager()?;
        if m.closed {
            return Err(error(ErrorCode::Internal));
        }
        let old = self.remote.gate()?.config().map_err(database)?;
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
        let old = self.remote.gate()?.config().map_err(database)?;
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
        if m.closed || self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        m.stop_handle();
        let host = self.remote.host()?;
        let saved = self
            .remote
            .gate()?
            .save_config(cfg.clone(), now_ms(), revoke);
        if let Err(e) = saved {
            m.launch(host, old);
            return Err(database(e));
        }
        if changed {
            m.pin = None;
        }
        if generated_pin.is_some() {
            m.pin = generated_pin;
        }
        m.launch(host, cfg.clone());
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
        self.check_remote()?;
        let now = now_ms();
        Ok(self
            .remote
            .gate()?
            .list(now)
            .map_err(database)?
            .into_iter()
            .map(|entry| entry.session)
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
        self.check_remote()?;
        let guard = self.remote.gate()?;
        let count = guard
            .list(now_ms())
            .map_err(database)?
            .iter()
            .filter(|s| a.session_id.is_none_or(|id| id == s.session.id))
            .count();
        guard.revoke(a.session_id).map_err(database)?;
        Ok(count as u32)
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

#[cfg(test)]
#[path = "remote_refresh_tests.rs"]
mod refresh_tests;
