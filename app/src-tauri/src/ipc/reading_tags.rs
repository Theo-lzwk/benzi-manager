//! 桌面只允许按 Bound 取得的窗口、选择和库提交。Request 的两级写屏障覆盖事件发布。
use super::*;
use crate::{dto::enum_value, library::core_namespace, local_import::convert, selection::MAIN};
use benzi_core::{
    db::repo::WorkId as Work,
    error::DbError,
    reading_tags::{self as core, policy},
};
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

type Result<T> = std::result::Result<T, IpcError>;

fn failure(cause: DbError) -> IpcError {
    error(cause.code())
}

// 与 HTTP 一致，附带文本和旧建议不能夹带路径。
fn label(name: String) -> String {
    if name.contains('\\')
        || name.trim_start().starts_with('/')
        || name.contains(":/")
        || name.contains("../")
        || name.contains("//")
        || name.contains(" /")
    {
        "[路径已隐藏]".into()
    } else {
        name
    }
}

fn mode(m: policy::Mode) -> ReadingMode {
    match m {
        policy::Mode::Manual => ReadingMode::Manual,
        policy::Mode::Learning => ReadingMode::Learning,
        policy::Mode::Curated => ReadingMode::Curated,
    }
}

fn action(a: core::Action) -> ReadingAction {
    match a {
        core::Action::Add => ReadingAction::Add,
        core::Action::AddAndFavorite => ReadingAction::AddAndFavorite,
        core::Action::Ignore => ReadingAction::Ignore,
        core::Action::Block => ReadingAction::Block,
        core::Action::Clarify => ReadingAction::Clarify,
    }
}

fn operation(op: ReadingOperation) -> core::Operation {
    match op {
        ReadingOperation::Automatic {} => core::Operation::Automatic,
        ReadingOperation::Respond {
            original,
            tag,
            answer,
        } => core::Operation::Respond {
            original,
            tag: tag.0,
            answer: match answer {
                ReadingAnswer::Favorite => core::Answer::Favorite,
                ReadingAnswer::Later => core::Answer::Later,
                ReadingAnswer::Never => core::Answer::Never,
            },
        },
        ReadingOperation::Select { action, ids } => core::Operation::Select {
            ids,
            action: match action {
                ReadingAction::Add => core::Action::Add,
                ReadingAction::AddAndFavorite => core::Action::AddAndFavorite,
                ReadingAction::Ignore => core::Action::Ignore,
                ReadingAction::Block => core::Action::Block,
                ReadingAction::Clarify => core::Action::Clarify,
            },
        },
    }
}

fn command(cmd: ReadingCommand) -> policy::Command {
    match cmd {
        ReadingCommand::Favorite { tag, value } => policy::Command::Favorite { tag: tag.0, value },
        ReadingCommand::Unblock { id } => policy::Command::Unblock { id },
        ReadingCommand::Configure { mode, authorized } => policy::Command::Configure {
            mode: match mode {
                ReadingMode::Manual => policy::Mode::Manual,
                ReadingMode::Learning => policy::Mode::Learning,
                ReadingMode::Curated => policy::Mode::Curated,
            },
            authorized: authorized
                .into_iter()
                .map(|n| core_namespace(n).as_str().to_owned())
                .collect(),
        },
    }
}

fn settings(s: core::Settings) -> Result<ReadingSettings> {
    let data = s.state;
    Ok(ReadingSettings {
        revision: s.revision,
        replay: s.replay,
        mode: mode(data.policy.mode),
        authorized: data
            .policy
            .authorized
            .iter()
            .map(|s| enum_value(s))
            .collect::<Result<_>>()?,
        rules: convert(data.rules)?,
        targets: data
            .targets
            .into_iter()
            .map(|t| {
                Ok(ReadingTarget {
                    tag: TagId(t.tag),
                    namespace: enum_value(&t.namespace)?,
                    name: label(t.name),
                    favorite: t.favorite,
                    silenced: t.silenced,
                    works: t.works,
                })
            })
            .collect::<Result<_>>()?,
        blocks: data
            .blocks
            .into_iter()
            .map(|b| ReadingBlock {
                id: b.id,
                tag: b.tag.map(TagId),
                namespace: label(b.namespace),
                key: label(b.key),
            })
            .collect(),
    })
}

fn snapshot(view: core::Snapshot) -> Result<ReadingSnapshot> {
    let pending = view.visible_pending;
    let visible: HashSet<_> = pending.iter().map(|p| p.id).collect();
    let any = |status: &str| view.editions.iter().any(|e| e.status == status);
    let issues = view
        .editions
        .iter()
        .map(|e| e.reason.clone())
        .filter(|s| !s.is_empty())
        .collect::<BTreeSet<_>>();
    let status = if view.editions.is_empty() {
        ReadingStatus::Disabled
    } else if any("conflict") {
        ReadingStatus::Conflict
    } else if any("failed") || issues.contains("inactive") {
        ReadingStatus::Unavailable
    } else if any("ok") {
        ReadingStatus::Ready
    } else {
        ReadingStatus::Empty
    };
    Ok(ReadingSnapshot {
        work_id: WorkId(view.work_id),
        revision: view.revision,
        formal: view
            .formal
            .into_iter()
            .map(|f| {
                Ok(ReadingFormal {
                    id: TagId(f.id),
                    namespace: enum_value(&f.namespace)?,
                    name: label(f.name),
                    source: label(f.source),
                    confirmed: f.confirmed,
                })
            })
            .collect::<Result<_>>()?,
        candidates: view
            .candidates
            .into_iter()
            .map(|c| {
                Ok(ReadingCandidate {
                    id: c.id,
                    namespace: (!c.namespace.is_empty())
                        .then(|| enum_value(&c.namespace))
                        .transpose()?,
                    name: label(c.name),
                    target_id: c.target_id.map(TagId),
                    raw_tags: c.raw_tags.into_iter().map(label).collect(),
                    pending_ids: c
                        .pending_ids
                        .into_iter()
                        .filter(|id| visible.contains(id))
                        .collect(),
                    state: match c.state {
                        core::State::Clarify => ReadingState::Clarify,
                        core::State::Eligible => ReadingState::Eligible,
                        core::State::Manual => ReadingState::Manual,
                        core::State::Hidden => return Err(error(CoreCode::Internal)),
                    },
                    reason: c.reason,
                    actions: c.actions.into_iter().map(action).collect(),
                    single_only: c.single_only,
                })
            })
            .collect::<Result<_>>()?,
        suggestions: pending
            .into_iter()
            .filter(|p| view.excluded_pending_ids.binary_search(&p.id).is_err())
            .map(|p| {
                Ok(sourced::SuggestionDto {
                    id: p.id,
                    namespace: enum_value(p.namespace.as_str())?,
                    name: label(p.name),
                    confidence: p.confidence,
                    origin: enum_value(p.origin.as_str())?,
                    source_provider: p.source_provider.map(label),
                })
            })
            .collect::<Result<_>>()?,
        counts: view.counts,
        remaining: view.remaining,
        mode: mode(view.mode),
        can_automatic: !view.automatic.is_empty(),
        status,
        issues: issues.into_iter().collect(),
    })
}

impl Operation<'_> {
    fn access(&self) -> Result<core::Access> {
        // 选择由 Bound 的窗口写屏障固定，写线程只能检查内存。不可再锁登记表或借库。
        let ctx = self.receipt.context.clone();
        let service = Arc::downgrade(self.service);
        core::Access::bind(
            move || {
                let live = service.upgrade().ok_or(DbError::Closed)?;
                if live.is_stopping() || !live.events.selected(&ctx) {
                    return Err(DbError::Conflict("资料库已更换"));
                }
                Ok(core::Identity {
                    library_uid: ctx.library_uid.clone(),
                    generation: ctx.data_generation,
                    selection: ctx.selection_epoch,
                    scope: MAIN.into(),
                    role: core::Role::Desktop,
                })
            },
            policy::Threshold::default(),
        )
        .map_err(failure)
    }

    fn reading_mounts(&self) -> impl FnMut(u32) -> Option<PathBuf> + Send + 'static {
        let mounts = self.probe.mounted_volumes().ok();
        move |serial| {
            mounts
                .as_ref()?
                .volumes
                .iter()
                .find(|v| v.serial == serial)
                .map(|v| v.mount.clone())
        }
    }

    pub(super) fn reading_tags_get(&self, args: WorkArgs) -> Result<ReadingSnapshot> {
        let access = self.access()?;
        let work = Work(args.work_id.0);
        let (dict, _) = self.local_dictionary()?;
        let mounts = self.reading_mounts();
        let view = self
            .db
            .read(|c| core::read(c, &access, work, &dict, mounts))
            .map_err(failure)?;
        snapshot(view)
    }

    pub(super) fn reading_tags_submit(&self, args: ReadingSubmitArgs) -> Result<ReadingOutcome> {
        let access = self.access()?;
        let work = Work(args.work_id.0);
        let (dict, _) = self.local_dictionary()?;
        let request = core::Submission {
            operation_id: args.operation_id,
            revision: args.revision,
            action: operation(args.action),
        };
        let outcome = core::submit(
            &self.db,
            &access,
            work,
            request,
            dict,
            self.reading_mounts(),
        )
        .map_err(failure)?;
        let applied = match outcome.applied {
            core::Applied::Committed => {
                if !self.is_stopping() {
                    self.events.reading_changed(
                        &self.db,
                        &self.receipt.context,
                        Some(args.work_id),
                    );
                }
                ReadingApplied::Committed
            }
            core::Applied::Replay => ReadingApplied::Replay,
            core::Applied::AlreadyAdded => ReadingApplied::AlreadyAdded,
        };
        Ok(ReadingOutcome {
            snapshot: snapshot(outcome.snapshot)?,
            applied,
            prompts: outcome.prompts.into_iter().map(TagId).collect(),
        })
    }

    pub(super) fn reading_tags_management(&self) -> Result<ReadingSettings> {
        let access = self.access()?;
        settings(
            self.db
                .read(|c| core::management(c, &access))
                .map_err(failure)?,
        )
    }

    pub(super) fn reading_tags_configure(
        &self,
        args: ReadingConfigureArgs,
    ) -> Result<ReadingSettings> {
        let access = self.access()?;
        let change = core::Change {
            operation_id: args.operation_id,
            revision: args.revision,
            command: command(args.command),
        };
        let result = core::configure(&self.db, &access, change).map_err(failure)?;
        if !result.replay && !self.is_stopping() {
            self.events
                .reading_changed(&self.db, &self.receipt.context, None);
        }
        settings(result)
    }
}
