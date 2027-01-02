//! 展示信息只在预览的只读事务中取得，绝不写回确认对象或操作日志。
use benzi_core::{
    db::partition::{Choice, Impact, PreviewDetails, Projection, Side},
    error::DbError,
};
use benzi_ipc::{
    PartitionChoice, PartitionConflict, PartitionCounts, PartitionImpact, PartitionMode,
    PartitionPreview,
};
use rusqlite::Connection;

pub(super) fn impacts(items: &[Impact]) -> Vec<PartitionImpact> {
    items
        .iter()
        .map(|v| PartitionImpact {
            side: v.side.map(|s| {
                match s {
                    Side::Retained => "retained",
                    Side::Moved => "moved",
                }
                .into()
            }),
            label: v.label.clone(),
            count: v.count.to_string(),
        })
        .collect()
}

fn projection(db: &Connection, p: &Projection) -> Result<PartitionCounts, DbError> {
    let mut names = db.prepare_cached("SELECT display_name FROM roots WHERE id=?")?;
    Ok(PartitionCounts {
        roots: p
            .roots
            .iter()
            .map(|id| names.query_row([id], |r| r.get(0)))
            .collect::<rusqlite::Result<_>>()?,
        works: p.works.to_string(),
        editions: p.editions.to_string(),
        missing: Some(p.missing.to_string()),
        unreadable: Some(p.unreadable.to_string()),
        progress: Some(p.progress.to_string()),
        reading_sessions: Some(p.reading_sessions.to_string()),
        edition_favorites: Some(p.edition_favorites.to_string()),
        page_marks: Some(p.page_marks.to_string()),
    })
}

fn subject(db: &Connection, key: &str) -> Result<String, DbError> {
    let invalid = DbError::Conflict("无法核对待确认对象，请重新预览");
    let fields = key.split(':').collect::<Vec<_>>();
    let (query, id) = match fields.as_slice() {
        ["work", id, "split" | "refs" | "favorites" | "rating" | "notes" | "acquired" | "tags"] => {
            ("SELECT title FROM works WHERE id=?", id)
        }
        ["series", id] => ("SELECT name FROM series WHERE id=?", id),
        ["collection", id] => ("SELECT name FROM smart_collections WHERE id=?", id),
        ["signature", id] => (
            "SELECT group_concat(title,'、') FROM (
            SELECT DISTINCT w.title FROM works w JOIN editions e ON w.id=e.work_id WHERE e.id IN (
                SELECT sample_edition_id FROM ad_signatures WHERE id=?1
                UNION SELECT edition_id FROM page_marks WHERE signature_id=?1
            ) ORDER BY w.title LIMIT 4)",
            id,
        ),
        ["duplicates", kind, n] => {
            // 组序号覆盖全部记录。原始键可能含指纹，不能直接用于展示。
            let offset = n.parse::<i64>().ok().filter(|n| *n > 0).ok_or(invalid)? - 1;
            let mut stmt=db.prepare_cached("WITH g AS (
              SELECT kind,members FROM duplicate_ignores ORDER BY kind,key LIMIT 1 OFFSET ?1
            ) SELECT w.title,r.display_name,e.format FROM g,json_each(g.members) m
              JOIN editions e ON e.id=m.value JOIN works w ON w.id=e.work_id JOIN roots r ON r.id=e.root_id
              WHERE g.kind=?2 ORDER BY e.id LIMIT 4")?;
            let examples = stmt
                .query_map((offset, kind), |row| {
                    Ok(format!(
                        "{}（{} · {}）",
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            return Ok(if examples.is_empty() {
                "原重复组成员已不存在，记录只留在快照".into()
            } else {
                examples.join("、")
            });
        }
        ["history", "snapshot"] => return Ok("已删除对象的历史只留在原始快照".into()),
        ["history", "scope"] => {
            return Ok("版本跨根重联后封存原批次范围，可核验的证据仍随版本保留".into())
        }
        _ => return Err(invalid),
    };
    let id = id.parse::<i64>().map_err(|_| invalid)?;
    Ok(db.prepare_cached(query)?.query_row([id], |r| r.get(0))?)
}

pub(super) fn split(db: &Connection, d: &PreviewDetails) -> Result<PartitionPreview, DbError> {
    let conflicts = d
        .conflicts
        .iter()
        .map(|c| {
            let allowed = c
                .allowed
                .iter()
                .map(|choice| match choice {
                    Choice::Retained => PartitionChoice::Retained,
                    Choice::Moved => PartitionChoice::Moved,
                    Choice::Both => PartitionChoice::Both,
                    Choice::AcknowledgeLoss => PartitionChoice::AcknowledgeLoss,
                })
                .collect();
            Ok(PartitionConflict {
                key: c.key.clone(),
                label: c.label.clone(),
                subject: subject(db, &c.key)?,
                count: c.count.to_string(),
                allowed,
            })
        })
        .collect::<Result<_, DbError>>()?;
    Ok(PartitionPreview {
        token: String::new(),
        mode: PartitionMode::Split,
        name: None,
        target_uid: Some(d.source.uid.clone()),
        original_uid: Some(d.source.uid.clone()),
        original_version: None,
        required_bytes: d.required_bytes.to_string(),
        retained: Some(projection(db, &d.retained)?),
        moved: Some(projection(db, &d.moved)?),
        conflicts,
        impacts: impacts(&d.impacts),
    })
}
