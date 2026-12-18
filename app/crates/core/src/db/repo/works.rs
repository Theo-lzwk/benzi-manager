//! 单本及批量作品操作。

use super::{tags, TagId, WorkId};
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
    let mut stmt = tx.prepare_cached(
        "UPDATE works SET rating=?2,rating_source=CASE WHEN ?2 IS NOT NULL THEN 'manual' END,
         updated_at=?3 WHERE id IN (SELECT value FROM json_each(?1)) RETURNING id",
    )?;
    let rows = stmt.query_map(params![selected.0, rating, now], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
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
