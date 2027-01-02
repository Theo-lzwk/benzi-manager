//! 封面墙和作品详情的只读查询。

use crate::{
    db::repo::{editions, tags, EditionId, WorkId},
    error::DbError,
};
use rusqlite::{Connection, OptionalExtension};
mod assist;
mod desktop;
pub use desktop::{DesktopIndex, DesktopView};
pub(crate) mod mapped;
pub use assist::{search_assist, SearchAssist, SearchSuggestion};
mod library;
#[cfg(test)]
mod names_tests;
mod search;

pub use library::{
    collection_preview, library_count, library_facets, library_facets_with_aliases, library_query,
    library_query_with_aliases, FacetStatus, LibraryFacets, LibraryQuery, SeriesCount, SortKey,
    StatusFilter,
};
pub use search::search_fold;

/// 作品的标签及其关联。
pub struct WorkTag {
    pub tag: tags::Tag,
    pub source: tags::TagSource,
    pub confidence: f64,
    pub confirmed: bool,
}

/// 查询一个作品的完整标签信息。
pub fn work_tags(conn: &Connection, id: WorkId) -> Result<Vec<WorkTag>, DbError> {
    let mut statement = conn.prepare_cached(
        "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id),
                wt.source,wt.confidence,wt.confirmed
         FROM work_tags wt JOIN tags t ON t.id=wt.tag_id
         WHERE wt.work_id=?1 ORDER BY t.namespace,t.name_norm,t.id",
    )?;
    let rows = statement.query_map([id], |r| {
        Ok(WorkTag {
            tag: tags::Tag {
                id: r.get(0)?,
                namespace: r.get(1)?,
                name: r.get(2)?,
                work_count: r.get(3)?,
            },
            source: r.get(4)?,
            confidence: r.get(5)?,
            confirmed: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 一个系列及作品在该系列中的位置。
pub struct WorkSeries {
    pub id: i64,
    pub name: String,
    pub ordinal: Option<f64>,
    pub source: tags::SeriesSource,
}

/// 作品详情中需要补充到卡片上的字段。
pub struct WorkDetail {
    pub kind: String,
    pub card: editions::CardFields,
    pub editions: Vec<(editions::Edition, crate::db::repo::VolumeId)>,
    pub tags: Vec<WorkTag>,
    pub series: Vec<WorkSeries>,
    pub acquired_at: Option<i64>,
    pub rating_source: Option<String>,
    pub notes: Option<String>,
    pub notes_updated_at: Option<i64>,
}

/// 读取作品详情。调用方使用同一个只读事务获取一致的卡片和详情。
pub fn work_detail(conn: &Connection, id: WorkId) -> Result<WorkDetail, DbError> {
    let card = editions::cards_by_work_ids(conn, &[id])?
        .pop()
        .ok_or(DbError::NotFound)?;
    let (acquired_at, rating_source, notes, notes_updated_at) = conn.query_row(
        "SELECT acquired_at,rating_source,notes,notes_updated_at FROM works WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let mut statement = conn.prepare_cached(
        "SELECT s.id,s.name,ws.ordinal,ws.source FROM work_series ws
         JOIN series s ON s.id=ws.series_id WHERE ws.work_id=?1 ORDER BY s.id",
    )?;
    let series = statement
        .query_map([id], |r| {
            Ok(WorkSeries {
                id: r.get(0)?,
                name: r.get(1)?,
                ordinal: r.get(2)?,
                source: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(WorkDetail {
        kind: card.kind.clone(),
        card,
        editions: editions::list_for_work(conn, id)?,
        tags: work_tags(conn, id)?,
        series,
        acquired_at,
        rating_source,
        notes,
        notes_updated_at,
    })
}

/// 返回版本所属的根相对路径和卷，供阅读与协议查询共用。
pub fn edition_source(
    conn: &Connection,
    id: EditionId,
) -> Result<Option<crate::pages::EditionSource>, DbError> {
    Ok(conn
        .query_row(
            "SELECT r.volume_id,r.rel_path,e.rel_path,e.format
         FROM editions e JOIN roots r ON r.id=e.root_id WHERE e.id=?1",
            [id],
            |r| {
                Ok(crate::pages::EditionSource {
                    volume_id: r.get(0)?,
                    root_rel_path: r.get(1)?,
                    edition_rel_path: r.get(2)?,
                    format: r.get(3)?,
                })
            },
        )
        .optional()?)
}
