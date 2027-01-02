//! 本地元数据只使用磁盘上的词表。不给前端源路径、原文或可供联网的引用。

use crate::{error::error, state::Service};
use benzi_core::{
    error::{DbError, ErrorCode as CoreCode},
    local_import as import,
};
use benzi_ipc::*;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Mutex, MutexGuard, TryLockError,
};

struct Cached {
    handle: String,
    token: String,
    snapshot: import::Snapshot,
}

// 核心凭据只描述内容。同一范围两次检查即使内容不变，也不能接受上一轮的操作。
fn issue_handle(sample: &mut LocalImportSample) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let handle = format!("{}:{}", NEXT.fetch_add(1, Ordering::Relaxed), sample.token);
    std::mem::replace(&mut sample.token, handle)
}

#[derive(Default)]
struct Progress {
    active: Option<LocalImportCancelCheck>,
    checked: i64,
    total: i64,
}

#[derive(Default)]
pub(crate) struct ImportSession {
    snapshot: Mutex<Option<Cached>>,
    progress: Mutex<Progress>,
    cancelled: AtomicBool,
}

impl ImportSession {
    // 同一服务仅允许一项检查、重算或提交。进度和取消走独立短锁。
    fn acquire(&self) -> Result<MutexGuard<'_, Option<Cached>>, IpcError> {
        self.snapshot.try_lock().map_err(|reason| match reason {
            TryLockError::WouldBlock => error(CoreCode::Busy),
            TryLockError::Poisoned(_) => error(CoreCode::Internal),
        })
    }

    fn progress(&self) -> Result<MutexGuard<'_, Progress>, IpcError> {
        self.progress.lock().map_err(|_| error(CoreCode::Internal))
    }

    fn report(&self, checked: i64, total: i64) {
        if let Ok(mut progress) = self.progress() {
            progress.checked = checked;
            progress.total = total;
        }
    }

    fn check(
        &self,
        active: LocalImportCancelCheck,
        run: impl FnOnce() -> Result<(LocalImportDiscovery, import::Snapshot), IpcError>,
    ) -> Result<LocalImportDiscovery, IpcError> {
        let mut cache = self.acquire()?;
        *cache = None;
        self.cancelled.store(false, Ordering::Relaxed);
        *self.progress()? = Progress {
            active: Some(active),
            ..Progress::default()
        };
        let result = run();
        // 和取消使用同一把短锁结束本轮，无论出错还是取消都不留旧快照。
        self.progress()?.active = None;
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(error(CoreCode::Cancelled));
        }
        let (mut result, snapshot) = result?;
        let token = issue_handle(&mut result.sample);
        *cache = Some(Cached {
            handle: result.sample.token.clone(),
            token,
            snapshot,
        });
        Ok(result)
    }

    fn cancel(&self, request: LocalImportCancelCheck) -> Result<(), IpcError> {
        let progress = self.progress()?;
        if !progress.active.as_ref().is_some_and(|active| {
            request.library_uid == active.library_uid && request.check_id == active.check_id
        }) {
            return Err(error(CoreCode::Conflict));
        }
        self.cancelled.store(true, Ordering::Relaxed);
        Ok(())
    }
}

// 规则、统计与批次在核心和 IPC 采用相同的 serde 契约。
pub(crate) fn convert<T: serde::de::DeserializeOwned>(
    value: impl serde::Serialize,
) -> Result<T, IpcError> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .map_err(|_| error(CoreCode::Internal))
}

fn failure(cause: DbError) -> IpcError {
    error(cause.code())
}

impl Service {
    pub(crate) fn local_import_status(&self) -> Result<LocalImportStatus, IpcError> {
        convert(import::status(&self.db).map_err(failure)?)
    }

    pub(crate) fn local_import_save(
        &self,
        args: LocalImportSettings,
    ) -> Result<LocalImportStatus, IpcError> {
        let saved = import::save_confirmed(
            &self.db,
            &args.library_uid,
            args.enabled,
            args.on_scan,
            convert(args.rules)?,
            args.confirm_auto,
            Some(import::Confirmation {
                revision: args.revision,
                cancel_batch_ids: args.cancel_batch_ids.unwrap_or_default(),
            }),
        )
        .map_err(failure)?;
        self.wake();
        self.events.suggestions_changed(&self.db);
        convert(saved)
    }

    pub(crate) fn local_import_preview(
        &self,
        args: LocalImportScope,
    ) -> Result<LocalImportSample, IpcError> {
        let _guard = self.import_session.acquire()?;
        let (dict, _) = self.local_dictionary()?;
        let sample = import::preview(
            &self.db,
            &args.library_uid,
            args.root_id.map(|root| root.0),
            &dict,
        )
        .map_err(failure)?;
        self.sample_dto(sample)
    }

    fn work_dtos(
        &self,
        works: Vec<benzi_core::local_metadata::Preview>,
    ) -> Result<Vec<LocalImportWork>, IpcError> {
        self.db
            .read(|conn| {
                let mut title = conn.prepare("SELECT title FROM works WHERE id = ?1")?;
                works
                    .into_iter()
                    .map(|work| {
                        Ok(LocalImportWork {
                            work_id: WorkId(work.work_id),
                            title: title.query_row([work.work_id], |row| row.get(0))?,
                            editions: work
                                .editions
                                .into_iter()
                                .map(|version| LocalImportEvidence {
                                    edition_id: EditionId(version.edition_id),
                                    source: version.source,
                                    status: version.status,
                                    reason: version.reason,
                                })
                                .collect(),
                            tags: work
                                .tags
                                .into_iter()
                                .map(|entry| LocalImportDiff {
                                    namespace: entry.namespace,
                                    name: entry.name,
                                    raw_tag: entry.raw_tag,
                                    action: entry.action,
                                    reason: entry.reason,
                                })
                                .collect(),
                        })
                    })
                    .collect()
            })
            .map_err(failure)
    }

    fn sample_dto(&self, sample: import::Sample) -> Result<LocalImportSample, IpcError> {
        let works = self.work_dtos(sample.works)?;
        Ok(LocalImportSample {
            token: sample.token,
            total: sample.total,
            works,
            counts: convert(sample.counts)?,
        })
    }

    fn discovery_dto(&self, d: import::Discovery) -> Result<LocalImportDiscovery, IpcError> {
        Ok(LocalImportDiscovery {
            sample: self.sample_dto(d.sample)?,
            issues: self.work_dtos(d.issues)?,
            valid_works: d.valid_works,
            missing: d.missing,
            abnormal: d.abnormal,
            skipped: d.skipped,
        })
    }

    pub(crate) fn local_import_folders(
        &self,
        args: LocalImportScope,
    ) -> Result<Vec<String>, IpcError> {
        import::folders(
            &self.db,
            &args.library_uid,
            args.root_id
                .ok_or_else(|| error(CoreCode::InvalidArgument))?
                .0,
        )
        .map_err(failure)
    }

    pub(crate) fn local_import_progress(&self) -> Result<LocalImportProgress, IpcError> {
        let progress = self.import_session.progress()?;
        Ok(LocalImportProgress {
            check_id: progress.active.as_ref().map(|a| a.check_id.clone()),
            checked: progress.checked,
            total: progress.total,
        })
    }

    pub(crate) fn local_import_cancel_check(
        &self,
        args: LocalImportCancelCheck,
    ) -> Result<(), IpcError> {
        self.import_session.cancel(args)
    }

    pub(crate) fn local_import_discover(
        &self,
        args: LocalImportSelection,
    ) -> Result<LocalImportDiscovery, IpcError> {
        let session = &self.import_session;
        let request = LocalImportCancelCheck {
            library_uid: args.library_uid.clone(),
            check_id: args.check_id.clone().unwrap_or_default(),
        };
        session.check(request, || {
            let (dict, _) = self.local_dictionary()?;
            let (d, snapshot) = import::discover_cancellable(
                &self.db,
                convert(args)?,
                &dict,
                |n, t| session.report(n, t),
                &session.cancelled,
            )
            .map_err(failure)?;
            Ok((self.discovery_dto(d)?, snapshot))
        })
    }

    pub(crate) fn local_import_recalculate(
        &self,
        args: LocalImportRecalculate,
    ) -> Result<LocalImportDiscovery, IpcError> {
        let mut cache = self.import_session.acquire()?;
        let cached = cache
            .as_mut()
            .filter(|cached| cached.handle == args.token)
            .ok_or_else(|| error(CoreCode::Conflict))?;
        let (dict, _) = self.local_dictionary()?;
        let d = import::recalculate(
            &self.db,
            &mut cached.snapshot,
            convert(args.selection)?,
            &dict,
        )
        .map_err(failure)?;
        let mut result = self.discovery_dto(d)?;
        cached.token = issue_handle(&mut result.sample);
        cached.handle.clone_from(&result.sample.token);
        Ok(result)
    }

    pub(crate) fn local_import_execute(
        &self,
        args: LocalImportExecute,
    ) -> Result<LocalImportStarted, IpcError> {
        let session = &self.import_session;
        let mut cache = session.acquire()?;
        let cached = cache
            .as_ref()
            .filter(|cached| cached.handle == args.token)
            .ok_or_else(|| error(CoreCode::Conflict))?;
        session.report(0, 0);
        let (dict, _) = self.local_dictionary()?;
        let batch_id = import::execute(
            &self.db,
            convert(args.selection)?,
            &cached.token,
            args.full,
            &dict,
            |n, t| session.report(n, t),
        )
        .map_err(failure)?;
        *cache = None;
        self.wake();
        Ok(LocalImportStarted { batch_id })
    }

    pub(crate) fn local_import_start(
        &self,
        args: LocalImportStart,
    ) -> Result<LocalImportStarted, IpcError> {
        let _guard = self.import_session.acquire()?;
        let (dict, _) = self.local_dictionary()?;
        let batch_id = import::start(
            &self.db,
            &args.library_uid,
            args.root_id.map(|root| root.0),
            &args.token,
            args.full,
            &dict,
        )
        .map_err(failure)?;
        self.wake();
        Ok(LocalImportStarted { batch_id })
    }

    pub(crate) fn local_import_control(&self, args: LocalImportControl) -> Result<(), IpcError> {
        let action = match args.action {
            LocalImportCommand::Pause => "pause",
            LocalImportCommand::Resume => "resume",
            LocalImportCommand::Cancel => "cancel",
            LocalImportCommand::Retry => "retry",
        };
        import::control(&self.db, &args.library_uid, args.batch_id, action).map_err(failure)?;
        self.wake();
        Ok(())
    }

    pub(crate) fn local_import_undo(
        &self,
        args: LocalImportUndoArgs,
    ) -> Result<LocalImportUndo, IpcError> {
        let result = import::undo(&self.db, &args.library_uid, args.batch_id, args.confirm)
            .map_err(failure)?;
        if args.confirm {
            self.events.suggestions_changed(&self.db);
            self.events.reset();
        }
        convert(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_import_check_rejects_concurrent_requests_and_stale_cancel() {
        let session = ImportSession::default();
        let request = |uid: &str, id: &str| LocalImportCancelCheck {
            library_uid: uid.into(),
            check_id: id.into(),
        };
        let result = session.check(request("one", "first"), || {
            session.report(3, 7);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let duplicate =
                        session.check(request("one", "second"), || panic!("重复检查被执行"));
                    assert_eq!(duplicate.unwrap_err().code, ErrorCode::Busy);
                    assert_eq!(session.progress().unwrap().checked, 3);
                    for stale in [request("two", "first"), request("one", "older")] {
                        assert_eq!(session.cancel(stale).unwrap_err().code, ErrorCode::Conflict);
                    }
                    assert!(!session.cancelled.load(Ordering::Relaxed));
                    session.cancel(request("one", "first")).unwrap();
                });
            });
            Err(error(CoreCode::Conflict))
        });
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
        assert!(session.progress().unwrap().active.is_none());
        let retry = session.check(request("one", "second"), || {
            assert!(!session.cancelled.load(Ordering::Relaxed));
            assert_eq!(session.progress().unwrap().checked, 0);
            assert_eq!(
                session.cancel(request("one", "first")).unwrap_err().code,
                ErrorCode::Conflict
            );
            Err(error(CoreCode::Io))
        });
        assert_eq!(retry.unwrap_err().code, ErrorCode::Io);
        assert!(session.acquire().unwrap().is_none());
    }
}
