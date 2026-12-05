//! 标签、手工否决和作品的系列归属。

use super::{normalize, text_enum, SeriesId, TagId, WorkId};
use crate::{error::DbError, query::search_fold};
use rusqlite::{params, Connection, Transaction};

text_enum! {
    /// S002 定义的标签命名空间。
    TagNamespace {
        Author => "author", Circle => "circle", Ip => "ip", Character => "character",
        Content => "content", Language => "language", Group => "group", Attribute => "attribute",
        Source => "source", Type => "type", Personal => "personal",
    }
}

text_enum! {
    /// 标签关联来源。
    TagSource { Manual => "manual", Plugin => "plugin", Rule => "rule", Folder => "folder", Filename => "filename" }
}

impl TagSource {
    fn priority(self) -> u8 {
        match self {
            Self::Manual => 5,
            Self::Plugin => 4,
            Self::Rule => 3,
            Self::Folder => 2,
            Self::Filename => 1,
        }
    }
}

/// 卡片展示的标签及关联来源。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagChip {
    pub id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub source: TagSource,
}

/// 标签资料与对应作品数。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tag {
    pub id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub work_count: i64,
}

/// 标签及指定作品集合内的计数。标签资料仍带全库计数。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagCount {
    pub tag: Tag,
    pub count: u64,
}

/// 读取一个标签及其全库作品数。
pub fn get(conn: &Connection, id: TagId) -> Result<Tag, DbError> {
    Ok(conn
        .prepare_cached(
            "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id)
         FROM tags t WHERE t.id=?1",
        )?
        .query_row([id], tag_from_row)?)
}

pub(crate) fn tag_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get(0)?,
        namespace: row.get(1)?,
        name: row.get(2)?,
        work_count: row.get(3)?,
    })
}

/// 在写事务中按命名空间和归一化名称取得或创建标签，保留第一次存入的显示名。
pub fn get_or_create(
    tx: &Transaction<'_>,
    namespace: TagNamespace,
    name: &str,
    now: i64,
) -> Result<TagId, DbError> {
    let normalized = normalize(name);
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(DbError::InvalidArgument("标签名不能为空"));
    }
    tx.prepare_cached(
        "INSERT INTO tags(namespace,name,name_norm,search_key,created_at) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(namespace,name_norm) DO NOTHING",
    )?
    .execute(params![namespace, name, normalized, search_fold(name), now])?;
    Ok(tx
        .prepare_cached("SELECT id FROM tags WHERE namespace=?1 AND name_norm=?2")?
        .query_row(params![namespace, normalized], |r| r.get(0))?)
}

/// 标签和作品之间的关联。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkTag {
    pub work_id: WorkId,
    pub tag_id: TagId,
    pub source: TagSource,
    pub confidence: f64,
    pub confirmed: bool,
    pub created_at: i64,
}

/// 在写事务中添加标签关联。自动来源遵守否决且不会覆盖更高优先级来源。
/// 手动添加解除否决。若实际写入关联则返回 true。
pub fn add(tx: &Transaction<'_>, tag: WorkTag) -> Result<bool, DbError> {
    if !(0.0..=1.0).contains(&tag.confidence) {
        return Err(DbError::InvalidArgument("标签置信度须为 0 至 1"));
    }
    if tag.source == TagSource::Manual {
        tx.prepare_cached("DELETE FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2")?
            .execute(params![tag.work_id, tag.tag_id])?;
    }
    Ok(tx
        .prepare_cached(
            "INSERT INTO work_tags(work_id,tag_id,source,confidence,confirmed,created_at)
         SELECT ?1,?2,?3,?4,?5,?6 WHERE NOT EXISTS
            (SELECT 1 FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2)
         ON CONFLICT(work_id,tag_id) DO UPDATE SET source=excluded.source,
            confidence=excluded.confidence,confirmed=excluded.confirmed
         WHERE ?7 >= CASE work_tags.source
            WHEN 'manual' THEN 5 WHEN 'plugin' THEN 4 WHEN 'rule' THEN 3
            WHEN 'folder' THEN 2 WHEN 'filename' THEN 1 END",
        )?
        .execute(params![
            tag.work_id,
            tag.tag_id,
            tag.source,
            tag.confidence,
            tag.confirmed,
            tag.created_at,
            tag.source.priority()
        ])?
        != 0)
}

/// 添加一条已确认的手动标签关联并解除否决。
pub fn add_manual(
    tx: &Transaction<'_>,
    work_id: WorkId,
    tag_id: TagId,
    now: i64,
) -> Result<(), DbError> {
    add(
        tx,
        WorkTag {
            work_id,
            tag_id,
            source: TagSource::Manual,
            confidence: 1.0,
            confirmed: true,
            created_at: now,
        },
    )?;
    Ok(())
}

/// 在写事务中手动删除标签关联，对被移除的自动来源记录否决。
pub fn remove(tx: &Transaction<'_>, work: WorkId, tag: TagId, now: i64) -> Result<bool, DbError> {
    tx.prepare_cached(
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at)
         SELECT work_id,tag_id,?3 FROM work_tags WHERE work_id=?1 AND tag_id=?2 AND source<>'manual'
         ON CONFLICT(work_id,tag_id) DO NOTHING",
    )?
    .execute(params![work, tag, now])?;
    Ok(tx
        .prepare_cached("DELETE FROM work_tags WHERE work_id=?1 AND tag_id=?2")?
        .execute(params![work, tag])?
        != 0)
}

/// 在写事务中批量删除作品上指定来源的标签关联。自动重算不会产生人工否决。
pub fn delete_source(
    tx: &Transaction<'_>,
    work: WorkId,
    source: TagSource,
) -> Result<usize, DbError> {
    Ok(tx.execute(
        "DELETE FROM work_tags WHERE work_id=?1 AND source=?2",
        params![work, source],
    )?)
}

/// 在读连接或写事务上检查作品和标签的组合是否被手工否决。
pub fn is_vetoed(conn: &Connection, work: WorkId, tag: TagId) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2)",
        params![work, tag],
        |r| r.get(0),
    )?)
}

/// 在读连接上按命名空间和归一化名称前缀查找标签，附带作品数。
pub fn list(
    conn: &Connection,
    namespace: Option<TagNamespace>,
    prefix: Option<&str>,
    limit: u16,
) -> Result<Vec<Tag>, DbError> {
    if !(1..=500).contains(&limit) {
        return Err(DbError::InvalidArgument("标签条数须为 1 至 500"));
    }
    let normalized = prefix.map(normalize);
    let normalized = normalized.as_deref().map(str::trim);
    let mut stmt = conn.prepare(
        "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags wt WHERE wt.tag_id=t.id)
         FROM tags t WHERE (?1 IS NULL OR t.namespace=?1)
         AND (?2 IS NULL OR substr(t.name_norm,1,length(?2))=?2)
         ORDER BY t.name_norm,t.namespace,t.id LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![namespace, normalized, limit], tag_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

text_enum! {
    /// 系列或系列归属的来源。
    SeriesSource { Manual => "manual", Folder => "folder", Rule => "rule" }
}

/// 在写事务中按归一化系列名取得或创建系列，保留原有名称和来源。
pub fn get_or_create_series(
    tx: &Transaction<'_>,
    name: &str,
    source: SeriesSource,
    now: i64,
) -> Result<SeriesId, DbError> {
    let normalized = normalize(name);
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(DbError::InvalidArgument("系列名不能为空"));
    }
    tx.prepare_cached(
        "INSERT INTO series(name,name_norm,search_key,source,created_at) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(name_norm) DO NOTHING",
    )?
    .execute(params![name, normalized, search_fold(name), source, now])?;
    Ok(tx
        .prepare_cached("SELECT id FROM series WHERE name_norm=?1")?
        .query_row([normalized], |r| r.get(0))?)
}

/// 作品的系列归属与可选序号。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkSeries {
    pub work_id: WorkId,
    pub series_id: SeriesId,
    pub ordinal: Option<f64>,
    pub source: SeriesSource,
}

/// 在写事务中设置系列归属和序号，自动更新保留手动关联。
pub fn set_series(tx: &Transaction<'_>, series: WorkSeries) -> Result<bool, DbError> {
    if series.ordinal.is_some_and(|ordinal| !ordinal.is_finite()) {
        return Err(DbError::InvalidArgument("系列序号须为有限数值"));
    }
    Ok(tx.execute(
        "INSERT INTO work_series(work_id,series_id,ordinal,source) VALUES (?1,?2,?3,?4)
         ON CONFLICT(work_id,series_id) DO UPDATE SET ordinal=excluded.ordinal,source=excluded.source
         WHERE work_series.source<>'manual' OR excluded.source='manual'",
        params![series.work_id, series.series_id, series.ordinal, series.source],
    )? != 0)
}

/// 在写事务中删除作品上指定来源的系列归属。
pub fn delete_series_source(
    tx: &Transaction<'_>,
    work: WorkId,
    source: SeriesSource,
) -> Result<usize, DbError> {
    Ok(tx.execute(
        "DELETE FROM work_series WHERE work_id=?1 AND source=?2",
        params![work, source],
    )?)
}
