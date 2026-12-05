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
