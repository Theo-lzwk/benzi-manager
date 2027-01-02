//! 在删版本、关系或根之前从同一快照计算来源归属。证据随版本，建议随作品的标签决定。
//! 拆分与另存共用身份重发、旧作业封存和权限清理。调用方负责可信表结构和暂存事务。
use super::{audit, uuid, Choice, Choices, Conflict, Impact, PreviewData, Side, Split};
use crate::{
    db::{registration, repo::jobs::JobKind},
    error::DbError,
    plugins,
};
use rusqlite::{params, Connection};
use std::collections::BTreeSet;

mod archive;
mod ledger;
mod policy;
use crate::db::repo::tags::targets::Targets;
use archive::Archive;

type Result<T> = std::result::Result<T, DbError>;
type Ids = BTreeSet<i64>;
const INVALID: DbError = DbError::Conflict("补标批次、版本或来源归属不明，请先核对原库");
const DIFFERENT: DbError = DbError::Conflict("来源、补标历史或库权限核验失败，请保留原库");

fn encode(value: &impl serde::Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| INVALID)
}

fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(|_| INVALID)
}

fn validate(src: &Connection, copying: bool) -> Result<Archive> {
    let mut stmt = src.prepare("SELECT DISTINCT kind FROM jobs")?;
    for kind in stmt.query_map([], |r| r.get::<_, String>(0))? {
        if JobKind::parse(&kind?).is_none() {
            return Err(DbError::Conflict("发现无法识别的后台任务，请先核对原库"));
        }
    }
    // 已备份的排队作业永远不在另存库里执行。在线拆分须先由用户处理未结束的作业。
    if !copying
        && src
            .prepare(
                "SELECT 1 FROM jobs WHERE state IN ('queued','running')
             UNION ALL SELECT 1 FROM local_batches WHERE state IN ('queued','running','paused')",
            )?
            .exists([])?
    {
        return Err(DbError::Conflict(
            "请先完成或取消后台任务、暂停的补标和待决的索引恢复",
        ));
    }
    let mut stmt = src.prepare("SELECT provider,external_id FROM work_online_refs")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let provider: String = r.get(0)?;
        let id: String = r.get(1)?;
        // 只保留现有适配器定义的站点编号。不把自由文本、网址和可复用的令牌当作编号。
        if plugins::find(&provider).is_none()
            || id.is_empty()
            || !id.bytes().all(|v| v.is_ascii_digit())
        {
            return Err(DbError::Conflict("发现无法安全保留的外部来源编号"));
        }
    }
    ledger::validate(src)?;
    Archive::inspect(src, copying)
}

/// 拆分取一侧的完整根集合，另存取全库。只有当前作品的明确决定才能覆盖共有字段。
struct Destination<'a> {
    uid: &'a str,
    side: Side,
    split: Option<&'a Split>,
    tags: Ids,
    refs: Ids,
}

impl<'a> Destination<'a> {
    fn part(split: &'a Split, side: Side, choices: &Choices) -> Self {
        let mut tags = split.works(side).clone();
        let mut refs = tags.clone();
        for id in &split.shared_works {
            for (field, set) in [("tags", &mut tags), ("refs", &mut refs)] {
                if !choices
                    .get(&format!("work:{id}:{field}"))
                    .is_some_and(|c| c.includes(side))
                {
                    set.remove(id);
                }
            }
        }
        Self {
            uid: if side == Side::Moved {
                &split.new_uid
            } else {
                &split.source_uid
            },
            side,
            split: Some(split),
            tags,
            refs,
        }
    }

    fn whole(uid: &'a str) -> Self {
        Self {
            uid,
            side: Side::Moved,
            split: None,
            tags: Ids::new(),
            refs: Ids::new(),
        }
    }

    fn owns_root(&self, root: i64) -> bool {
        self.split
            .is_none_or(|s| s.roots(self.side).contains(&root))
    }

    fn shares(&self, work: i64) -> bool {
        self.split.is_some_and(|s| s.shared_works.contains(&work))
    }

    fn targets(&self, src: &Connection) -> Result<Targets> {
        Targets::project(src, |work, root| {
            self.owns_root(root) && (self.split.is_none() || self.tags.contains(&work))
        })
    }
}

pub(super) fn preview(src: &Connection, split: &Split, out: &mut PreviewData) -> Result<()> {
    let archive = validate(src, false)?;
    if archive.count() > 0 {
        out.conflicts.push(Conflict {
            key: "history:snapshot".into(),
            label: "已清理对象的补标历史无法确定归属，确认只保留在拆分前的旧快照中".into(),
            count: archive.count(),
            allowed: vec![Choice::AcknowledgeLoss],
        });
    }
    if !archive.detached.is_empty() {
        out.conflicts.push(Conflict {
            key: "history:scope".into(),
            label: "版本已换根，确认旧处理范围只留在旧快照中，来源随当前版本只读保留".into(),
            count: archive.detached.len() as u64,
            allowed: vec![Choice::AcknowledgeLoss],
        });
    }
    out.impacts.extend(archive.impacts("旧快照"));
    let mut stmt = src.prepare(
        "SELECT work_id,count(*) FROM work_online_refs
         WHERE work_id IN (SELECT value FROM json_each(?)) GROUP BY work_id ORDER BY work_id",
    )?;
    let mut rows = stmt.query([encode(&split.shared_works)?])?;
    while let Some(row) = rows.next()? {
        let work: i64 = row.get(0)?;
        out.conflicts.push(Conflict {
            key: format!("work:{work}:refs"),
            label: format!("共享作品 #{work} 的外部来源编号（不保留链接令牌）"),
            count: row.get(1)?,
            allowed: vec![Choice::Retained, Choice::Moved, Choice::Both],
        });
    }
    let mut impact = |label: &str, count: u64, side| {
        if count > 0 {
            out.impacts.push(Impact {
                label: label.into(),
                count,
                side,
            });
        }
    };
    for (label, query) in [
        ("清除旧队列和重试记录", "SELECT count(*) FROM jobs"),
        ("清除远程会话", "SELECT count(*) FROM remote_sessions"),
        ("关闭外部来源、共享、索引副本和自动备份并重置相关配置", "SELECT count(*) FROM settings WHERE key GLOB 'remote.*' OR key GLOB 'backup.*' OR key IN ('plugins.config','online.enabled','library.index_copy','gloss.enabled')"),
        ("清除外部来源的附加信息和链接令牌", "SELECT count(*) FROM work_online_refs WHERE extra_json IS NOT NULL"),
        ("清除注音缓存", "SELECT count(*) FROM gloss_cache"),
        ("重置无法逐作分配的在线词频，仅原库保留手动偏好与对照", "SELECT count(*) FROM online_tags"),
        ("封存部分失败批次，保留已提交的结果，禁止重试", "SELECT count(*) FROM local_batches WHERE state='partial'"),
        ("清除已停止的补标目录队列", "SELECT count(*) FROM local_scopes"),
        ("保留各根的索引副本覆盖保护并移除旧恢复凭据", "SELECT count(*) FROM settings WHERE key GLOB 'index.restore.*'"),
        ("清除旧补标重试凭据", "SELECT count(*) FROM local_items WHERE stamp IS NOT NULL"),
        ("清除批次执行范围中的本次排除词", "SELECT count(*) FROM local_batches WHERE json_array_length(rules,'$.selection.excludedRawTags')>0"),
    ] {
        impact(label, src.query_row(query, [], |r| r.get(0))?, None);
    }
    for side in [Side::Retained, Side::Moved] {
        let count = src.query_row(
            "SELECT count(*) FROM local_evidence WHERE edition IN (SELECT value FROM json_each(?))",
            [encode(split.editions(side))?],
            |r| r.get(0),
        )?;
        impact("按版本保留补标证据（含已失效和撤销）", count, Some(side));
        let ids = encode(split.works(side))?;
        let shared = encode(&split.shared_works)?;
        for (label, query) in [
            (
                "随单侧作品保留待选建议",
                "tag_suggestions WHERE state='pending'",
            ),
            (
                "随单侧作品保留已拒绝的建议",
                "tag_suggestions WHERE state='rejected'",
            ),
            ("随单侧作品保留外部来源编号", "work_online_refs WHERE 1"),
        ] {
            let count = src.query_row(
                &format!(
                    "SELECT count(*) FROM {query} AND work_id IN (SELECT value FROM json_each(?1))
                          AND work_id NOT IN (SELECT value FROM json_each(?2))"
                ),
                params![ids, shared],
                |r| r.get(0),
            )?;
            impact(label, count, Some(side));
        }
    }
    // 先在只读快照检查两类规则快照和统计。共享作品的全部旧增量均受保护，
    // 因此决定未定时也能准确报告不能安全撤回的源条数。
    let whole = Destination::whole(&split.source_uid);
    let ledger = ledger::Ledger::project(src, &whole, &archive)?;
    impact(
        "按作品与版本核对改名或合并后的保护，仅随本作标签、建议和否决保留",
        whole.targets(src)?.count(),
        None,
    );
    impact(
        "手改、来源或版本无法核实及跨根的增量，保留历史并禁止撤销",
        ledger.protected(split),
        None,
    );
    impact(
        "新库重置个人授权，迁入的旧批次只供追溯，不参与学习",
        1,
        Some(Side::Moved),
    );
    policy::Policy::project(
        src,
        &Destination::part(split, Side::Retained, &Choices::new()),
    )?;
    Ok(())
}

fn rewrite(db: &Connection, dest: &Destination<'_>, archive: &Archive) -> Result<()> {
    let ledger = ledger::Ledger::project(db, dest, archive)?;
    let targets = dest.targets(db)?;
    let policy = policy::Policy::project(db, dest)?;
    if let Some(s) = dest.split {
        db.execute(
            "DELETE FROM local_evidence WHERE edition NOT IN (SELECT value FROM json_each(?))",
            [encode(s.editions(dest.side))?],
        )?;
        db.execute(
            "DELETE FROM tag_suggestions WHERE work_id NOT IN (SELECT value FROM json_each(?))",
            [encode(&dest.tags)?],
        )?;
        db.execute(
            "DELETE FROM work_online_refs WHERE work_id NOT IN (SELECT value FROM json_each(?))",
            [encode(&dest.refs)?],
        )?;
    } else {
        db.execute(
            "DELETE FROM local_evidence WHERE NOT EXISTS
                   (SELECT 1 FROM editions d WHERE d.id=local_evidence.edition)",
            [],
        )?;
    }
    db.execute(
        "UPDATE work_online_refs SET extra_json=NULL WHERE extra_json IS NOT NULL",
        [],
    )?;
    policy.write(db, dest)?;
    ledger.write(db)?;
    targets.write(db)?;
    if dest.split.is_none() {
        db.execute("DELETE FROM tag_aliases", [])?;
        if ledger != ledger::Ledger::read(db)? {
            return Err(DIFFERENT);
        }
        policy.check(db, dest)?;
        targets.check(db)?;
    }
    Ok(())
}

pub(super) fn apply(db: &Connection, split: &Split, side: Side, choices: &Choices) -> Result<()> {
    let archive = Archive::inspect(db, false)?;
    if archive.count() > 0 && choices.get("history:snapshot") != Some(&Choice::AcknowledgeLoss) {
        return Err(DbError::Conflict("尚未确认仅在旧快照保留无归属的补标历史"));
    }
    if !archive.detached.is_empty()
        && choices.get("history:scope") != Some(&Choice::AcknowledgeLoss)
    {
        return Err(DbError::Conflict(
            "尚未确认换根版本的补标范围仅在旧快照保留",
        ));
    }
    rewrite(db, &Destination::part(split, side, choices), &archive)
}

pub(super) fn verify(
    src: &Connection,
    db: &Connection,
    split: &Split,
    side: Side,
    choices: &Choices,
) -> Result<()> {
    let dest = Destination::part(split, side, choices);
    for (table, select, key, ids, order) in [
        (
            "local_evidence",
            "*",
            "edition",
            split.editions(side),
            "batch,work,edition,ns,norm",
        ),
        ("tag_suggestions", "*", "work_id", &dest.tags, "id"),
        (
            "work_online_refs",
            "work_id,provider,external_id,NULL,fetched_at",
            "work_id",
            &dest.refs,
            "work_id,provider,external_id",
        ),
    ] {
        let expected = audit::digest(src, &format!("SELECT {select} FROM {table} WHERE {key} IN (SELECT value FROM json_each(?)) ORDER BY {order}"), [encode(ids)?])?;
        if expected != audit::digest(db, &format!("SELECT * FROM {table} ORDER BY {order}"), [])? {
            return Err(DIFFERENT);
        }
    }
    let archive = Archive::inspect(src, false)?;
    if ledger::Ledger::project(src, &dest, &archive)? != ledger::Ledger::read(db)? {
        return Err(DIFFERENT);
    }
    dest.targets(src)?.check(db)?;
    policy::Policy::project(src, &dest)?.check(db, &dest)
}

/// 只列出须明确同意留在原始备份包的历史，完整有效的另存不额外增加确认。
pub(super) fn copy_impacts(src: &Connection) -> Result<Vec<Impact>> {
    let archive = validate(src, true)?;
    let uid = registration::identity(src)?;
    ledger::Ledger::project(src, &Destination::whole(&uid), &archive)?;
    Destination::whole(&uid).targets(src)?;
    Ok(archive.impacts("原始备份包"))
}

pub(super) fn verify_copy_targets(src: &Connection, db: &Connection) -> Result<()> {
    let uid = registration::identity(src)?;
    // 另存的所有批次都归档，独立从只读原包重算，不依赖暂存事务中的派生表。
    Destination::whole(&uid).targets(src)?.check(db)
}

/// 仅用于已校验、未发布、外键暂时关闭的另存快照。调用方仍需重验完整性并清理空闲页。
pub(super) fn reset_copy(db: &Connection, uid: &str) -> Result<()> {
    if db.is_autocommit() || registration::identity(db)? == uid {
        return Err(INVALID);
    }
    let archive = validate(db, true)?;
    rewrite(db, &Destination::whole(uid), &archive)
}
