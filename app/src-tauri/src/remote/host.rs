//! 宿主是监听和认证的唯一所有者。锁序为管理/监听 → 授权 → 登记 → 池占位。
//! HTTP 不取监听锁，开库和等待关停均不持池锁，等待监听退出不持授权锁。
use super::*;
use crate::{
    libraries::{Opened, RuntimePool},
    registry::Catalog,
};
use benzi_core::remote_access::{AccessGuard, RemoteAccess};
use benzi_server::{LibrarySummary, ServerHost};
use std::sync::{Mutex, OnceLock, Weak};

type Result<T> = std::result::Result<T, IpcError>;

#[derive(Default)]
pub(crate) struct Remote {
    pub(crate) manager: Mutex<RemoteServerManager>,
    host: OnceLock<Host>,
}

#[derive(Clone)]
pub(super) struct Host {
    pool: Weak<RuntimePool>,
    catalog: Weak<Catalog>,
    access: Arc<RemoteAccess>,
}

struct Listener {
    host: Host,
    active: Arc<AtomicBool>,
    app: Option<std::sync::Weak<tauri::AppHandle>>,
}

impl Host {
    fn target(
        &self,
        uid: &str,
        generation: u64,
    ) -> Option<(Arc<RuntimePool>, Arc<Catalog>, Record)> {
        let pool = self.pool.upgrade()?;
        pool.shutdown.check().ok()?;
        let catalog = self.catalog.upgrade()?;
        let record = catalog.guard().ok()?.find(uid)?.clone();
        if record.data_generation != generation
            || revoking(&catalog.data, &record).ok()?
            || crate::partition::status(&catalog.data)
                .ok()?
                .is_some_and(|s| s.phase == "pending")
        {
            return None;
        }
        Some((pool, catalog, record))
    }

    pub(super) fn listener(
        &self,
        active: Arc<AtomicBool>,
        app: Option<std::sync::Weak<tauri::AppHandle>>,
    ) -> Arc<dyn ServerHost> {
        Arc::new(Listener {
            host: self.clone(),
            active,
            app,
        })
    }

    pub(super) fn stopping(&self) -> bool {
        self.pool.upgrade().is_none_or(|p| p.shutdown.is_set())
    }
}

impl ServerHost for Listener {
    fn supports_reading_tags(&self) -> bool {
        true
    }

    fn access(&self) -> Arc<RemoteAccess> {
        self.host.access.clone()
    }

    fn summary(&self, uid: &str, generation: u64) -> Option<LibrarySummary> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let (pool, catalog, record) = self.host.target(uid, generation)?;
        let appearance = record.appearance();
        let count = |db: &rusqlite::Connection| {
            db.query_row("SELECT count(*) FROM works", [], |row| row.get::<_, u64>(0))
        };
        let works = match pool.running(uid) {
            Ok(Some(s)) if record.same_binding(&s.record) => s.db.read(|c| Ok(count(c)?)).ok(),
            Ok(None) => catalog
                .inspect_closed(&record, |c, _| count(c).map_err(|e| database(e.into())))
                .ok(),
            _ => None,
        };
        Some(LibrarySummary {
            name: appearance.display_name,
            icon: appearance.icon,
            work_count: works.unwrap_or_default(),
            unavailable: works.is_none(),
        })
    }

    fn resolve(
        &self,
        uid: &str,
        generation: u64,
        read_only: bool,
    ) -> Option<Arc<dyn ServerBackend>> {
        if !self.active.load(Ordering::Acquire) {
            return None;
        }
        let (pool, catalog, record) = self.host.target(uid, generation)?;
        let service = if read_only {
            match pool.read_target(&catalog, uid).ok()? {
                crate::libraries::ReadTarget::Open(service) => service,
                crate::libraries::ReadTarget::Cold(lease) => {
                    if !lease.record.same_binding(&record) {
                        return None;
                    }
                    return cold::Reader::open(
                        lease,
                        &pool.vocabulary,
                        self.active.clone(),
                        self.app.clone(),
                    )
                    .ok();
                }
            }
        } else {
            pool.open(&catalog, uid).ok()?
        };
        if !service.record.same_binding(&record) || !self.active.load(Ordering::Acquire) {
            return None;
        }
        Some(Arc::new(TauriServerBackend(
            service,
            self.active.clone(),
            self.app.clone(),
        )))
    }
}

fn open_access(catalog: &Catalog, opened: Option<&Opened>) -> Result<RemoteAccess> {
    let data = &catalog.data;
    let index = catalog.guard()?.clone();
    let legacy = index.legacy();
    let pending = legacy
        .map(|r| revoking(data, r))
        .transpose()?
        .unwrap_or_default();
    let access = if let Some(instance) = &index.remote_instance {
        let existing = RemoteAccess::open_existing(data).map_err(database)?;
        if existing.gate().map_err(database)?.instance() != instance {
            return Err(error(ErrorCode::Conflict));
        }
        existing
    } else {
        // 旧库必须是登记中的原始代次。恢复包和撤权中的旧库均不得用于首次接管。
        let source = legacy.filter(|r| {
            !pending && r.data_generation == 1 && r.directory(data).is_ok_and(|d| d == *data)
        });
        let access = if let Some(record) = source {
            record.check_pending(data)?;
            let migrate = |db: &LibraryDb| {
                RemoteAccess::open(
                    data,
                    Some((db, &record.library_uid, record.data_generation)),
                    now_ms(),
                )
                .map_err(database)
            };
            if let Some(current) = opened.filter(|o| record.same_binding(&o.record)) {
                migrate(&current.db)?
            } else {
                let (record, roots) = catalog.reserve(&record.library_uid)?;
                let result =
                    Opened::registered(catalog, &record, &roots).and_then(|o| migrate(&o.db));
                catalog.released(&record);
                result?
            }
        } else {
            RemoteAccess::open(data, None, now_ms()).map_err(database)?
        };
        let instance = access.gate().map_err(database)?.instance().to_owned();
        let mut guard = catalog.guard()?;
        let mut next = guard.clone();
        next.remote_instance = Some(instance);
        next.save(data)?;
        *guard = next;
        access
    };
    // 恢复和代次发布只在进程启动进行。开放监听前永久删除失配的授权，防止以后回滚重现。
    {
        let guard = access.gate().map_err(database)?;
        let mut grants = guard.defaults().map_err(database)?;
        for entry in guard.list(now_ms()).map_err(database)? {
            grants.extend(entry.grants);
        }
        let mut stale = std::collections::HashSet::new();
        for grant in grants {
            if !index
                .find(&grant.library_uid)
                .is_some_and(|r| r.data_generation == grant.data_generation)
            {
                stale.insert(grant.library_uid);
            }
        }
        if let Some(r) = legacy.filter(|_| pending) {
            stale.insert(r.library_uid.clone());
        }
        for uid in stale {
            guard.remove_library(&uid).map_err(database)?;
        }
    }
    Ok(access)
}

impl Remote {
    pub(crate) fn initialize(
        &self,
        pool: &Arc<RuntimePool>,
        catalog: &Arc<Catalog>,
        opened: Option<&Opened>,
        report: &impl Fn(&str, &IpcError),
    ) {
        match open_access(catalog, opened) {
            Ok(access) => {
                let _ = self.host.set(Host {
                    pool: Arc::downgrade(pool),
                    catalog: Arc::downgrade(catalog),
                    access: Arc::new(access),
                });
            }
            Err(e) => report("跨端授权不可用，已停用共享", &e),
        }
    }

    pub(super) fn host(&self) -> Result<&Host> {
        self.host
            .get()
            .ok_or_else(|| error(ErrorCode::Internal).with_detail("跨端授权记录不可用，已停用共享"))
    }

    pub(crate) fn gate(&self) -> Result<AccessGuard<'_>> {
        self.host()?.access.gate().map_err(database)
    }

    pub(crate) fn with_barrier<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let _guard = self
            .host
            .get()
            .map(|h| h.access.gate())
            .transpose()
            .map_err(database)?;
        f()
    }

    pub(crate) fn shared_sessions(access: &AccessGuard<'_>, r: &Record) -> Result<Vec<i64>> {
        let mut ids: Vec<_> = access
            .list(now_ms())
            .map_err(database)?
            .into_iter()
            .filter(|s| {
                s.grants.iter().any(|g| {
                    g.library_uid == r.library_uid && g.data_generation == r.data_generation
                })
            })
            .map(|s| s.session.id)
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    // 授权库不可用时，不得先消耗旧的撤权意图。下次可验证后续做。
    pub(crate) fn initialized(&self) -> bool {
        self.host.get().is_some()
    }

    pub(crate) fn attach_updater(&self, app: std::sync::Weak<tauri::AppHandle>) {
        if let Ok(mut m) = self.manager.lock() {
            m.app = Some(app);
        }
    }

    pub(crate) fn start(&self) {
        let (Ok(mut m), Ok(host)) = (self.manager.lock(), self.host()) else {
            return;
        };
        if m.closed || m.ready || host.stopping() {
            return;
        }
        m.ready = true;
        match self.gate().and_then(|g| g.config().map_err(database)) {
            Ok(cfg) => m.launch(host, cfg),
            Err(_) => m.last_error = Some("无法读取跨端设置".into()),
        }
    }

    pub(crate) fn stop(&self) {
        let mut m = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        m.closed = true;
        m.app = None;
        m.pin = None;
        m.stop_handle();
    }

    pub(super) fn can_grant(&self, uid: &str) -> Result<bool> {
        Ok(self
            .host()?
            .pool
            .upgrade()
            .is_some_and(|p| p.can_grant(uid)))
    }
}

#[cfg(test)]
impl Remote {
    pub(crate) fn test_listener(&self) -> Arc<dyn ServerHost> {
        self.host()
            .unwrap()
            .listener(Arc::new(AtomicBool::new(true)), None)
    }
}
