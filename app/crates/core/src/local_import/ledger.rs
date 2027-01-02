//! 批次证据和实际增量分开记录。保守处理其他来源、人工修改与撤销。
use super::*;
use crate::db::repo::{
    normalize,
    tags::{self, TagNamespace},
};
use local_metadata::Diff;

// 只在显式重导时恢复已撤销的同修订，普通扫描不得重放。
fn record(tx: &Transaction<'_>, batch: i64, p: &Preview, d: &Diff, scan: bool) -> Result<bool> {
    let mut valid = false;
    for e in &p.editions {
        if e.status != "ok" || !d.edition_ids.contains(&e.edition_id) {
            continue;
        }
        // 改名和改分类可能改变规范键，但同修订的已撤销原词不能被自动扫描复活。
        if scan
            && tx
                .prepare_cached(
                    "SELECT coalesce((SELECT active=-1 FROM local_evidence
           WHERE work=?1 AND edition=?2 AND revision=?3 AND raw=?4 ORDER BY batch DESC LIMIT 1),0)",
                )?
                .query_row(
                    params![p.work_id, e.edition_id, e.revision, d.raw_tag],
                    |r| r.get::<_, bool>(0),
                )?
        {
            continue;
        }
        // 旧库的证据仍保护同作品的撤销，不能挡住本库第一次主动导入产生自己的证据。
        let prior: Option<i64> = tx
            .query_row(
                "SELECT CASE WHEN NOT ?6 AND active=1 AND EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
                     THEN 0 ELSE active END
                 FROM local_evidence e WHERE work=?1 AND ns=?2 AND norm=?3 AND edition=?4 AND revision=?5
                 ORDER BY batch DESC LIMIT 1",
                params![p.work_id, d.namespace, d.key, e.edition_id, e.revision, scan],
                |r| r.get(0),
            )
            .optional()?;
        if prior == Some(-1) && scan {
            continue;
        }
        valid = true;
        if prior != Some(1) {
            let (raw_ns, raw_norm) = crate::local_metadata::mapping::key(&d.raw_tag);
            tx.execute(
                "INSERT INTO local_evidence(batch,work,edition,revision,parser,source,gallery,raw,ns,norm,raw_ns,raw_norm)
 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
 ON CONFLICT(batch,work,edition,ns,norm) DO UPDATE SET
 revision=excluded.revision,parser=excluded.parser,source=excluded.source,gallery=excluded.gallery,
 raw=excluded.raw,raw_ns=excluded.raw_ns,raw_norm=excluded.raw_norm,active=1 WHERE local_evidence.active=0",
                params![batch, p.work_id, e.edition_id, e.revision, PARSER, e.source, e.gallery_id, d.raw_tag, d.namespace, d.key, raw_ns, raw_norm],
            )?;
        }
    }
    Ok(valid)
}

fn add(tx: &Transaction<'_>, work: i64, d: &Diff, now: i64) -> Result<Option<i64>> {
    let ns = TagNamespace::parse(&d.namespace).ok_or(INVALID)?;
    if d.action == "pending" {
        let norm = normalize(&d.name);
        return Ok(tx
            .query_row(
                "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at,source_provider)
 VALUES(?1,?2,?3,?4,0.9,'local',?5,?5,'local') ON CONFLICT(work_id,namespace,name_norm) DO NOTHING RETURNING id",
                params![work, ns, d.name, norm.trim(), now],
                |r| r.get(0),
            )
            .optional()?);
    }
    let id = tags::get_or_create(tx, ns, &d.name, now)?;
    // 本地自动采纳是用户授权的分类规则。明细来源独立登记，绝不覆盖其他来源。
    let changed = tx.execute(
        "INSERT INTO work_tags(work_id,tag_id,source,confidence,confirmed,created_at)
 SELECT ?1,?2,'rule',1.0,1,?3 WHERE NOT EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2)
 ON CONFLICT(work_id,tag_id) DO NOTHING",
        params![work, id, now],
    )?;
    Ok((changed == 1).then_some(id.0))
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    batch: i64,
    p: &Preview,
    scan: bool,
    rules: &Rules,
) -> Result<Counts> {
    let mut counts = Counts::summarize(p);
    counts.pending = 0;
    counts.added = 0;
    let now = now_ms();
    for e in &p.editions {
        tx.execute("UPDATE local_evidence SET active=0 WHERE work=?1 AND edition=?2 AND active=1 AND (revision<>?3 OR ?4<>'ok')", params![p.work_id, e.edition_id, e.revision, e.status])?;
    }
    tx.execute(
        "UPDATE local_evidence SET active=0 WHERE work=?1 AND active=1 AND NOT EXISTS
 (SELECT 1 FROM editions WHERE id=edition AND work_id=?1 AND status='ok')",
        [p.work_id],
    )?;
    for d in &p.tags {
        // 空命名空间仅记录看见的原词，不授权写标签或接管其他来源的建议。
        // 同义词必须对应本次未排除的有效项，避免把预览中的未选择项记成历史。
        if d.action == "skipped"
            && (matches!(
                d.reason.as_str(),
                "ambiguous" | "needs_mapping" | "unknown_namespace"
            ) || (d.reason == "synonym"
                && p.tags.iter().any(|other| {
                    other.namespace == d.namespace
                        && other.key == d.key
                        && matches!(
                            other.action.as_str(),
                            "auto" | "pending" | "existing" | "suggested"
                        )
                })))
        {
            let mut observed = d.clone();
            observed.namespace.clear();
            let target = (d.reason == "synonym").then_some((&d.namespace, &d.key));
            observed.key = encode(&(&d.raw_tag, target))?;
            record(tx, batch, p, &observed, scan)?;
            continue;
        }
        if !matches!(
            d.action.as_str(),
            "auto" | "pending" | "existing" | "suggested"
        ) {
            continue;
        }
        // 旧待选/已有不意味着用户授权了本地来源。跳过分类不能在重建时接管旧建议。
        if TagNamespace::parse(&d.namespace).is_none_or(|ns| rules.mode(ns) == Mode::Skip) {
            continue;
        }
        if !record(tx, batch, p, d, scan)? {
            counts.skipped = 1;
            continue;
        }
        if matches!(d.action.as_str(), "existing" | "suggested") {
            // 重试复查已经提交的有效版本，不将本批增量再计入原有项。
            if tx.query_row("SELECT EXISTS(SELECT 1 FROM local_changes WHERE batch=?1 AND work=?2 AND ns=?3 AND norm=?4)", params![batch, p.work_id, d.namespace, d.key], |r| r.get::<_, bool>(0))? {
                counts.existing -= 1;
            }
            continue;
        }
        let Some(target) = add(tx, p.work_id, d, now)? else {
            counts.blocked += 1;
            continue;
        };
        tx.execute("INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES(?1,?2,?3,?4,?5,?6,?7)", params![batch, p.work_id, d.namespace, d.key, d.action, target, now])?;
        if d.action == "auto" {
            counts.added += 1
        } else {
            counts.pending += 1
        }
    }
    if counts.added + counts.pending + counts.existing > 0 {
        counts.skipped = 0;
    }
    Ok(counts)
}

fn calculate(c: &Connection, uid: &str, batch: i64, write: bool) -> Result<Undo> {
    options(c)?.checked(uid)?;
    let state: String = c
        .query_row(
            "SELECT state FROM local_batches WHERE id=?1 AND uid=?2",
            params![batch, uid],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(INVALID)?;
    match state.as_str() {
        "undone" | "partial_undo" => return Ok(Undo::default()),
        "completed" | "partial" | "cancelled" => {}
        _ => return Err(INVALID),
    }
    let mut stmt = c.prepare(
        "SELECT work,kind,target,protected=0
 AND NOT EXISTS(SELECT 1 FROM local_evidence e WHERE e.work=x.work AND e.ns=x.ns AND e.norm=x.norm AND e.active=1 AND e.batch<>x.batch)
 AND CASE kind WHEN 'auto' THEN EXISTS(SELECT 1 FROM work_tags w WHERE w.work_id=x.work AND w.tag_id=x.target AND w.source='rule' AND w.created_at=x.stamp AND NOT EXISTS (SELECT 1 FROM reading_choices WHERE work_id=x.work AND tag_id=x.target))
 ELSE EXISTS(SELECT 1 FROM tag_suggestions s WHERE s.work_id=x.work AND s.id=x.target AND s.origin='local' AND s.state='pending' AND s.updated_at=x.stamp) END
 FROM local_changes x WHERE batch=?1",
    )?;
    let rows = stmt
        .query_map([batch], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut result = Undo::default();
    for (work, kind, id, safe) in rows {
        if !safe {
            result.protected += 1;
            continue;
        }
        result.removable += 1;
        if write {
            // 这里不能调用 tags::remove，撤销不是人工否决。
            let sql = if kind == "auto" {
                "DELETE FROM work_tags WHERE work_id=?1 AND tag_id=?2"
            } else {
                "DELETE FROM tag_suggestions WHERE work_id=?1 AND id=?2"
            };
            c.execute(sql, params![work, id])?;
        }
    }
    // 换根后封存的批次只供查看，不能把它的证据改成已撤销，导致其他批次失去保护。
    // 允许另存后确有可安全撤销增量的普通批次照常处理。
    if write
        && result.removable == 0
        && c.prepare_cached("SELECT 1 FROM local_history WHERE batch=?1")?
            .exists([batch])?
    {
        return Ok(result);
    }
    if write {
        c.execute(
            "UPDATE local_evidence SET active=-1 WHERE batch=?1",
            [batch],
        )?;
        c.execute(
            "UPDATE local_batches SET state=?2 WHERE id=?1",
            params![
                batch,
                if result.protected > 0 {
                    "partial_undo"
                } else {
                    "undone"
                }
            ],
        )?;
    }
    Ok(result)
}

/// 预览或执行撤销。执行时在写事务重算保护项，重复撤销不产生副作用。
pub fn undo(db: &LibraryDb, uid: &str, batch_id: i64, confirm: bool) -> Result<Undo> {
    if !confirm {
        return db.read(|c| calculate(&*c.unchecked_transaction()?, uid, batch_id, false));
    }
    let uid = uid.to_owned();
    db.write(move |tx| calculate(tx, &uid, batch_id, true))
}
