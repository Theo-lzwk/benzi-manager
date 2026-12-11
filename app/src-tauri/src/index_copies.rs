use crate::state::{now_ms, Service};
use benzi_core::{
    db::repo::{roots, settings, RootId},
    error::{DbError, ErrorCode},
    index_copy,
};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};

enum Note {
    Settings,
    Exit(mpsc::Sender<()>, Instant),
}

#[derive(Default)]
pub(crate) struct Copies {
    notes: OnceLock<mpsc::Sender<Note>>,
    deadline: OnceLock<Instant>,
    // 和设置提交互斥，让关闭操作返回时已没有写盘者。
    pub(crate) publishing: Mutex<()>,
}
impl Copies {
    pub(crate) fn start(service: &Arc<Service>) {
        let (tx, rx) = mpsc::channel();
        if service.copies.notes.set(tx).is_err() {
            return;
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
            let enabled =
                s.db.read(settings::get)
                    .map(|opts| opts.library_index_copy)
                    .unwrap_or_else(|e| {
                        log::warn!("读取索引副本设置失败 code={}", e.code().as_str());
                        false
                    });
            if enabled {
                let cutoff = if deadline.is_some() {
                    i64::MAX
                } else {
                    now_ms() - 30_000
                };
                match s
                    .db
                    .write(move |tx| index_copy::tracking::take_due(tx, cutoff))
                {
                    Ok(ids) => {
                        for id in ids {
                            if deadline.is_some_and(|end| Instant::now() >= end)
                                || s.copies.expired()
                            {
                                break;
                            }
                            if let Err(code) = s.save_copy(id) {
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

    pub(crate) fn changed(&self) {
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

impl Service {
    pub(crate) fn copy_root(&self, id: RootId) -> Result<PathBuf, ErrorCode> {
        let root = self
            .db
            .read(|c| roots::get(c, id)?.ok_or(DbError::NotFound))
            .map_err(|e| e.code())?;
        let mount = self.available_mount(root.volume_id, &root.rel_path)?;
        benzi_platform::volume_path(&mount, &root.rel_path).map_err(|_| ErrorCode::PathNotAllowed)
    }
    fn save_copy(&self, id: RootId) -> Result<(), ErrorCode> {
        let path = self.copy_root(id)?;
        let _gate = self
            .copies
            .publishing
            .lock()
            .map_err(|_| ErrorCode::Internal)?;
        index_copy::save_guarded(&self.db, id, &path, || !self.copies.expired())
            .map_err(|e| e.code())
    }
}
