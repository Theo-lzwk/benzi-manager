//! 061 入口。宿主持有防切换、撤权的租约至调用返回，守卫只检查内存中的有效选择和角色。
use super::{
    check, check_library, compute, digest, local_import, local_metadata, policy, receipts,
    Connection, Context, DbError, Dictionary, Inspection, PathBuf, Rules, Snapshot, WorkId,
};
use crate::db::LibraryDb;
use serde::Serialize;
use std::{collections::BTreeMap, sync::Arc};

pub(super) type Result<T> = std::result::Result<T, DbError>;
pub(super) const STALE: DbError = DbError::Conflict("资料库、规则或作品已变化，请刷新重试");

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Role {
    Reader,
    Admin,
    Desktop,
}

/// 由窗口或服务端会话提供。scope 使用不含凭据的稳定窗口/会话标识。
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub library_uid: String,
    pub generation: u64,
    pub selection: u64,
    pub scope: String,
    pub role: Role,
}

#[derive(Clone)]
pub struct Access {
    pub(super) identity: Identity,
    verify: Arc<dyn Fn() -> Result<Identity> + Send + Sync>,
    pub(super) threshold: policy::Threshold,
    pub(super) now: fn() -> i64,
}

fn denied() -> DbError {
    DbError::Io(std::io::ErrorKind::PermissionDenied.into())
}

impl Access {
    /// 只接受已由宿主认证的有效身份。回调在写线程执行时不得再借用数据库或等待调用者持有的锁。
    pub fn bind(
        verify: impl Fn() -> Result<Identity> + Send + Sync + 'static,
        threshold: policy::Threshold,
    ) -> Result<Self> {
        let identity = verify()?;
        if identity.scope.is_empty() {
            return Err(denied());
        }
        Ok(Self {
            identity,
            verify: Arc::new(verify),
            threshold,
            now: crate::jobs::now_ms,
        })
    }
    /// 由宿主注入时钟，不能使用客户端时间。
    pub fn with_clock(mut self, clock: fn() -> i64) -> Self {
        self.now = clock;
        self
    }

    pub(super) fn ensure(&self, minimum: Role) -> Result<()> {
        let live = (self.verify)()?;
        if live != self.identity {
            return Err(STALE);
        }
        match (live.role, minimum) {
            (Role::Desktop, _) | (_, Role::Reader) | (Role::Admin, Role::Admin) => Ok(()),
            _ => Err(denied()),
        }
    }

    fn context(&self, c: &Connection) -> Result<Context> {
        Ok(Context {
            library_uid: self.identity.library_uid.clone(),
            generation: self.identity.generation,
            selection: self.identity.selection,
            rules_revision: policy::revision(c)?,
        })
    }
    pub(super) fn scope(&self, revision: &str) -> Result<String> {
        digest(&(revision, &self.identity))
    }
}

pub(super) struct Files {
    rules: Option<Rules>,
    originals: BTreeMap<i64, String>,
    input: Option<Inspection>,
    revision: i64,
}

impl Files {
    pub(super) fn collect(
        c: &Connection,
        access: &Access,
        work: WorkId,
        mount: impl FnMut(u32) -> Option<PathBuf>,
    ) -> Result<Self> {
        if !c.is_autocommit() {
            return Err(DbError::InvalidArgument("文件核对须在事务外执行"));
        }
        access.ensure(Role::Reader)?;
        let (rules, revision) = {
            let view = c.unchecked_transaction()?;
            check(&view, &access.context(&view)?, work)?;
            (
                local_import::reading_rules(&view)?,
                local_import::options_revision(&view)?,
            )
        };
        let mut originals = BTreeMap::new();
        let input = rules
            .as_ref()
            .map(|rules| {
                local_metadata::inspect_files(
                    c,
                    work,
                    rules,
                    None,
                    |_| true,
                    mount,
                    Some(&mut originals),
                )
            })
            .transpose()?;
        Ok(Self {
            rules,
            originals,
            input,
            revision,
        })
    }

    pub(super) fn evaluate(
        &self,
        c: &Connection,
        access: &Access,
        work: WorkId,
        dict: &Dictionary,
    ) -> Result<(Snapshot, String)> {
        if self.revision != local_import::options_revision(c)?
            || self.rules != local_import::reading_rules(c)?
        {
            return Err(STALE);
        }
        let mut ctx = access.context(c)?;
        // 共享部分只用于核对另一端已经完成的同笔动作，外发修订仍必须绑定当次选择及会话。
        ctx.selection = 0;
        let mut snapshot = compute(
            c,
            &ctx,
            work,
            self.rules.as_ref(),
            dict,
            self.input.clone(),
            &self.originals,
        )?;
        let common = snapshot.revision.clone();
        snapshot.context.selection = access.identity.selection;
        snapshot.revision = access.scope(&common)?;
        if access.identity.role == Role::Reader {
            snapshot.automatic.clear();
            for candidate in &mut snapshot.candidates {
                candidate.actions.clear();
                candidate.pending_ids.clear();
                candidate.keys.clear();
            }
        }
        Ok((snapshot, common))
    }
}

/// 只读路径，包括单连接冷库。在借到的连接内完成校验，不向服务端透传内部证据。
pub fn read(
    c: &Connection,
    access: &Access,
    work: WorkId,
    dict: &Dictionary,
    mount: impl FnMut(u32) -> Option<PathBuf>,
) -> Result<Snapshot> {
    let files = Files::collect(c, access, work, mount)?;
    let view = c.unchecked_transaction()?;
    let (snapshot, _) = files.evaluate(&view, access, work, dict)?;
    access.ensure(Role::Reader)?;
    Ok(snapshot)
}

pub struct Settings {
    pub revision: String,
    pub state: policy::Management,
    pub replay: bool,
}

#[derive(Serialize)]
pub struct Change {
    pub operation_id: String,
    pub revision: String,
    pub command: policy::Command,
}

fn current(c: &Connection, access: &Access) -> Result<Settings> {
    let ctx = access.context(c)?;
    check_library(c, &ctx)?;
    let state = policy::manage(c)?;
    let revision = access.scope(&digest(&(ctx, &state, local_import::options_revision(c)?))?)?;
    Ok(Settings {
        revision,
        state,
        replay: false,
    })
}

/// 仅桌面管理入口，包含屏蔽记录。
pub fn management(c: &Connection, access: &Access) -> Result<Settings> {
    access.ensure(Role::Desktop)?;
    let view = c.unchecked_transaction()?;
    let settings = current(&view, access)?;
    access.ensure(Role::Desktop)?;
    Ok(settings)
}

/// 校验完整管理快照及操作号。对照和改名继续使用已有的影响确认流程。
pub fn configure(db: &LibraryDb, access: &Access, change: Change) -> Result<Settings> {
    access.ensure(Role::Desktop)?;
    if matches!(
        change.command,
        policy::Command::Later { .. } | policy::Command::Never { .. }
    ) {
        return Err(DbError::InvalidArgument("答复提示须核对原操作与作品"));
    }
    let access = access.clone();
    db.write(move |tx| {
        access.ensure(Role::Desktop)?;
        let mut settings = current(tx, &access)?;
        let receipt = receipts::Key::new(&access, &change.operation_id, 0, &change)?;
        if receipt.replay(tx)? {
            settings.replay = true;
        } else {
            if change.revision != settings.revision {
                return Err(STALE);
            }
            let now = (access.now)();
            policy::apply_with(tx, &change.command, now, access.threshold)?;
            settings = current(tx, &access)?;
            receipt.save(tx, &change.revision, &settings.revision, now)?;
        }
        access.ensure(Role::Desktop)?;
        Ok(settings)
    })
}
