//! 桌面窗口的登记与选择。不跨窗口传递准备结果；不在持有登记锁时等待数据库或停服。
use crate::{
    error::{database, error},
    paths::RegisteredRoot,
    registry::{Catalog, Record},
    selection::{Context, Document},
    state::AppState,
};
use benzi_core::error::ErrorCode as CoreCode;
use benzi_ipc::*;
use rusqlite::Connection;
use std::{
    hash::{BuildHasher, RandomState},
    sync::Mutex,
    time::SystemTime,
};

type Result<T> = std::result::Result<T, IpcError>;

fn conflict() -> IpcError {
    error(CoreCode::Conflict)
}

fn serial(raw: &str) -> Result<u64> {
    raw.parse::<u64>()
        .ok()
        .filter(|n| *n != 0 && n.to_string() == raw)
        .ok_or_else(|| error(CoreCode::InvalidArgument))
}

pub(crate) fn bootstrap(host: &AppState, label: &str) -> DesktopBootstrap {
    let mut result = DesktopBootstrap {
        version: host.info.version.into(),
        context: None,
        legacy: false,
        theme: None,
        fault: None,
        update_unavailable: Some("尚未选择可验证的资料库，无法读取更新网络设置".into()),
    };
    let mut inspect = || -> Result<()> {
        let _guard = host.management_guard()?;
        let selection = host.desktop()?;
        let Some(context) = selection.context(label)? else {
            return Ok(());
        };
        let request = selection.request(label, &context, false)?;
        let service = request.service();
        let index = service.catalog.guard()?;
        let record = index.find(&context.library_uid).ok_or_else(conflict)?;
        if !record.same_binding(&service.record) {
            return Err(conflict());
        }
        result.context = Some((&context).into());
        result.legacy = record.is_original_layout();
        result.theme = record.appearance().theme;
        drop(index);
        let status = service.services_status();
        if status.state == ServicesState::Failed {
            return Err(status.error.unwrap_or_else(|| error(CoreCode::Internal)));
        }
        result.update_unavailable = crate::updater::network_settings(service)
            .err()
            .map(|e| e.message);
        Ok(())
    };
    if let Err(e) = inspect() {
        result.fault = Some(e);
    }
    result
}

struct PendingDetach {
    document: Document,
    context: Option<Context>,
    preview: LibraryDetachPreview,
    shared_sessions: Vec<i64>,
}

#[derive(Default)]
pub(crate) struct Confirmations {
    detach: Mutex<Option<PendingDetach>>,
    pub(crate) partition: crate::partition::commands::Tickets,
}

/// 每次调用都在实际工作线程取得管理互斥锁，随后再次核对原选择。
pub(crate) struct Management<'a> {
    pub(crate) host: &'a AppState,
    pub(crate) label: &'a str,
    pub(crate) expected: Option<&'a Context>,
    pub(crate) document: Document,
    pub(crate) catalog: &'a Catalog,
    pub(crate) confirmations: &'a Confirmations,
    _guard: std::sync::MutexGuard<'a, ()>,
}

impl<'a> Management<'a> {
    pub(crate) fn acquire(
        host: &'a AppState,
        label: &'a str,
        expected: Option<&'a Context>,
        document: Document,
        confirmations: &'a Confirmations,
    ) -> Result<Self> {
        let guard = host.management_guard()?;
        host.desktop()?
            .in_document(label, expected, document, || Ok(()))?;
        Ok(Self {
            host,
            label,
            expected,
            document,
            catalog: host.catalog.as_deref().ok_or_else(conflict)?,
            confirmations,
            _guard: guard,
        })
    }

    /// 只持登记锁取得根快照，执行只读 SQL 时不等待其他服务的锁。
    fn inspect<T>(
        &self,
        record: &Record,
        read: impl FnOnce(&Connection, &[RegisteredRoot]) -> Result<T>,
    ) -> Result<T> {
        if let Some(service) = self.host.running_library(&record.library_uid)? {
            if !service.record.same_binding(record) {
                return Err(conflict());
            }
            let roots = self.catalog.guard()?.menu_roots(record)?;
            service
                .db
                .read(|db| Ok(read(db, &roots)))
                .map_err(database)?
        } else {
            self.catalog.inspect_closed(record, read)
        }
    }

    pub(crate) fn libraries_list(&self) -> Result<DesktopLibraries> {
        let index = self.catalog.guard()?.clone();
        index.menu(self.expected.map(Into::into), |record| {
            self.inspect(record, |db, roots| {
                let count = db
                    .query_row("SELECT count(*) FROM works", [], |row| row.get::<_, u64>(0))
                    .map_err(|e| database(e.into()))?;
                Ok((count, self.catalog.offline(roots)?))
            })
        })
    }

    pub(crate) fn libraries_manage(&self, args: LibraryManagement) -> Result<DesktopLibraries> {
        self.catalog.edit(serial(&args.revision)?, args.operation)?;
        self.libraries_list()
    }

    pub(crate) fn begin(&self, args: LibraryTarget) -> Result<u64> {
        self.host.desktop()?.begin_in_document(
            self.label,
            self.expected,
            self.document,
            &args.library_uid,
        )
    }

    pub(crate) fn library_commit(&self, args: SwitchTicket) -> Result<LibraryContext> {
        let context = self
            .host
            .desktop()?
            .commit(self.label, serial(&args.ticket)?)?;
        self.confirmations
            .detach
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        Ok((&context).into())
    }

    pub(crate) fn library_cancel(&self, args: SwitchTicket) -> Result<()> {
        self.host
            .desktop()?
            .cancel(self.label, serial(&args.ticket)?)
    }

    pub(crate) fn library_release(&self, args: LibraryTarget) -> Result<bool> {
        if self.catalog.guard()?.find(&args.library_uid).is_none() {
            return Err(error(CoreCode::NotFound));
        }
        self.host.release_idle(&args.library_uid)
    }

    fn impact(
        &self,
        target: DetachTarget,
        token: String,
    ) -> Result<(LibraryDetachPreview, Vec<i64>)> {
        let index = self.catalog.guard()?.clone();
        index.require_revision(serial(&target.revision)?)?;
        let record = index
            .find(&target.library_uid)
            .ok_or_else(|| error(CoreCode::NotFound))?;
        let jobs: u64 = self.inspect(record, |db, _| {
            db.query_row(
                "SELECT count(*) FROM jobs WHERE state IN ('queued','running')",
                [],
                |r| r.get(0),
            )
            .map_err(|e| database(e.into()))
        })?;
        let sessions = crate::remote::Remote::shared_sessions(&self.host.remote().gate()?, record)?;
        Ok((
            LibraryDetachPreview {
                token,
                display_name: record.appearance().display_name,
                current: self
                    .expected
                    .is_some_and(|c| c.library_uid == target.library_uid),
                last_library: index.only_library(),
                library_uid: target.library_uid,
                revision: target.revision,
                active_jobs: jobs.to_string(),
                remote_sessions: sessions.len().to_string(),
            },
            sessions,
        ))
    }

    pub(crate) fn library_detach_preview(
        &self,
        args: DetachTarget,
    ) -> Result<LibraryDetachPreview> {
        let token = RandomState::new().hash_one(SystemTime::now()).to_string();
        let (preview, shared_sessions) = self.impact(args, token)?;
        // 读影响清单时窗口可能已经重载，仍在原文档才能登记票据。
        self.with_confirmation(|slot| {
            *slot = Some(PendingDetach {
                document: self.document,
                context: self.expected.cloned(),
                preview: preview.clone(),
                shared_sessions,
            });
            Ok(())
        })?;
        Ok(preview)
    }

    fn with_confirmation<T>(
        &self,
        operation: impl FnOnce(&mut Option<PendingDetach>) -> Result<T>,
    ) -> Result<T> {
        self.host
            .desktop()?
            .in_document(self.label, self.expected, self.document, || {
                let mut slot = self
                    .confirmations
                    .detach
                    .lock()
                    .map_err(|_| error(CoreCode::Internal))?;
                operation(&mut slot)
            })
    }

    pub(crate) fn library_detach(&self, args: DetachConfirmation) -> Result<()> {
        // 消费与文档换代互斥。取消和影响复查失败同样会用掉这张票据。
        let approval = self.with_confirmation(|slot| {
            slot.take_if(|a| {
                a.document == self.document
                    && a.context.as_ref() == self.expected
                    && a.preview.token == args.token
                    && a.preview.library_uid == args.library_uid
                    && a.preview.revision == args.revision
            })
            .ok_or_else(conflict)
        })?;
        if !args.confirmed {
            return Ok(());
        }
        let revision = serial(&args.revision)?;
        let target = DetachTarget {
            library_uid: args.library_uid.clone(),
            revision: args.revision,
        };
        let (preview, sessions) = self.impact(target, args.token)?;
        if preview != approval.preview || sessions != approval.shared_sessions {
            return Err(conflict());
        }
        // 查询影响时不持有窗口锁。停服前再次确认归属，此时已归还只读连接。
        self.host
            .desktop()?
            .in_document(self.label, self.expected, self.document, || Ok(()))?;
        self.host.detach_library_checked(
            self.label,
            self.expected,
            revision,
            &args.library_uid,
            Some(&sessions),
        )
    }
}
