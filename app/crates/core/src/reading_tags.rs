//! 单作随附标签检查。返回的是核心领域结果，含后端证据，禁止直接作为 IPC/HTTP 响应。
mod access;
mod actions;
pub mod policy;
mod receipts;
pub use access::{configure, management, read, Access, Change, Identity, Role, Settings};
pub use actions::{submit, Answer, Applied, Operation, Outcome, Submission};
mod group;
mod protection;

use crate::{
    db::{
        registration,
        repo::{tag_aliases, WorkId},
    },
    error::DbError,
    local_import,
    local_metadata::{self, mapping, Inspection, Rules},
    online::Dictionary,
};
use rusqlite::Connection;
use serde::Serialize;
use std::{collections::BTreeMap, path::PathBuf};

/// 由宿主核实的当前选择及策略修订，不从原词或客户端推导。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Context {
    pub library_uid: String,
    pub generation: u64,
    pub selection: u64,
    pub rules_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Formal {
    pub id: i64,
    pub namespace: String,
    pub name: String,
    pub source: String,
    pub confirmed: bool,
    created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Edition {
    pub edition_id: i64,
    /// 原包或目录页面清单的即时文件状态。附带文件内容另由 revision 表示。
    pub source_revision: Option<String>,
    pub revision: String,
    pub source: String,
    pub status: String,
    pub reason: String,
}

/// 同目标相遇时取更严格一档。Eligible 仍需独立核验常用、授权、角色及策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum State {
    Hidden,
    Clarify,
    Manual,
    Eligible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Action {
    Clarify,
    Add,
    AddAndFavorite,
    Ignore,
    Block,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Resolved {
    namespace: String,
    name: String,
    key: String,
    target_id: Option<i64>,
    pending_ids: Vec<i64>,
    state: State,
    reason: String,
    keys: Vec<mapping::Key>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub namespace: String,
    pub name: String,
    pub key: String,
    pub target_id: Option<i64>,
    pub raw_tags: Vec<String>,
    pub edition_ids: Vec<i64>,
    pub pending_ids: Vec<i64>,
    pub state: State,
    pub reason: String,
    /// 仅表示证据允许的操作，宿主还需按角色收窄。
    pub actions: Vec<Action>,
    /// 超限项只能在单独核对后逐个选择。
    pub single_only: bool,
    // 仅供当前事务核对否决、学习与写入证据。
    keys: Vec<mapping::Key>,
}

// 旧建议可以原地更改名称、来源与状态。仅比较建议 ID 不足以识别过期操作。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Suggestion {
    id: i64,
    namespace: String,
    name: String,
    origin: String,
    provider: Option<String>,
    alias: Option<String>,
    state: String,
    updated_at: i64,
}

fn suggestions(conn: &Connection, work: WorkId) -> Result<Vec<Suggestion>, DbError> {
    let mut stmt=conn.prepare_cached("SELECT id,namespace,name,origin,source_provider,online_alias,state,updated_at FROM tag_suggestions WHERE work_id=?1 ORDER BY id")?;
    let rows = stmt.query_map([work], |r| {
        Ok(Suggestion {
            id: r.get(0)?,
            namespace: r.get(1)?,
            name: r.get(2)?,
            origin: r.get(3)?,
            provider: r.get(4)?,
            alias: r.get(5)?,
            state: r.get(6)?,
            updated_at: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[derive(Clone, PartialEq)]
pub struct Snapshot {
    pub context: Context,
    pub work_id: i64,
    pub revision: String,
    pub formal: Vec<Formal>,
    pub candidates: Vec<Candidate>,
    pub counts: BTreeMap<String, usize>,
    pub remaining: usize,
    pub mode: policy::Mode,
    pub automatic: Vec<String>,
    pub editions: Vec<Edition>,
    pub excluded_pending_ids: Vec<i64>,
    /// 同一事务中旧入口可见的待确认项，展示时还需排除与候选重叠的编号。
    pub visible_pending: Vec<crate::db::repo::suggestions::Item>,
    // 不接受外部构造的证据，也不向界面暴露隐藏项或保护键。
    suggestions: Vec<Suggestion>,
    inspection: Option<Inspection>,
    resolved: Vec<Resolved>,
}

// 禁止意外把隐藏原词与旧建议带入日志。
impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("remaining", &self.remaining)
            .field("edition_count", &self.editions.len())
            .finish_non_exhaustive()
    }
}

fn digest(value: &impl Serialize) -> Result<String, DbError> {
    let bytes = serde_json::to_vec(value).map_err(|_| DbError::InvalidArgument("阅读证据无效"))?;
    Ok(format!(
        "{:032x}",
        twox_hash::xxhash3_128::Hasher::oneshot(&bytes)
    ))
}

fn check_library(conn: &Connection, ctx: &Context) -> Result<(), DbError> {
    if ctx.generation == 0
        || registration::identity(conn)? != ctx.library_uid
        || !conn
            .prepare_cached("SELECT 1 FROM meta WHERE key='data_generation' AND value=?1")?
            .exists([ctx.generation.to_string()])?
    {
        return Err(DbError::Conflict("资料库已变化"));
    }
    Ok(())
}

fn check(conn: &Connection, ctx: &Context, work: WorkId) -> Result<(), DbError> {
    check_library(conn, ctx)?;
    if !conn
        .prepare_cached("SELECT 1 FROM works WHERE id=?1")?
        .exists([work])?
    {
        return Err(DbError::NotFound);
    }
    Ok(())
}

/// 在当前连接上检查一部作品。调用方传入已核验的选项和挂载映射，None 表示关闭。
/// 挂载回调不得再次借用连接。先读取文件，再在同一数据库快照内核对归属及保护状态。
pub fn inspect(
    conn: &Connection,
    context: &Context,
    work: WorkId,
    rules: Option<&Rules>,
    dict: &Dictionary,
    mount_for: impl FnMut(u32) -> Option<PathBuf>,
) -> Result<Snapshot, DbError> {
    check(conn, context, work)?;
    let mut originals = BTreeMap::new();
    let input = rules
        .map(|r| {
            local_metadata::inspect_files(
                conn,
                work,
                r,
                None,
                |_| true,
                mount_for,
                Some(&mut originals),
            )
        })
        .transpose()?;
    if conn.is_autocommit() {
        let view = conn.unchecked_transaction()?;
        compute(&view, context, work, rules, dict, input, &originals)
    } else {
        compute(conn, context, work, rules, dict, input, &originals)
    }
}

// 纯数据库阶段，可在提交前针对服务端重新读取的文件证据复核，不在写事务中访问磁盘。
fn compute(
    conn: &Connection,
    context: &Context,
    work: WorkId,
    rules: Option<&Rules>,
    dict: &Dictionary,
    input: Option<Inspection>,
    originals: &BTreeMap<i64, String>,
) -> Result<Snapshot, DbError> {
    check(conn, context, work)?;
    let mut stmt = conn.prepare_cached(
        "SELECT t.id,t.namespace,t.name,w.source,w.confirmed,w.created_at
      FROM work_tags w JOIN tags t ON t.id=w.tag_id WHERE w.work_id=?1 ORDER BY t.namespace,t.id",
    )?;
    let formal = stmt
        .query_map([work], |r| {
            Ok(Formal {
                id: r.get(0)?,
                namespace: r.get(1)?,
                name: r.get(2)?,
                source: r.get(3)?,
                confirmed: r.get(4)?,
                created_at: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut result = Snapshot {
        context: context.clone(),
        work_id: work.0,
        revision: String::new(),
        formal,
        candidates: Vec::new(),
        counts: BTreeMap::new(),
        remaining: 0,
        mode: policy::load(conn)?.mode,
        automatic: Vec::new(),
        editions: Vec::new(),
        excluded_pending_ids: Vec::new(),
        visible_pending: crate::db::repo::suggestions::for_work(conn, work)?,
        suggestions: Vec::new(),
        inspection: input,
        resolved: Vec::new(),
    };
    if let (Some(rules), Some(inspection)) = (rules, &result.inspection) {
        result.suggestions = suggestions(conn, work)?;
        let history = mapping::HistoryIndex::for_reading(inspection);
        let preview =
            local_metadata::preview_with_history(conn, inspection, rules, dict, &history, false)?;
        result.editions = preview
            .editions
            .iter()
            .map(|e| Edition {
                edition_id: e.edition_id,
                source_revision: originals.get(&e.edition_id).cloned(),
                revision: e.revision.clone(),
                source: e.source.clone(),
                status: e.status.clone(),
                reason: e.reason.clone(),
            })
            .collect();
        let (resolved, mut excluded) = protection::resolve(conn, work, &preview, rules)?;
        result.candidates = group::merge(&preview.tags, &resolved, &mut excluded)?;
        result.excluded_pending_ids = excluded;
        result.resolved = resolved;
        let reliable = !result
            .editions
            .iter()
            .any(|e| matches!(e.status.as_str(), "failed" | "conflict"));
        for item in &result.candidates {
            if reliable && item.state == State::Eligible && !item.single_only {
                if let Some(id) = item.target_id {
                    if policy::can_auto(conn, id, &item.namespace)? {
                        result.automatic.push(item.id.clone());
                    }
                }
            }
            *result.counts.entry(item.namespace.clone()).or_default() += 1;
        }
        result.remaining = result.candidates.len();
    }
    result.revision = digest(&(
        "reading-v2",
        result.mode,
        &result.automatic,
        context,
        work.0,
        rules,
        local_import::options_revision(conn)?,
        tag_aliases::revision(conn)?,
        &result.formal,
        &result.suggestions,
        &result.inspection,
        &result.editions,
        &result.resolved,
        &result.excluded_pending_ids,
    ))?;
    Ok(result)
}
