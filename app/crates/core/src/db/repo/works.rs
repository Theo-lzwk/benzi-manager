//! 单本及批量作品操作。

use super::{tags, SeriesId, TagId, WorkId};
use crate::error::DbError;
use rusqlite::{params, Connection, Transaction};

/// 已校验、去重的批量作品 ID，供固定 SQL 通过 json_each 读取。
pub struct WorkSelection(String);

impl WorkSelection {
    /// 校验请求长度为 1 至 50,000，再去重。
    pub fn new(mut ids: Vec<WorkId>) -> Result<Self, DbError> {
        if !(1..=50_000).contains(&ids.len()) {
            return Err(DbError::InvalidArgument("作品 ID 须为 1 至 50,000 个"));
        }
        ids.sort_unstable();
        ids.dedup();
        let ids = ids.into_iter().map(|id| id.0).collect::<Vec<_>>();
        Ok(Self(serde_json::json!(ids).to_string()))
    }

    fn existing(&self, conn: &Connection) -> Result<Vec<WorkId>, DbError> {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM works WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY id",
        )?;
        let rows = stmt.query_map([&self.0], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// 保存作品感想，统一换行并在清空时一并移除笔记时间。
pub fn set_notes(
    tx: &Transaction<'_>,
    id: WorkId,
    notes: Option<&str>,
    now: i64,
) -> Result<(Option<String>, Option<i64>), DbError> {
    let notes = notes
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.replace("\r\n", "\n").replace('\r', "\n"));
    if notes.as_ref().is_some_and(|s| s.chars().count() > 20_000) {
        return Err(DbError::InvalidArgument("感想笔记最多 20,000 字"));
    }
    let updated = notes.as_ref().map(|_| now);
    if tx.execute(
        "UPDATE works SET notes=?2, notes_updated_at=?3, updated_at=?4 WHERE id=?1",
        params![id, notes, updated, now],
    )? == 0
    {
        return Err(DbError::NotFound);
    }
    Ok((notes, updated))
}

/// 在同一写事务中更新手动评分，忽略不存在的作品并返回已更新的 ID。
pub fn set_rating(
    tx: &Transaction<'_>,
    selected: &WorkSelection,
    rating: Option<i64>,
    now: i64,
) -> Result<Vec<WorkId>, DbError> {
    if rating.is_some_and(|n| !(1..=10).contains(&n)) {
        return Err(DbError::InvalidArgument("评分须为 1 至 10 的整数"));
    }
    let mut stmt = tx.prepare_cached(
        "UPDATE works SET rating=?2,rating_source=CASE WHEN ?2 IS NOT NULL THEN 'manual' END,
         updated_at=?3 WHERE id IN (SELECT value FROM json_each(?1)) RETURNING id",
    )?;
    let rows = stmt.query_map(params![selected.0, rating, now], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn series_name(name: &str) -> Result<&str, DbError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(DbError::InvalidArgument("系列名须为 1 至 200 字"));
    }
    Ok(name)
}

fn save_series(
    tx: &Transaction<'_>,
    work_id: WorkId,
    series_id: SeriesId,
    ordinal: Option<f64>,
    now: i64,
) -> Result<(), DbError> {
    tags::set_series(
        tx,
        tags::WorkSeries {
            work_id,
            series_id,
            ordinal,
            source: tags::SeriesSource::Manual,
        },
    )?;
    tx.prepare_cached("UPDATE works SET updated_at=?2 WHERE id=?1")?
        .execute(params![work_id, now])?;
    Ok(())
}

/// 加入系列或修改手动卷号，返回已存储的系列名称。
pub fn set_series(
    tx: &Transaction<'_>,
    work: WorkId,
    name: &str,
    ordinal: Option<f64>,
    now: i64,
) -> Result<(SeriesId, String, Option<f64>), DbError> {
    if !tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)",
        [work],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(DbError::NotFound);
    }
    if ordinal.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(DbError::InvalidArgument("卷号须为正数"));
    }
    let id = tags::get_or_create_series(tx, series_name(name)?, tags::SeriesSource::Manual, now)?;
    save_series(tx, work, id, ordinal, now)?;
    let stored = tx.query_row("SELECT name FROM series WHERE id=?1", [id], |r| r.get(0))?;
    Ok((id, stored, ordinal))
}

/// 按用户选择顺序批量归组，保留手动卷号，忽略失效或重复的作品。
pub fn add_series_batch(
    tx: &Transaction<'_>,
    selected: &WorkSelection,
    ordered_ids: &[WorkId],
    name: &str,
    auto_ordinal: bool,
    now: i64,
) -> Result<(tags::SeriesSummary, Vec<WorkId>), DbError> {
    let name = series_name(name)?;
    let mut remaining = selected
        .existing(tx)?
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let ids = ordered_ids
        .iter()
        .copied()
        .filter(|id| remaining.remove(id))
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Err(DbError::NotFound);
    }
    let id = tags::get_or_create_series(tx, name, tags::SeriesSource::Manual, now)?;
    let mut last: f64 = tx.query_row(
        "SELECT coalesce(max(ordinal),0) FROM work_series WHERE series_id=?1 AND ordinal>0",
        [id],
        |r| r.get(0),
    )?;
    last = last.floor();
    let mut current = tx.prepare_cached(
        "SELECT max(ordinal) FROM work_series
         WHERE series_id=?1 AND work_id=?2 AND source='manual'",
    )?;
    for &work in &ids {
        let mut ordinal: Option<f64> = current.query_row(params![id, work], |r| r.get(0))?;
        if auto_ordinal && ordinal.is_none() {
            let next = last + 1.0;
            if next - last != 1.0 {
                return Err(DbError::InvalidArgument("卷号过大，无法续排"));
            }
            last = next;
            ordinal = Some(last);
        }
        save_series(tx, work, id, ordinal, now)?;
    }
    Ok((tags::series_summary(tx, id)?, ids))
}

/// 批量添加手动标签并返回标签资料及存在的作品 ID。
pub fn add_tag(
    tx: &Transaction<'_>,
    selected: &WorkSelection,
    namespace: tags::TagNamespace,
    name: &str,
    now: i64,
) -> Result<(tags::Tag, Vec<WorkId>), DbError> {
    let ids = selected.existing(tx)?;
    let tag_id = tags::get_or_create(tx, namespace, name, now)?;
    for &id in &ids {
        tags::add_manual(tx, id, tag_id, now)?;
    }
    Ok((tags::get(tx, tag_id)?, ids))
}

/// 已有标签单项、批量共用。同一事务核对原候选和全部去重作品，不允许部分成功或补建。
pub fn add_existing_tag(
    tx: &Transaction<'_>,
    selected: &WorkSelection,
    choice: &tags::selection::Choice,
    dict: &crate::online::Dictionary,
    now: i64,
) -> Result<(tags::Tag, Vec<WorkId>), DbError> {
    let target = choice.verify(tx, dict)?;
    let ids = selected.existing(tx)?;
    let expected: usize =
        tx.query_row("SELECT json_array_length(?1)", [&selected.0], |r| r.get(0))?;
    if ids.len() != expected {
        return Err(DbError::Conflict("选择中有作品已不存在，请重新选择作品"));
    }
    for &id in &ids {
        tags::add_manual(tx, id, target.id, now)?;
    }
    Ok((tags::get(tx, target.id)?, ids))
}

/// 批量移除标签，复用单本的否决规则并返回删掉了关联的作品 ID。
pub fn remove_tag(
    tx: &Transaction<'_>,
    selected: &WorkSelection,
    tag_id: TagId,
    now: i64,
) -> Result<Vec<WorkId>, DbError> {
    let mut changed = Vec::new();
    for id in selected.existing(tx)? {
        if tags::remove(tx, id, tag_id, now)? {
            changed.push(id);
        }
    }
    Ok(changed)
}

/// 统计指定作品集合内的标签，按计数降序及标签 ID 升序返回。
pub fn tag_counts(
    conn: &Connection,
    selected: &WorkSelection,
) -> Result<Vec<tags::TagCount>, DbError> {
    let mut stmt = conn.prepare_cached(
        "WITH counts AS (
             SELECT tag_id,count(*) AS count FROM work_tags
             WHERE work_id IN (SELECT value FROM json_each(?1)) GROUP BY tag_id
         )
         SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id),c.count
         FROM counts c JOIN tags t ON t.id=c.tag_id ORDER BY c.count DESC,t.id",
    )?;
    let rows = stmt.query_map([&selected.0], |row| {
        Ok(tags::TagCount {
            tag: tags::tag_from_row(row)?,
            count: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_manual_batch_order_and_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::LibraryDb::open(dir.path()).unwrap();
        db.write(check_series).unwrap();
    }

    #[test]
    fn series_batch_rejects_unrepresentable_next_ordinal() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::LibraryDb::open(dir.path()).unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES(1,'a','a',1,1),(2,'b','b',1,1);",
            )?;
            set_series(tx, WorkId(1), "测试系列", Some(9_007_199_254_740_994.0), 2)?;
            Ok(())
        })
        .unwrap();
        assert!(matches!(
            db.write(|tx| {
                let ids = [WorkId(2)];
                add_series_batch(
                    tx,
                    &WorkSelection::new(ids.to_vec())?,
                    &ids,
                    "测试系列",
                    true,
                    3,
                )
            }),
            Err(DbError::InvalidArgument(_))
        ));
        let series = db.read(|conn| tags::list_series(conn, None, 20)).unwrap();
        assert_eq!(series[0].work_count, 1);
    }

    fn check_series(tx: &Transaction<'_>) -> Result<(), DbError> {
        for i in 1..=4 {
            tx.execute(
                "INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES(?1,'a','a',1,1)",
                [i],
            )?;
        }
        assert!(matches!(
            set_series(tx, WorkId(9), "X", None, 2),
            Err(DbError::NotFound)
        ));
        for name in ["  ", &"长".repeat(201)] {
            assert!(set_series(tx, WorkId(1), name, None, 2).is_err());
        }
        let (id, name, _) = set_series(tx, WorkId(2), "  Alpha ", Some(2.5), 2)?;
        assert_eq!(name, "Alpha");
        set_series(tx, WorkId(1), "Beta", None, 2)?;
        let (same, stored, _) = set_series(tx, WorkId(2), "alpha", Some(2.5), 2)?;
        assert_eq!((same, stored), (id, name));
        assert!(set_series(tx, WorkId(2), "Alpha", Some(-1.0), 2).is_err());
        let order = [3, 2, 3, 9, 1].map(WorkId);
        let selected = WorkSelection::new(order.to_vec())?;
        let (summary, ids) = add_series_batch(tx, &selected, &order, "alpha", true, 3)?;
        assert_eq!(ids, [3, 2, 1].map(WorkId));
        assert_eq!(summary.work_count, 3);
        assert!(tags::rename_series(tx, id, " ").is_err());
        assert!(tags::rename_series(tx, id, &"字".repeat(129)).is_err());
        assert!(matches!(
            tags::rename_series(tx, id, " beta "),
            Err(DbError::Conflict(_))
        ));
        assert_eq!(
            tags::rename_series(tx, id, " 新名 ")?,
            [2, 3, 1].map(WorkId)
        );
        assert_eq!(tags::list_series(tx, Some("新名"), 20)?[0].name, "新名");
        tags::rename_series(tx, id, "Alpha")?;
        assert_eq!(tags::list_series(tx, None, 0)?, [summary]);
        assert_eq!(tags::list_series(tx, Some(" PH "), 20)?[0].id, id);
        assert!(!tags::set_series(
            tx,
            tags::WorkSeries {
                work_id: WorkId(3),
                series_id: id,
                ordinal: Some(8.0),
                source: tags::SeriesSource::Folder
            }
        )?);
        let all = [1, 2, 3, 4].map(WorkId);
        add_series_batch(
            tx,
            &WorkSelection::new(all.to_vec())?,
            &all,
            "Alpha",
            false,
            4,
        )?;
        for (work, expected) in all.into_iter().zip([Some(4.0), Some(2.5), Some(3.0), None]) {
            let value: Option<f64> = tx.query_row(
                "SELECT ordinal FROM work_series JOIN works ON works.id=work_id
                 WHERE work_id=?1 AND series_id=?2 AND source='manual' AND updated_at=4",
                params![work, id],
                |r| r.get(0),
            )?;
            assert_eq!(value, expected);
            assert!(tags::remove_series(tx, work, id)?);
        }
        assert!(!tags::remove_series(tx, WorkId(1), id)?);
        assert!(tags::list_series(tx, Some("alpha"), 20)?.is_empty());
        Ok(())
    }

    #[test]
    fn notes_round_trip_and_limits() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::LibraryDb::open(dir.path()).unwrap();
        db.write(check_notes).unwrap();
    }

    fn check_notes(tx: &Transaction<'_>) -> Result<(), DbError> {
        tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,1);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'a','a',1);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'a','a',1,1);
                 INSERT INTO editions(id,work_id,root_id,rel_path,name,format,
                    size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
                 VALUES(1,1,1,'a','a','folder',1,1,1,'ok',1,1,1);",
            )?;
        let id = WorkId(1);
        let saved = set_notes(tx, id, Some(" 甲\r\n乙\r丙 "), 2)?;
        assert_eq!(saved, (Some(" 甲\n乙\n丙 ".into()), Some(2)));
        let detail = crate::query::work_detail(tx, id)?;
        assert_eq!((detail.notes, detail.notes_updated_at), saved);
        let full = "🌱".repeat(20_000);
        assert_eq!(
            set_notes(tx, id, Some(&full), 3)?,
            (Some(full.clone()), Some(3))
        );
        assert!(matches!(
            set_notes(tx, id, Some(&(full.clone() + "字")), 4),
            Err(DbError::InvalidArgument("感想笔记最多 20,000 字"))
        ));
        let detail = crate::query::work_detail(tx, id)?;
        assert_eq!(
            (detail.notes, detail.notes_updated_at),
            (Some(full), Some(3))
        );
        assert_eq!(set_notes(tx, id, Some(" \r\n　"), 5)?, (None, None));
        let detail = crate::query::work_detail(tx, id)?;
        assert_eq!((detail.notes, detail.notes_updated_at), (None, None));
        assert_eq!(set_notes(tx, id, None, 6)?, (None, None));
        assert_eq!(
            tx.query_row("SELECT updated_at FROM works WHERE id=1", [], |r| r
                .get::<_, i64>(0))?,
            6
        );
        assert!(matches!(
            set_notes(tx, WorkId(99), None, 7),
            Err(DbError::NotFound)
        ));
        Ok(())
    }
}
