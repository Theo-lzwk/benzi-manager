//! 同一进程、同一 UID 最多一套运行对象。池锁只用于交接所有权，不在锁内开库、
//! 访问登记、等待工作线程或销毁对象。未登记在池中的 UID 才能重新走只读预检。
use super::{verify_binding, Opened, Result};
use crate::{
    error::{database, error, io},
    events::Router,
    logging,
    online::Vocabulary,
    registry::{Catalog, Record},
    state::Service,
};
use benzi_core::{
    db::{LibraryDb, ThumbsDb},
    error::ErrorCode,
};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};

enum Slot {
    Preparing,
    Open(Arc<Service>),
    Stopping,
    // 正在落盘撤权标记，仍可能恢复为 Open。
    Detaching,
    Draining(Closing),
}

#[derive(Default)]
struct Slots {
    by_uid: HashMap<String, Slot>,
}

/// 处于准备中的服务还不在 Open 槽内，空窗口也不持有服务。两者都要立即看见进程关停。
#[derive(Clone, Default)]
pub(crate) struct Shutdown(Arc<AtomicBool>);

impl Shutdown {
    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_set() {
            Err(error(ErrorCode::Cancelled))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
pub(crate) struct RuntimePool {
    slots: Mutex<Slots>,
    pub(crate) shutdown: Shutdown,
    pub(crate) events: Arc<Router>,
    pub(crate) vocabulary: Arc<Vocabulary>,
    pub(crate) remote: Arc<crate::remote::Remote>,
    changed: Condvar,
    reaper: OnceLock<mpsc::Sender<()>>,
    stopped: OnceLock<()>,
}

/// 冷读只使用已有文件。整个请求持有同一占位，写侧必须等待最后的只读连接关闭。
pub(crate) struct ReadReservation {
    pool: Arc<RuntimePool>,
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) record: Record,
    pub(crate) roots: Vec<crate::paths::RegisteredRoot>,
}

impl ReadReservation {
    pub(crate) fn check(&self) -> Result<()> {
        self.pool.shutdown.check()?;
        let index = self.catalog.guard()?;
        index.check_reserved(&self.record, &self.roots)
    }
}

impl Drop for ReadReservation {
    fn drop(&mut self) {
        self.catalog.released(&self.record);
        self.pool.finish_stop(&self.record.library_uid, None);
    }
}

pub(crate) enum ReadTarget {
    Open(Arc<Service>),
    Cold(Arc<ReadReservation>),
}

impl RuntimePool {
    fn lock(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 进程启动已经完成旧库登记和恢复。保留原对象，禁止第二次初始化。
    pub(crate) fn insert_initial(&self, service: Arc<Service>) {
        self.lock()
            .by_uid
            .insert(service.record.library_uid.clone(), Slot::Open(service));
    }

    pub(crate) fn attach_updater(&self, app: std::sync::Weak<tauri::AppHandle>) {
        self.remote.attach_updater(app);
    }

    /// 读取列表时借用已核验对象。过渡中的库不能伪装成未打开并再次打开 SQLite。
    pub(crate) fn running(&self, uid: &str) -> Result<Option<Arc<Service>>> {
        let mut slots = self.lock();
        loop {
            self.shutdown.check()?;
            match slots.by_uid.get(uid) {
                Some(Slot::Open(service)) => {
                    let service = service.clone();
                    drop(slots);
                    return checked(service).map(Some);
                }
                Some(Slot::Draining(_)) => {
                    self.finish_draining(uid, slots)?;
                    slots = self.lock();
                }
                None => return Ok(None),
                _ => return Err(error(ErrorCode::Busy)),
            }
        }
    }

    /// 返回 None 的调用者持有 Preparing 占位，必须在所有退出路径上交还。
    fn claim(&self, uid: &str) -> Result<Option<Arc<Service>>> {
        let mut slots = self.lock();
        loop {
            self.shutdown.check()?;
            match slots.by_uid.get(uid) {
                Some(Slot::Open(service)) => {
                    let service = service.clone();
                    drop(slots);
                    return checked(service).map(Some);
                }
                Some(Slot::Preparing) => {
                    slots = self.changed.wait(slots).unwrap_or_else(|e| e.into_inner());
                }
                Some(Slot::Stopping | Slot::Detaching) => return Err(error(ErrorCode::Busy)),
                Some(Slot::Draining(_)) => {
                    self.finish_draining(uid, slots)?;
                    slots = self.lock();
                }
                None => {
                    slots.by_uid.insert(uid.to_owned(), Slot::Preparing);
                    break;
                }
            }
        }
        Ok(None)
    }

    pub(crate) fn read_target(
        self: &Arc<Self>,
        catalog: &Arc<Catalog>,
        uid: &str,
    ) -> Result<ReadTarget> {
        if let Some(s) = self.claim(uid)? {
            return Ok(ReadTarget::Open(s));
        }
        let (record, roots) = catalog
            .reserve(uid)
            .inspect_err(|_| self.finish_stop(uid, None))?;
        let lease = Arc::new(ReadReservation {
            pool: self.clone(),
            catalog: catalog.clone(),
            record,
            roots,
        });
        self.shutdown.check()?;
        Ok(ReadTarget::Cold(lease))
    }

    /// 同库并发准备只给一个调用者创建权。其它调用者在锁外等待，失败可重试。
    pub(crate) fn open(
        self: &Arc<Self>,
        catalog: &Arc<Catalog>,
        uid: &str,
    ) -> Result<Arc<Service>> {
        if let Some(service) = self.claim(uid)? {
            return Ok(service);
        }
        let mut draining = None;
        let opened = self.start_reaper().and_then(|()| {
            let started = Instant::now();
            let (record, roots) = catalog.reserve(uid)?;
            let result = self
                .shutdown
                .check()
                .and_then(|_| Opened::registered(catalog, &record, &roots))
                .and_then(|opened| {
                    self.shutdown.check()?;
                    Service::build(
                        opened,
                        catalog.clone(),
                        self,
                        started,
                        &logging::startup_error,
                    )
                });
            let service = result.inspect_err(|_| catalog.released(&record))?;

            if let Err(e) = service
                .start_scoped()
                .and_then(|()| checked(service.clone()))
            {
                if self.shutdown.is_set() {
                    // 转交给进程关停统一处理；不能在已受理写入结束前先撤掉根快照。
                    return Ok(service);
                }
                let _ = catalog.stopping(&record);
                draining = Closing::stop(service);
                return Err(e);
            }
            Ok(service)
        });
        let mut slots = self.lock();
        match &opened {
            Ok(service) => {
                slots
                    .by_uid
                    .insert(uid.to_owned(), Slot::Open(service.clone()));
            }
            Err(_) => {
                if let Some(closing) = draining {
                    slots.by_uid.insert(uid.to_owned(), Slot::Draining(closing));
                } else {
                    slots.by_uid.remove(uid);
                }
            }
        }
        drop(slots);
        self.changed.notify_all();
        self.shutdown.check()?;
        opened
    }

    // 首次按需打开时才启动。没有额外库的旧版进程不需要周期扫描和额外线程。
    fn start_reaper(self: &Arc<Self>) -> Result<()> {
        if self.reaper.get().is_some() {
            return Ok(());
        }
        let (stop, wake) = mpsc::channel();
        let pool = Arc::downgrade(self);
        thread::Builder::new()
            .name("benzi-idle".into())
            .spawn(move || {
                while wake.recv_timeout(Duration::from_secs(30))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    let Some(pool) = pool.upgrade() else { break };
                    let ids = pool.lock().by_uid.keys().cloned().collect::<Vec<_>>();
                    for uid in ids {
                        if let Err(e) = pool.release_idle(&uid) {
                            log::warn!(
                                "回收资料库失败 code={}",
                                crate::error::core_code(e.code).as_str()
                            );
                        }
                    }
                }
            })
            .map_err(io)?;
        // 两个不同 UID 同时首次打开时，未获选线程的发送端直接释放。
        let _ = self.reaper.set(stop);
        Ok(())
    }

    /// 仅有初始库时没有后台回收线程。列表、预览及重新打开都可接手已停服的旧连接。
    /// 持锁领取刚才看到的占位，锁外析构，不会把并发新开的服务当成回收对象。
    fn finish_draining(&self, uid: &str, mut slots: MutexGuard<'_, Slots>) -> Result<()> {
        let Some(slot @ Slot::Draining(_)) = slots.by_uid.get_mut(uid) else {
            return Err(error(ErrorCode::Busy));
        };
        let candidate = std::mem::replace(slot, Slot::Stopping);
        drop(slots);
        if self.release_candidate(uid, candidate)? {
            Ok(())
        } else {
            Err(error(ErrorCode::Busy))
        }
    }

    /// 只有池还持有对象且没有待执行或正在执行的后台任务才回收。显式写请求、
    /// 活跃读、窗口、已准备选择及旧远端都持有强引用，不依赖某一个窗口的计数。
    pub(crate) fn release_idle(&self, uid: &str) -> Result<bool> {
        let candidate = {
            let mut slots = self.lock();
            if self.shutdown.is_set() {
                return Ok(false);
            }
            let Some(slot) = slots.by_uid.get_mut(uid) else {
                return Ok(false);
            };
            match slot {
                Slot::Open(service) if Arc::strong_count(service) == 1 => {}
                Slot::Draining(_) => {}
                _ => return Ok(false),
            }
            std::mem::replace(slot, Slot::Stopping)
        };
        self.release_candidate(uid, candidate)
    }

    fn release_candidate(&self, uid: &str, candidate: Slot) -> Result<bool> {
        let (next, result) = match candidate {
            Slot::Open(service) => match begin_idle_stop(&service) {
                Ok(true) => (Closing::stop(service).map(Slot::Draining), Ok(())),
                result => (Some(Slot::Open(service)), result.map(drop)),
            },
            Slot::Draining(closing) => (closing.finish().map(Slot::Draining), Ok(())),
            slot => (Some(slot), Err(error(ErrorCode::Internal))),
        };
        let released = next.is_none();
        self.finish_stop(uid, next);
        result.map(|()| released)
    }

    /// 显式解除与空闲回收不同，先封住该 UID，再等已受理的操作和数据库线程真正结束。
    pub(crate) fn detach(
        &self,
        catalog: &Catalog,
        revision: u64,
        uid: &str,
        shared_sessions: Option<&[i64]>,
        retire: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let service = self.running(uid)?;
        {
            // 先等真实 HTTP 工作线程交还授权锁。仅在封库与撤权期间持有，不能跨窗口写屏障。
            let access = self.remote.gate()?;
            let guard = catalog.guard()?;
            guard.require_revision(revision)?;
            if let Some(selected) = guard.selected()? {
                selected.check_pending(&catalog.data)?;
            }
            let record = guard.find(uid).ok_or_else(|| error(ErrorCode::NotFound))?;
            record.check_pending(&catalog.data)?;
            if let Some(expected) = shared_sessions {
                if expected != crate::remote::Remote::shared_sessions(&access, record)? {
                    return Err(error(ErrorCode::Conflict));
                }
            }
            let mut slots = self.lock();
            self.shutdown.check()?;
            match (slots.by_uid.get(uid), &service) {
                (Some(Slot::Open(live)), Some(s))
                    if Arc::ptr_eq(live, s) && record.same_binding(&s.record) => {}
                (None, None) => {}
                _ => return Err(error(ErrorCode::Busy)),
            }
            let slot = service.as_ref().map_or(Slot::Stopping, |_| Slot::Detaching);
            slots.by_uid.insert(uid.to_owned(), slot);
            drop(slots);
            if let Err(e) = access
                .remove_library(uid)
                .map_err(database)
                .and_then(|()| crate::remote::begin_revocation(&catalog.data, record))
            {
                self.finish_stop(uid, service.map(Slot::Open));
                return Err(e);
            }
            if let Some(service) = &service {
                service.begin_stop();
            }
        }
        let retired = retire();
        let mut draining = None;
        let revoke = if let Some(service) = service {
            service.shutdown();
            let result = crate::remote::revoke_access(&catalog.data, &service.record, &service.db);
            let _ = catalog.stopping(&service.record);
            draining = Closing::stop(service);
            // 卷监控异步交回句柄。超时则保留占位，由后续释放操作接手。
            let until = Instant::now() + Duration::from_secs(2);
            while draining.is_some() && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
                draining = draining.and_then(Closing::finish);
            }
            result
        } else {
            // 未打开的原库仍可能保存会话。只打开经过核验的数据库，不启动任务和监听。
            catalog.reserve(uid).and_then(|(record, roots)| {
                let result = Opened::registered(catalog, &record, &roots).and_then(|opened| {
                    crate::remote::revoke_access(&catalog.data, &record, &opened.db)
                });
                catalog.released(&record);
                result
            })
        };
        let result = retired.and(revoke).and_then(|()| {
            if draining.is_some() {
                return Err(error(ErrorCode::Busy));
            }
            self.shutdown.check()?;
            catalog.detach(revision, uid, true)
        });
        self.finish_stop(uid, draining.map(Slot::Draining));
        result.map_err(|mut e| {
            e.message = format!(
                "已停用目标资料库，解除登记未完成（{}）。请重新加载资料库列表，稍后重试",
                e.message
            );
            e
        })
    }

    pub(crate) fn can_grant(&self, uid: &str) -> bool {
        !self.shutdown.is_set()
            && !matches!(
                self.lock().by_uid.get(uid),
                Some(Slot::Stopping | Slot::Detaching | Slot::Draining(_))
            )
    }

    fn finish_stop(&self, uid: &str, next: Option<Slot>) {
        let mut slots = self.lock();
        if let Some(slot) = next {
            slots.by_uid.insert(uid.to_owned(), slot);
        } else {
            slots.by_uid.remove(uid);
        }
        drop(slots);
        self.changed.notify_all();
    }

    /// 所有库先停收新请求。等待并发准备和回收交还对象，再在锁外逐库停服。
    pub(crate) fn shutdown(&self) {
        self.stopped.get_or_init(|| {
            let slots = self.lock();
            self.shutdown.0.store(true, Ordering::Release);
            self.changed.notify_all();
            drop(slots);
            self.remote.stop();
            let mut slots = self.lock();
            while slots
                .by_uid
                .values()
                .any(|slot| matches!(slot, Slot::Preparing | Slot::Stopping | Slot::Detaching))
            {
                slots = self.changed.wait(slots).unwrap_or_else(|e| e.into_inner());
            }
            let all = std::mem::take(&mut slots.by_uid);
            drop(slots);
            self.events.close();

            if let Some(reaper) = self.reaper.get() {
                let _ = reaper.send(());
            }
            // 已受理的 B 库写入仍可能需要 A 的根快照。全库写入均结束后才撤下快照。
            for slot in all.values() {
                if let Slot::Open(service) = slot {
                    service.writes.drain();
                }
            }
            for slot in all.into_values() {
                if let Slot::Open(service) = slot {
                    let _ = service.catalog.stopping(&service.record);
                    service.shutdown();
                }
            }
        });
    }
}

#[cfg(test)]
impl RuntimePool {
    /// 固定解除已占位、标记尚未落盘的时点，随后沿标记失败路径归还原服务。
    pub(crate) fn check_shutdown_during_failed_detach(&self, uid: &str) {
        let service = self.running(uid).unwrap().unwrap();
        assert!(service.remote.manager.lock().unwrap().running());
        let previous = self.lock().by_uid.insert(uid.into(), Slot::Detaching);
        thread::scope(|scope| {
            let stopping = scope.spawn(|| self.shutdown());
            let until = Instant::now() + Duration::from_secs(8);
            while service.remote.manager.lock().unwrap().running() && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
            }
            let closed_first =
                !service.remote.manager.lock().unwrap().running() && !stopping.is_finished();
            self.finish_stop(uid, previous);
            stopping.join().unwrap();
            assert!(closed_first, "撤权占位归还前应已停止原共享");
        });
    }
}

fn checked(service: Arc<Service>) -> Result<Arc<Service>> {
    let catalog = &service.catalog;
    catalog.guard()?.running(&service.record)?;
    if service.is_stopping() || service.record.directory(&catalog.data)? != service.data_dir {
        return Err(error(ErrorCode::Conflict));
    }
    service
        .db
        .read(|c| Ok(verify_binding(c, &service.record)))
        .map_err(database)??;
    Ok(service)
}

fn begin_idle_stop(service: &Arc<Service>) -> Result<bool> {
    // 与目录监控的入队互斥。领取中的任务也会持有服务，已入队的离线任务仍须保留。
    let _gate = service
        .roots_gate
        .lock()
        .map_err(|_| error(ErrorCode::Internal))?;
    let active = service
        .db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE state IN ('queued','running'))",
                [],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .map_err(database)?;
    if active || Arc::strong_count(service) != 1 {
        return Ok(false);
    }
    service.catalog.stopping(&service.record)?;
    service.begin_stop();
    Ok(true)
}

// 调度器关闭有超时，卷监控异步退出。持有最后的数据库句柄，确保写线程和 WAL
// 真正关闭后才准许释放登记、重新开库。超时时继续留在池内，绝不视为空库。
struct Closing {
    catalog: Arc<Catalog>,
    record: Record,
    db: Option<Arc<LibraryDb>>,
    thumbs: Option<Arc<ThumbsDb>>,
}

impl Closing {
    fn stop(service: Arc<Service>) -> Option<Self> {
        service.shutdown();
        let closing = Self {
            catalog: service.catalog.clone(),
            record: service.record.clone(),
            db: Some(service.db.clone()),
            thumbs: Some(service.thumbs.clone()),
        };
        drop(service);
        closing.finish()
    }

    fn finish(mut self) -> Option<Self> {
        self.db = self.db.take().and_then(|db| Arc::try_unwrap(db).err());
        self.thumbs = self.thumbs.take().and_then(|db| Arc::try_unwrap(db).err());
        if self.db.is_some() || self.thumbs.is_some() {
            return Some(self);
        }
        self.catalog.released(&self.record);
        None
    }
}
