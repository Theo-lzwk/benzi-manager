//! 作品级单页收藏。页码从零开始，页名保留压缩包内的路径。
use super::{EditionId, WorkId};
use crate::error::DbError;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

pub struct Favorite {
    pub id: i64,
    pub work: WorkId,
    pub title: String,
    pub edition: Option<EditionId>,
    pub name: String,
    pub page: u32,
    pub created: i64,
}

const SELECT: &str =
    "SELECT f.id,f.work_id,w.title,f.edition_id,f.page_name,f.page_index,f.created_at
 FROM page_favorites f JOIN works w ON w.id=f.work_id";

fn row(r: &Row<'_>) -> rusqlite::Result<Favorite> {
    Ok(Favorite {
        id: r.get(0)?,
        work: r.get(1)?,
        title: r.get(2)?,
        edition: r.get(3)?,
        name: r.get(4)?,
        page: r.get(5)?,
        created: r.get(6)?,
    })
}

/// 新增或恢复收藏，重复时保留首次记录，返回是否新增。
pub fn insert(
    tx: &Transaction<'_>,
    work: WorkId,
    edition: Option<EditionId>,
    name: &str,
    page: u32,
    created: i64,
) -> Result<bool, DbError> {
    Ok(tx
        .prepare_cached(
            "INSERT INTO page_favorites(work_id,edition_id,page_name,page_index,created_at)
 VALUES(?1,?2,?3,?4,?5) ON CONFLICT(work_id,page_name) DO NOTHING",
        )?
        .execute(params![work, edition, name, page, created])?
        != 0)
}

/// 按作品和页名读取首次收藏。
pub fn by_name(c: &Connection, work: WorkId, name: &str) -> Result<Favorite, DbError> {
    Ok(c.query_row(
        &format!("{SELECT} WHERE f.work_id=?1 AND f.page_name=?2"),
        params![work, name],
        row,
    )?)
}

/// 读取一条收藏。
pub fn get(c: &Connection, id: i64) -> Result<Option<Favorite>, DbError> {
    Ok(c.query_row(&format!("{SELECT} WHERE f.id=?1"), [id], row)
        .optional()?)
}

/// 同一毫秒内按编号降序，保证分页稳定。
pub fn list(c: &Connection, offset: u32, limit: u32) -> Result<(u64, Vec<Favorite>), DbError> {
    let view = c.unchecked_transaction()?;
    let total = view.query_row("SELECT count(*) FROM page_favorites", [], |r| r.get(0))?;
    let mut stmt = view.prepare(&format!(
        "{SELECT} ORDER BY f.created_at DESC,f.id DESC LIMIT ?1 OFFSET ?2"
    ))?;
    let items = stmt
        .query_map(params![limit, offset], row)?
        .collect::<Result<_, _>>()?;
    Ok((total, items))
}

/// 查询同一作品下所有收藏。
pub fn for_edition(c: &Connection, id: EditionId) -> Result<Vec<Favorite>, DbError> {
    let mut stmt = c.prepare(&format!(
        "{SELECT} WHERE f.work_id=(SELECT work_id FROM editions WHERE id=?1)"
    ))?;
    let items = stmt.query_map([id], row)?.collect::<Result<_, _>>()?;
    Ok(items)
}

/// 取消收藏，返回是否实际删除。
pub fn remove(tx: &Transaction<'_>, id: i64) -> Result<bool, DbError> {
    Ok(tx.execute("DELETE FROM page_favorites WHERE id=?1", [id])? != 0)
}

/// 作品分页的全局统计及各组预览。指定作品时只返回该组的书签分页。
pub struct GroupPage {
    pub work_count: u64,
    pub favorite_count: u64,
    pub groups: Vec<(WorkId, u64)>,
    pub items: Vec<Favorite>,
}

/// 在调用方的同一读事务内按最近收藏时间分页，同时间以稳定 ID 排序。
pub fn grouped(
    tx: &Transaction<'_>,
    work: Option<WorkId>,
    offset: u32,
    limit: u32,
) -> Result<GroupPage, DbError> {
    let (work_count, favorite_count) = tx.query_row(
        "SELECT count(DISTINCT work_id),count(*) FROM page_favorites",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut stmt = tx.prepare(
        "SELECT work_id,count(*) FROM page_favorites
         WHERE ?1 IS NULL OR work_id=?1 GROUP BY work_id
         ORDER BY max(created_at) DESC,work_id LIMIT ?2 OFFSET ?3",
    )?;
    let groups = stmt
        .query_map(
            params![work, limit, if work.is_some() { 0 } else { offset }],
            |r| Ok((r.get::<_, WorkId>(0)?, r.get(1)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    let ids = serde_json::json!(groups.iter().map(|g| g.0 .0).collect::<Vec<_>>()).to_string();
    let (start, size) = if work.is_some() {
        (offset, limit)
    } else {
        (0, 4)
    };
    let mut stmt = tx.prepare(&format!(
        "WITH ranked AS (
           SELECT id,row_number() OVER (PARTITION BY work_id ORDER BY created_at DESC,id DESC) pos
           FROM page_favorites WHERE work_id IN (SELECT value FROM json_each(?1))
         ) {SELECT} JOIN ranked ON ranked.id=f.id
         WHERE pos>?2 AND pos<=?2+?3 ORDER BY pos"
    ))?;
    let items = stmt
        .query_map(params![ids, start, size], row)?
        .collect::<Result<_, _>>()?;
    Ok(GroupPage {
        work_count,
        favorite_count,
        groups,
        items,
    })
}
