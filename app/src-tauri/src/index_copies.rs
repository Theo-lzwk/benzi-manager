use crate::state::{now_ms, Service};
use benzi_core::{
    db::repo::{roots, settings, RootId},
    error::{DbError, ErrorCode},
    index_copy,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock, RwLock, RwLockReadGuard, TryLockError,
    },
    thread,
    time::{Duration, Instant},
};

const DEBOUNCE_MS: i64 = 30_000;
/// 共享冲突（别的程序正占用副本文件）时，过这么久再试。
const BUSY_RETRY_MS: i64 = 5 * 60_000;

enum Note {
    Settings,
    Exit(mpsc::Sender<()>, Instant),
}

#[derive(Default)]
pub(crate) struct Copies {
    notes: OnceLock<mpsc::Sender<Note>>,
    deadline: OnceLock<Instant>,
    enabled: AtomicBool,
    ownership: Mutex<()>,
    publish_gate: RwLock<()>,
    #[cfg(test)]
    pub(crate) publish_hook: OnceLock<Box<dyn Fn(bool) + Send + Sync>>,
}
impl Copies {
    pub(crate) fn start(service: &Arc<Service>) {
        let (tx, rx) = mpsc::channel();
        if service.copies.notes.set(tx).is_err() {
            return;
        }
        match service.db.read(settings::get) {
            Ok(opts) => service
                .copies
                .enabled
                .store(opts.library_index_copy, Ordering::Release),
            Err(e) => log::warn!("读取索引副本设置失败 code={}", e.code().as_str()),
        }
        let service = Arc::downgrade(service);
        if let Err(e) = thread::Builder::new()
            .name("benzi-index-copies".into())
            .spawn(move || Self::run(service, rx))
        {
            log::warn!("启动索引副本线程失败 kind={:?}", e.kind());
        }
    }

    fn run(service: std::sync::Weak<Service>, rx: mpsc::Receiver<Note>) {
        let mut note = None;
        loop {
            let Some(s) = service.upgrade() else { return };
            let deadline = match &note {
                Some(Note::Exit(_, deadline)) => Some(*deadline),
                _ => None,
            };
            let enabled = s.copies.enabled.load(Ordering::Acquire);
            if enabled {
                let flush = deadline.is_some();
                match s
                    .db
                    .write(move |tx| index_copy::tracking::due_roots(tx, cutoff(flush)))
                {
                    Ok(ids) => {
                        for id in ids {
                            if deadline.is_some_and(|end| Instant::now() >= end)
                                || s.copies.expired()
                            {
                                break;
                            }
                            if let Err(code) = s.save_copy(id, flush) {
                                log::warn!("写索引副本失败 root={} code={}", id.0, code.as_str());
                            }
                        }
                    }
                    Err(e) => log::warn!("领取索引副本失败 code={}", e.code().as_str()),
                }
            }
            if let Some(Note::Exit(done, _)) = note {
                let _ = done.send(());
                return;
            }
            drop(s);
            note = if enabled {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(note) => Some(note),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                }
            } else {
                match rx.recv() {
                    Ok(note) => Some(note),
                    Err(_) => return,
                }
            };
        }
    }

    fn expired(&self) -> bool {
        self.deadline
            .get()
            .is_some_and(|end| Instant::now() >= *end)
    }

    fn enter_publish(&self) -> Option<RwLockReadGuard<'_, ()>> {
        #[cfg(test)]
        if let Some(hook) = self.publish_hook.get() {
            hook(false);
        }
        let gate = self.publish_gate.read().unwrap_or_else(|e| e.into_inner());
        if !self.enabled.load(Ordering::Acquire) || self.expired() {
            return None;
        }
        #[cfg(test)]
        if let Some(hook) = self.publish_hook.get() {
            hook(true);
        }
        // 已通过第一次检查后也可能被挂起至退出超时。此时只能清理临时文件。
        (!self.expired()).then_some(gate)
    }

    pub(crate) fn set_enabled(&self, enabled: bool) {
        {
            let _gate = self.publish_gate.write().unwrap_or_else(|e| e.into_inner());
            self.enabled.store(enabled, Ordering::Release);
        }
        if let Some(tx) = self.notes.get() {
            let _ = tx.send(Note::Settings);
        }
    }
    pub(crate) fn shutdown(&self) {
        let Some(tx) = self.notes.get() else { return };
        let (done, ack) = mpsc::channel();
        let limit = Duration::from_secs(3);
        let deadline = Instant::now() + limit;
        let _ = self.deadline.set(deadline);
        if tx.send(Note::Exit(done, deadline)).is_ok() && ack.recv_timeout(limit).is_err() {
            log::warn!("退出时索引副本写入超时");
        }
    }
}

fn cutoff(flush: bool) -> i64 {
    if flush {
        i64::MAX
    } else {
        now_ms() - DEBOUNCE_MS
    }
}

impl Service {
    /// 移除等待已经开始的副本发布。停服先排空写请求，再限时刷盘，若在这里无限
    /// 等待，阻塞的副本会让停服永远无法进入限时刷盘。当前还未标记移除，可直接取消。
    pub(crate) fn wait_for_copy(&self, deadline: Instant) -> Result<MutexGuard<'_, ()>, ErrorCode> {
        loop {
            match self.copies.ownership.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(_)) => return Err(ErrorCode::Internal),
                Err(TryLockError::WouldBlock) => {}
            }
            if self.is_stopping() {
                return Err(ErrorCode::Cancelled);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(ErrorCode::Busy);
            }
            thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    pub(crate) fn copy_root(&self, id: RootId) -> Result<PathBuf, ErrorCode> {
        let root = self
            .db
            .read(|c| roots::get(c, id)?.ok_or(DbError::NotFound))
            .map_err(|e| e.code())?;
        let mount = self.available_mount(root.volume_id, &root.rel_path)?;
        benzi_platform::volume_path(&mount, &root.rel_path).map_err(|_| ErrorCode::PathNotAllowed)
    }
    fn save_copy(&self, id: RootId, flush: bool) -> Result<(), ErrorCode> {
        // 先固定本库归属，再取本库清单和登记锁。长时间压缩与落盘只持有副本锁，
        // remove_root 必须等文件发布或临时文件清理完毕才能把目录交给别的库。
        let _ownership = self
            .copies
            .ownership
            .lock()
            .map_err(|_| ErrorCode::Internal)?;
        let gate = self.roots_gate.lock().map_err(|_| ErrorCode::Internal)?;
        if self.copies.expired() || (!flush && self.is_stopping()) {
            return Ok(());
        }
        let path = self.copy_root(id);
        if let Ok(path) = &path {
            self.catalog
                .guard()
                .and_then(|registry| registry.verify_copy_root(&self.record, path, flush))
                .map_err(|e| crate::error::core_code(e.code))?;
        }
        let claimed = self
            .db
            .write(move |tx| index_copy::tracking::claim_due(tx, id, cutoff(flush)))
            .map_err(|e| e.code())?;
        drop(gate);
        if claimed {
            let result =
                index_copy::save_guarded(&self.db, id, &path?, || self.copies.enter_publish());
            if let Err(error) = result {
                if matches!(&error, DbError::Io(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof))
                {
                    self.db
                        .write(move |tx| index_copy::protect(tx, id))
                        .map_err(|e| e.code())?;
                }
                if sharing_violation(&error) {
                    // 暂时性的占用：放回标记，过一段时间再试，不等下一次变化。
                    let changed = now_ms() + BUSY_RETRY_MS - DEBOUNCE_MS;
                    if let Err(e) = self
                        .db
                        .write(move |tx| index_copy::tracking::requeue(tx, id, changed))
                    {
                        log::warn!("放回索引副本标记失败 code={}", e.code().as_str());
                    }
                }
                return Err(error.code());
            }
        }
        Ok(())
    }
}

/// Windows 的共享冲突和锁冲突（32、33）是暂时的，其他错误按原规则等下一次变化。
fn sharing_violation(error: &DbError) -> bool {
    matches!(error, DbError::Io(e) if matches!(e.raw_os_error(), Some(32 | 33)))
}

#[cfg(test)]
mod busy_tests {
    use super::*;

    #[test]
    fn only_sharing_and_lock_violations_are_retried() {
        for (code, retry) in [(32, true), (33, true), (5, false), (112, false)] {
            let error = DbError::Io(std::io::Error::from_raw_os_error(code));
            assert_eq!(sharing_violation(&error), retry, "os={code}");
        }
        assert!(!sharing_violation(&DbError::NotFound));
    }
}
