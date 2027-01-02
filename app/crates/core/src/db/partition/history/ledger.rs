//! 同一作品拆成两份时，旧批次的增量不再有唯一的撤销归属。
//! 必须在裁剪证据前固化保护，不能由删完另一侧证据后的撤销查询反推。
use super::*;
use crate::{
    db::repo::{suggestions::comparison_key, tags::TagNamespace},
    local_import::{Counts, Selection},
    local_metadata::Rules,
    scan::valid_relative,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) fn validate(src: &Connection) -> Result<()> {
    if src.prepare(
        "SELECT 1 FROM local_batches b WHERE b.uid<>(SELECT uid FROM local_options WHERE singleton=1)
          OR b.id<=0 OR b.root_id<=0 OR b.revision<=0 OR b.scope NOT IN ('full','sample','scan')
          OR b.state NOT IN ('queued','running','paused','partial','completed','cancelled','undone','partial_undo')
          OR b.total<>(SELECT count(*) FROM local_items i WHERE i.batch=b.id)
         UNION ALL SELECT 1 FROM local_items i
          WHERE i.state NOT IN ('queued','failed','done','cancelled') OR i.attempts<0
         UNION ALL SELECT 1 FROM local_evidence e LEFT JOIN editions d ON d.id=e.edition
          LEFT JOIN roots r ON r.id=d.root_id
          WHERE (d.id IS NOT NULL AND (d.work_id<>e.work OR r.id IS NULL OR r.id<=0))
          OR e.active NOT IN (-1,0,1)
         UNION ALL SELECT 1 FROM local_changes x JOIN tag_suggestions s ON s.id=x.target
          WHERE x.kind='pending' AND s.work_id<>x.work
         UNION ALL SELECT 1 FROM local_changes WHERE kind NOT IN ('auto','pending')
          OR protected NOT IN (0,1) OR target<0 OR (target=0 AND protected=0)
          OR (kind='pending' AND target>coalesce((SELECT seq FROM sqlite_sequence WHERE name='tag_suggestions'),0))",
    )?.exists([])? {
        return Err(INVALID);
    }
    let mut stmt = src.prepare("SELECT raw,ns,norm FROM local_evidence")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let ns: String = row.get(1)?;
        let norm: String = row.get(2)?;
        if ns.is_empty() {
            // 空命名空间既可以是纯观察，也可能记录一个同义词的实际目标。
            let (raw, target): (String, Option<(TagNamespace, String)>) = decode(&norm)?;
            if raw != row.get::<_, String>(0)? || target.is_some_and(|(_, k)| k.is_empty()) {
                return Err(INVALID);
            }
        } else if TagNamespace::parse(&ns).is_none() || norm.is_empty() {
            return Err(INVALID);
        }
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Snapshot {
    Scoped { rules: Rules, selection: Selection },
    Rules(Rules),
}

#[derive(PartialEq)]
struct Batch {
    uid: String,
    revision: i64,
    rules: String,
    root: Option<i64>,
    scope: String,
    state: String,
    created: i64,
    total: i64,
    counts: String,
    job: Option<i64>,
    history: bool,
}

#[derive(PartialEq)]
struct Item {
    state: String,
    stamp: Option<String>,
    counts: Option<String>,
    reason: Option<String>,
    attempts: i64,
}

#[derive(PartialEq)]
struct Change {
    batch: i64,
    work: i64,
    ns: String,
    norm: String,
    kind: String,
    target: i64,
    stamp: i64,
    protected: bool,
}

#[derive(PartialEq)]
pub(super) struct Ledger {
    batches: BTreeMap<i64, Batch>,
    items: BTreeMap<(i64, i64), Item>,
    changes: Vec<Change>,
}

impl Ledger {
    pub(super) fn read(db: &Connection) -> Result<Self> {
        let batches = db.prepare(
            "SELECT b.id,uid,revision,rules,root_id,scope,state,created_at,total,counts,job_id,h.batch IS NOT NULL
             FROM local_batches b LEFT JOIN local_history h ON h.batch=b.id",
        )?.query_map([], |r| Ok((r.get(0)?, Batch {
            uid:r.get(1)?, revision:r.get(2)?, rules:r.get(3)?, root:r.get(4)?, scope:r.get(5)?,
            state:r.get(6)?, created:r.get(7)?, total:r.get(8)?, counts:r.get(9)?, job:r.get(10)?, history:r.get(11)?,
        })))?.collect::<rusqlite::Result<_>>()?;
        let items = db
            .prepare("SELECT batch,work,state,stamp,counts,reason,attempts FROM local_items")?
            .query_map([], |r| {
                Ok((
                    (r.get(0)?, r.get(1)?),
                    Item {
                        state: r.get(2)?,
                        stamp: r.get(3)?,
                        counts: r.get(4)?,
                        reason: r.get(5)?,
                        attempts: r.get(6)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let changes = db.prepare(
            "SELECT batch,work,ns,norm,kind,target,stamp,protected FROM local_changes ORDER BY batch,work,ns,norm",
        )?.query_map([], |r| Ok(Change {
            batch:r.get(0)?, work:r.get(1)?, ns:r.get(2)?, norm:r.get(3)?, kind:r.get(4)?,
            target:r.get(5)?, stamp:r.get(6)?, protected:r.get(7)?,
        }))?.collect::<rusqlite::Result<_>>()?;
        Ok(Self {
            batches,
            items,
            changes,
        })
    }

    pub(super) fn protected(&self, split: &Split) -> u64 {
        self.changes
            .iter()
            .filter(|c| c.protected || split.shared_works.contains(&c.work))
            .count() as u64
    }

    pub(super) fn project(
        src: &Connection,
        dest: &Destination<'_>,
        archive: &Archive,
    ) -> Result<Self> {
        let mut plan = Self::read(src)?;
        let work_limit: i64 = src.query_row(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='works'),0)",
            [],
            |r| r.get(0),
        )?;
        plan.items.retain(|&(batch, work), _| {
            plan.batches
                .get(&batch)
                .is_some_and(|b| archive.owns_item((batch, work), b.root, dest))
                && dest
                    .split
                    .is_none_or(|s| s.works(dest.side).contains(&work))
        });
        let mut totals = BTreeMap::<(i64, i64), (i64, i64)>::new();
        let mut kept = Vec::new();
        for mut c in plan.changes {
            let key = (c.batch, c.work);
            if !plan.items.contains_key(&key) {
                continue;
            }
            let batch = plan.batches.get(&c.batch).ok_or(INVALID)?;
            let detached = archive.detached.contains(&c.batch);
            c.protected |= detached || archive.protects(c.work, &c.ns, &c.norm);
            // 一部作品的版本可能只迁了一部分。作废的旧范围不能令某侧带走只属于
            // 另一侧的规范键，须再按该键的版本证据与人工归属裁剪。
            if c.project(src, dest, batch.root.is_some() && !detached)? {
                let counts = totals.entry(key).or_default();
                if c.kind == "auto" {
                    counts.0 += 1;
                } else {
                    counts.1 += 1;
                }
                kept.push(c);
            }
        }
        plan.changes = kept;
        let mut remove = Vec::new();
        for (&id, b) in &mut plan.batches {
            let mut snapshot: Snapshot = decode(&b.rules)?;
            let mut allowed = None;
            if let Snapshot::Scoped { selection: s, .. } = &mut snapshot {
                if s.library_uid != b.uid
                    || s.root_id != b.root
                    || s.work_ids.first().is_some_and(|v| *v <= 0)
                    || s.work_ids.last().is_some_and(|v| *v > work_limit)
                    || (s.root_id.is_some() && !s.work_ids.is_empty())
                    || s.directory
                        .as_deref()
                        .is_some_and(|d| s.root_id.is_none() || !valid_relative(d))
                    || (s.directory.is_none() && !s.recursive)
                {
                    return Err(INVALID);
                }
                s.library_uid = dest.uid.into();
                s.excluded_raw_tags.clear();
                if !s.work_ids.is_empty() {
                    s.work_ids
                        .retain(|work| plan.items.contains_key(&(id, *work)));
                    allowed = Some(&s.work_ids);
                }
            }
            let detached = archive.detached.contains(&id);
            if archive.batches.contains(&id)
                || (!detached && b.root.is_some_and(|r| !dest.owns_root(r)))
            {
                remove.push(id);
                continue;
            }
            let mut count = 0;
            let mut sum = Counts::default();
            for (&key, item) in plan.items.range_mut((id, i64::MIN)..=(id, i64::MAX)) {
                let (_, work) = key;
                if allowed.is_some_and(|ids| !ids.contains(&work)) {
                    return Err(INVALID);
                }
                count += 1;
                item.stamp = None;
                // 旧原因只应为宿主生成的状态码。未知自由文本不带入两侧的备份。
                if item.reason.as_ref().is_some_and(|v| {
                    v.len() > 64
                        || !v
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
                }) {
                    item.reason = None;
                }
                if item.state == "queued" {
                    item.state = "cancelled".into();
                }
                let mut counts: Counts = item
                    .counts
                    .as_deref()
                    .map(decode)
                    .transpose()?
                    .unwrap_or_default();
                if (b.root.is_none() && dest.shares(work)) || archive.affected.contains(&key) {
                    // 跨根或版本被清理后，旧聚合值不再可信，仅计本侧可追溯的版本。
                    let mut stmt = src.prepare_cached(
                        "SELECT DISTINCT d.root_id,e.edition FROM local_evidence e JOIN editions d ON d.id=e.edition
                         WHERE e.batch=?1 AND e.work=?2",
                    )?;
                    let mut rows = stmt.query(params![id, work])?;
                    let mut valid = 0;
                    while let Some(r) = rows.next()? {
                        if dest.owns_root(r.get(0)?) {
                            valid += 1;
                        }
                    }
                    counts = Counts {
                        checked: i64::from(counts.checked > 0),
                        valid,
                        failed: i64::from(item.state == "failed"),
                        ..Counts::default()
                    };
                    item.reason = None;
                }
                (counts.added, counts.pending) = totals.get(&key).copied().unwrap_or_default();
                // 统计来自每部作品，拒绝负数和异常大值，避免聚合溢出。
                if [
                    counts.checked,
                    counts.valid,
                    counts.added,
                    counts.pending,
                    counts.conflicts,
                    counts.skipped,
                    counts.failed,
                    counts.existing,
                    counts.blocked,
                ]
                .iter()
                .any(|v| !(0..=i32::MAX as i64).contains(v))
                {
                    return Err(INVALID);
                }
                item.counts = Some(encode(&counts)?);
                sum.add(&counts);
            }
            if count == 0
                && (b.total != 0
                    || (b.root.is_none() && dest.split.is_some() && dest.side == Side::Moved))
            {
                remove.push(id);
                continue;
            }
            b.total = count;
            b.counts = encode(&sum)?;
            b.job = None;
            b.uid = dest.uid.into();
            b.history |= dest.side == Side::Moved || detached;
            if detached {
                // 原目录已失效，保留本侧确有依据的作品清单。禁止用空选择代替根范围，
                // 下次拆分仍按非空清单裁剪，local_history 永久阻断授权、学习和重放。
                let work_ids: Ids = plan
                    .items
                    .range((id, i64::MIN)..=(id, i64::MAX))
                    .map(|(&(_, work), _)| work)
                    .collect();
                if work_ids.is_empty() {
                    return Err(INVALID);
                }
                let rules = match snapshot {
                    Snapshot::Scoped { rules, .. } | Snapshot::Rules(rules) => rules,
                };
                b.root = None;
                snapshot = Snapshot::Scoped {
                    rules,
                    selection: Selection {
                        library_uid: b.uid.clone(),
                        recursive: true,
                        work_ids,
                        ..Selection::default()
                    },
                };
            }
            b.rules = encode(&snapshot)?;
            if matches!(
                b.state.as_str(),
                "partial" | "queued" | "running" | "paused"
            ) {
                b.state = "cancelled".into();
            }
        }
        for id in remove {
            plan.batches.remove(&id);
        }
        Ok(plan)
    }

    pub(super) fn write(&self, db: &Connection) -> Result<()> {
        // 外键只在这个未发布副本的事务内关闭；保留原来的 INTEGER 编号和自增高水位。
        db.execute_batch(
            "DELETE FROM local_history; DELETE FROM local_scopes; DELETE FROM local_changes;
             DELETE FROM local_items; DELETE FROM local_batches;",
        )?;
        let mut batch = db.prepare(
            "INSERT INTO local_batches(id,uid,revision,rules,root_id,scope,state,created_at,total,counts,job_id)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL)",
        )?;
        let mut history = db.prepare("INSERT INTO local_history(batch) VALUES(?1)")?;
        for (id, b) in &self.batches {
            batch.execute(params![
                id, b.uid, b.revision, b.rules, b.root, b.scope, b.state, b.created, b.total,
                b.counts
            ])?;
            if b.history {
                history.execute([id])?;
            }
        }
        let mut item = db.prepare(
            "INSERT INTO local_items(batch,work,state,stamp,counts,reason,attempts) VALUES(?1,?2,?3,NULL,?4,?5,?6)",
        )?;
        for ((id, work), i) in &self.items {
            item.execute(params![id, work, i.state, i.counts, i.reason, i.attempts])?;
        }
        let mut change = db.prepare(
            "INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp,protected) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
        )?;
        for c in &self.changes {
            change.execute(params![
                c.batch,
                c.work,
                c.ns,
                c.norm,
                c.kind,
                c.target,
                c.stamp,
                c.protected
            ])?;
        }
        Ok(())
    }
}

impl Change {
    fn project(&mut self, src: &Connection, dest: &Destination<'_>, scoped: bool) -> Result<bool> {
        let mut query = src.prepare_cached(
            "SELECT t.namespace,t.name,w.source='rule' AND w.created_at=?3,w.work_id
             FROM work_tags w JOIN tags t ON w.tag_id=t.id WHERE ?4='auto' AND w.work_id=?1 AND t.id=?2
             UNION ALL SELECT namespace,name,origin='local' AND state='pending' AND updated_at=?3,work_id
             FROM tag_suggestions WHERE ?4='pending' AND id=?2",
        )?;
        let mut rows = query.query(params![self.work, self.target, self.stamp, self.kind])?;
        let mut live = false;
        if let Some(row) = rows.next()? {
            if row.get::<_, i64>(3)? != self.work {
                return Err(INVALID);
            }
            let ns: TagNamespace = row.get(0)?;
            live = self.ns == ns.as_str()
                && self.norm == comparison_key(ns, &row.get::<_, String>(1)?);
            self.protected |= !row.get::<_, bool>(2)?;
        }
        let mut evidence = src.prepare_cached(
            "SELECT d.root_id,e.active=1 AND e.parser=1 AND e.revision<>'' AND d.status='ok' AND r.enabled=1
             FROM local_evidence e JOIN editions d ON d.id=e.edition JOIN roots r ON r.id=d.root_id
             WHERE e.batch=?1 AND e.work=?2 AND e.ns=?3 AND e.norm=?4",
        )?;
        let mut rows = evidence.query(params![self.batch, self.work, self.ns, self.norm])?;
        let (mut any, mut here, mut valid) = (false, false, false);
        while let Some(row) = rows.next()? {
            any = true;
            if dest.owns_root(row.get(0)?) {
                here = true;
                valid |= row.get::<_, bool>(1)?;
            }
        }
        let shared = dest.shares(self.work);
        let owns_target = live && (!shared || dest.tags.contains(&self.work));
        if shared && !scoped && !here && !owns_target && (any || live || dest.side == Side::Moved) {
            return Ok(false);
        }
        // 人工改名、合并、接受或删除后的旧 ID 可能已被复用。0 表示只保存历史规范键，不再指向实体。
        if !owns_target {
            self.target = 0;
        }
        self.protected |= shared || !owns_target || !valid;
        Ok(true)
    }
}
