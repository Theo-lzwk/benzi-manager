//! 先在读连接上收集文件证据，归还连接后再由写事务复核修订和权限。
use super::{
    access::{Access, Files, Result, Role, STALE},
    policy,
    receipts::{self, encode},
    Action, Candidate, DbError, Dictionary, PathBuf, Snapshot, WorkId,
};
use crate::db::{
    repo::tags::{self, TagNamespace, TagSource, WorkTag},
    LibraryDb,
};
use rusqlite::{params, Transaction};
use serde::Serialize;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone, Serialize)]
pub struct Submission {
    pub operation_id: String,
    pub revision: String,
    pub action: Operation,
}

#[derive(Clone, Serialize)]
pub enum Answer {
    Favorite,
    Later,
    Never,
}

#[derive(Clone, Serialize)]
pub enum Operation {
    /// 必须是同一会话中本作成功提交后实际返回的提示。
    Respond {
        original: String,
        tag: i64,
        answer: Answer,
    },
    /// 同作同一动作的候选 ID。先明确对照由桌面单独走已有的影响确认路径。
    Select { action: Action, ids: Vec<String> },
    /// 客户端只表达自动采纳意图，无权指定集合。
    Automatic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Committed,
    Replay,
    AlreadyAdded,
}

#[derive(Debug)]
pub struct Outcome {
    pub snapshot: Snapshot,
    pub applied: Applied,
    /// 仅本次成功主动添加触发，幂等返回与其他模式不携带。
    pub prompts: Vec<i64>,
}

const INVALID: DbError = DbError::InvalidArgument("请选择当前作品可操作的候选");

fn select<'a>(snapshot: &'a Snapshot, operation: &Operation) -> Result<Vec<&'a Candidate>> {
    let (ids, action) = match operation {
        Operation::Respond { .. } => return Err(INVALID),
        Operation::Automatic => (&snapshot.automatic, Action::Add),
        Operation::Select { ids, action } => (ids, *action),
    };
    let wanted = ids.iter().collect::<BTreeSet<_>>();
    if ids.is_empty() || ids.len() != wanted.len() || action == Action::Clarify {
        return Err(INVALID);
    }
    let items = snapshot
        .candidates
        .iter()
        .filter(|c| wanted.contains(&c.id))
        .collect::<Vec<_>>();
    if items.len() != ids.len()
        || items
            .iter()
            .any(|c| !c.actions.contains(&action) || (c.single_only && items.len() != 1))
    {
        return Err(INVALID);
    }
    Ok(items)
}

fn add(
    tx: &Transaction<'_>,
    work: WorkId,
    item: &Candidate,
    active: bool,
    favorite: bool,
    now: i64,
) -> Result<i64> {
    let ns = TagNamespace::parse(&item.namespace).ok_or(INVALID)?;
    let tag = tags::get_or_create(tx, ns, &item.name, now)?;
    if item.target_id.is_some_and(|id| id != tag.0)
        || (!active && (item.target_id.is_none() || !policy::can_auto(tx, tag.0, &item.namespace)?))
        || policy::protected(tx, work.0, &item.keys, Some(tag.0))?
        || tags::is_vetoed(tx, work, tag)?
        || tx
            .prepare_cached("SELECT 1 FROM work_tags WHERE work_id=? AND tag_id=?")?
            .exists(params![work, tag])?
    {
        return Err(STALE);
    }
    if !tags::add(
        tx,
        WorkTag {
            work_id: work,
            tag_id: tag,
            source: if active {
                TagSource::Manual
            } else {
                TagSource::Rule
            },
            confirmed: true,
            confidence: 1.0,
            created_at: now,
        },
    )? {
        return Err(STALE);
    }
    // 保留用户已核对的最终目标。旧建议的来源和标识写入同一事务的证据，避免旧别名另建关联。
    for id in &item.pending_ids {
        if tx.execute(
            "DELETE FROM tag_suggestions WHERE id=? AND work_id=? AND state='pending'",
            params![id, work],
        )? != 1
        {
            return Err(STALE);
        }
    }
    policy::choose(tx, work.0, tag.0, &item.keys, favorite, active, now)?;
    Ok(tag.0)
}

struct Commit<'a> {
    access: &'a Access,
    work: WorkId,
    dict: &'a Dictionary,
    files: Files,
    request: &'a Submission,
}

impl Commit<'_> {
    fn run(self, tx: &Transaction<'_>) -> Result<Outcome> {
        let Self {
            access,
            work,
            dict,
            files,
            request,
        } = self;
        access.ensure(Role::Admin)?;
        let receipt = receipts::Key::new(access, &request.operation_id, work.0, request)?;
        let (snapshot, base) = files.evaluate(tx, access, work, dict)?;
        let mut outcome = Outcome {
            snapshot,
            applied: Applied::Replay,
            prompts: Vec::new(),
        };
        if receipt.replay(tx)? {
            return Ok(outcome);
        }
        let now = (access.now)();
        if request.revision != outcome.snapshot.revision {
            if !matches!(
                request.action,
                Operation::Automatic
                    | Operation::Select {
                        action: Action::Add | Action::AddAndFavorite,
                        ..
                    }
            ) || !receipt.completed(
                tx,
                access,
                &request.revision,
                &encode(&request.action)?,
                &base,
            )? {
                return Err(STALE);
            }
            receipt.save(tx, "{}", &base, now)?;
            outcome.applied = Applied::AlreadyAdded;
            return Ok(outcome);
        }
        let items = if let Operation::Respond {
            original,
            tag,
            answer,
        } = &request.action
        {
            if !policy::prompts(tx, work.0, now, access.threshold)?.contains(tag)
                || !receipt.issued(tx, original, &base, &policy::identity(tx, *tag)?)?
            {
                return Err(STALE);
            }
            let command = match answer {
                Answer::Favorite => policy::Command::Favorite {
                    tag: *tag,
                    value: true,
                },
                Answer::Never => policy::Command::Never { tag: *tag },
                Answer::Later => policy::Command::Later { tag: *tag },
            };
            policy::apply_with(tx, &command, now, access.threshold)?;
            Vec::new()
        } else {
            select(&outcome.snapshot, &request.action)?
        };
        let mut added = BTreeSet::new();
        let mut rows = Vec::new();
        for item in items {
            let target = match request.action {
                Operation::Select {
                    action: action @ (Action::Block | Action::Ignore),
                    ..
                } => {
                    policy::reject(
                        tx,
                        work.0,
                        &item.keys,
                        item.target_id,
                        action == Action::Block,
                        now,
                    )?;
                    item.target_id
                }
                _ => {
                    let active = !matches!(request.action, Operation::Automatic);
                    let favorite = matches!(
                        request.action,
                        Operation::Select {
                            action: Action::AddAndFavorite,
                            ..
                        }
                    );
                    let id = add(tx, work, item, active, favorite, now)?;
                    if active && !favorite {
                        added.insert(id);
                    }
                    Some(id)
                }
            };
            let pending = outcome
                .snapshot
                .suggestions
                .iter()
                .filter(|s| item.pending_ids.contains(&s.id))
                .collect::<Vec<_>>();
            let identity = target.map(|id| policy::identity(tx, id)).transpose()?;
            rows.push((
                &item.id,
                target,
                identity,
                &item.keys,
                &item.edition_ids,
                pending,
            ));
        }

        let (snapshot, result) = files.evaluate(tx, access, work, dict)?;
        if !added.is_empty() && snapshot.mode == policy::Mode::Learning {
            outcome.prompts = policy::prompts(tx, work.0, now, access.threshold)?
                .into_iter()
                .filter(|id| added.contains(id))
                .collect();
        }
        let prompts = outcome
            .prompts
            .iter()
            .map(|id| policy::identity(tx, *id))
            .collect::<Result<Vec<_>>>()?;
        let evidence = encode(
            &serde_json::json!({"base":base,"editions":outcome.snapshot.editions,"rows":rows,"prompts":prompts}),
        )?;
        receipt.save(tx, &evidence, &result, now)?;
        outcome.snapshot = snapshot;
        outcome.applied = Applied::Committed;
        Ok(outcome)
    }
}

/// 宿主须以持有租约的当前库调用。仅成功且 Committed 时通知该库，返回时仍须按选择丢弃晚到响应。
pub fn submit(
    db: &LibraryDb,
    access: &Access,
    work: WorkId,
    request: Submission,
    dict: Arc<Dictionary>,
    mount: impl FnMut(u32) -> Option<PathBuf> + Send + 'static,
) -> Result<Outcome> {
    access.ensure(Role::Admin)?;
    let access = access.clone();
    let files = db.read(|c| Files::collect(c, &access, work, mount))?;
    db.write(move |tx| {
        let outcome = Commit {
            access: &access,
            work,
            dict: &dict,
            files,
            request: &request,
        }
        .run(tx)?;
        access.ensure(Role::Admin)?;
        Ok(outcome)
    })
}
