//! 封面墙和作品详情的只读查询。

use crate::{
    db::repo::{editions, tags, EditionId, RootId, TagId, WorkId},
    error::DbError,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::hash::Hasher;
use twox_hash::XxHash3_64;
use unicode_normalization::UnicodeNormalization;

/// 封面墙的数据库状态筛选。
#[derive(Clone, Copy)]
pub enum StatusFilter {
    Ok,
    Missing,
    All,
}

/// 封面墙排序键。
#[derive(Clone, Copy)]
pub enum SortKey {
    Added,
    Title,
    Rating,
    LastRead,
    PageCount,
    Random,
}

/// 封面墙查询的筛选和排序参数，评分采用数据库的半分单位。
pub struct LibraryQuery<'a> {
    pub text: Option<&'a str>,
    pub root: Option<RootId>,
    pub include: &'a [TagId],
    pub exclude: &'a [TagId],
    pub rating_min: Option<i64>,
    pub status: StatusFilter,
    pub sort: SortKey,
    pub descending: bool,
    pub seed: u64,
}

/// 返回排序后的作品 ID。P1 的主版本为 ID 最小的版本。
pub fn library_query(conn: &Connection, query: &LibraryQuery<'_>) -> Result<Vec<WorkId>, DbError> {
    let text = query
        .text
        .map(|s| s.nfkc().collect::<String>().to_lowercase());
    let tags_json = |ids: &[TagId]| {
        serde_json::json!(ids.iter().map(|id| id.0).collect::<Vec<_>>()).to_string()
    };
    let include = tags_json(query.include);
    let exclude = tags_json(query.exclude);
    // 只在编译期选择固定的 SQL 变体。先按标签索引生成集合，再筛选作品。
    macro_rules! select_ids {
        ($join:literal, $key:literal, $direction:literal) => {
            concat!(
                "SELECT w.id FROM works w
                 JOIN editions e ON e.id=(
                     SELECT id FROM editions WHERE work_id=w.id ORDER BY id LIMIT 1)",
                $join,
                " WHERE (?1 IS NULL OR instr(w.title_norm,?1)>0)
                  AND (?2 IS NULL OR e.root_id=?2) AND (?3 IS NULL OR w.rating>=?3)
                  AND (?4='[]' OR w.id IN (
                      SELECT work_id FROM work_tags
                      WHERE tag_id IN (SELECT value FROM json_each(?4))
                      GROUP BY work_id
                      HAVING count(*)=(SELECT count(DISTINCT value) FROM json_each(?4))))
                  AND (?5='[]' OR w.id NOT IN (
                      SELECT work_id FROM work_tags WHERE tag_id IN (SELECT value FROM json_each(?5))))
                  AND (?6 IS NULL OR e.status=?6) AND ?7 IS NOT NULL
                  ORDER BY ",
                $key, " ", $direction, " NULLS LAST, w.id ASC",
            )
        };
    }
    macro_rules! sorted {
        ($join:literal, $key:literal) => {
            if query.descending {
                select_ids!($join, $key, "DESC")
            } else {
                select_ids!($join, $key, "ASC")
            }
        };
        ($key:literal) => {
            sorted!("", $key)
        };
    }
    let sql = match query.sort {
        SortKey::Added => sorted!("e.added_at"),
        SortKey::Title => sorted!("w.title_norm"),
        SortKey::Rating => sorted!("w.rating"),
        SortKey::LastRead => sorted!(" LEFT JOIN progress p ON p.edition_id=e.id", "p.updated_at"),
        SortKey::PageCount => sorted!("e.page_count"),
        // 在 31 位域内混合 ID 与种子，避免 SQLite 整数溢出转为浮点。
        SortKey::Random => sorted!(
            "((((w.id & 2147483647) * 1103515245 + ?7) & 2147483647)
               * ((?7 >> 31) | 1)) & 2147483647"
        ),
    };
    let status = match query.status {
        StatusFilter::Ok => Some("ok"),
        StatusFilter::Missing => Some("missing"),
        StatusFilter::All => None,
    };
    let mut hash = XxHash3_64::new();
    hash.write(&query.seed.to_le_bytes());
    let seed = (hash.finish() & ((1u64 << 62) - 1)) as i64;
    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement.query_map(
        params![
            text,
            query.root,
            query.rating_min,
            include,
            exclude,
            status,
            seed
        ],
        |row| row.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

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
    pub card: editions::CardFields,
    pub editions: Vec<(editions::Edition, crate::db::repo::VolumeId)>,
    pub tags: Vec<WorkTag>,
    pub series: Vec<WorkSeries>,
    pub acquired_at: Option<i64>,
    pub rating_source: Option<String>,
}

/// 读取作品详情。调用方使用同一个只读事务获取一致的卡片和详情。
pub fn work_detail(conn: &Connection, id: WorkId) -> Result<WorkDetail, DbError> {
    let card = editions::cards_by_work_ids(conn, &[id])?
        .pop()
        .ok_or(DbError::NotFound)?;
    let (acquired_at, rating_source) = conn.query_row(
        "SELECT acquired_at,rating_source FROM works WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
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
        card,
        editions: editions::list_for_work(conn, id)?,
        tags: work_tags(conn, id)?,
        series,
        acquired_at,
        rating_source,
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
