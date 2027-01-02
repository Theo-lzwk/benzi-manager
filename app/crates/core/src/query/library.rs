use super::{assist, desktop::Fields};
use crate::{
    db::repo::{editions::EditionFormat, tags::TagCount, RootId, SeriesId, TagId, WorkId},
    error::DbError,
};
use rusqlite::{Connection, Params};
use std::hash::Hasher;
use twox_hash::XxHash3_64;

/// 封面墙的数据库状态筛选。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusFilter {
    Ok,
    Missing,
    All,
}

impl StatusFilter {
    fn as_filter(self) -> Option<&'static str> {
        match self {
            Self::Ok => Some("ok"),
            Self::Missing => Some("missing"),
            Self::All => None,
        }
    }
}

/// 封面墙排序键。
#[derive(Clone, Copy, Debug)]
pub enum SortKey {
    Added,
    Title,
    Rating,
    LastRead,
    PageCount,
    Random,
}

/// 封面墙查询的筛选和排序参数，评分为 1 至 10 的整数。
pub struct LibraryQuery<'a> {
    pub text: Option<&'a str>,
    pub root: Option<RootId>,
    pub include: &'a [TagId],
    pub exclude: &'a [TagId],
    pub rating_min: Option<i64>,
    pub rating_max: Option<i64>,
    pub unrated: bool,
    pub formats: &'a [EditionFormat],
    pub series_id: Option<SeriesId>,
    pub status: StatusFilter,
    pub sort: SortKey,
    pub descending: bool,
    pub seed: u64,
}

impl LibraryQuery<'_> {
    /// 桌面在准备来源之前校验，公共和其他调用仍由 Filters 使用同一规则。
    pub fn validate_ratings(
        min: Option<i64>,
        max: Option<i64>,
        unrated: bool,
    ) -> Result<(), DbError> {
        if unrated && (min.is_some() || max.is_some()) {
            return Err(DbError::InvalidArgument("未评分条件不能与评分范围同时使用"));
        }
        if min.zip(max).is_some_and(|(low, high)| low > high) {
            return Err(DbError::InvalidArgument("最低评分不能超过最高评分"));
        }
        if [min, max]
            .into_iter()
            .flatten()
            .any(|r| !(1..=10).contains(&r))
        {
            return Err(DbError::InvalidArgument("评分须为 1 至 10 的整数"));
        }
        Ok(())
    }
}

struct Filters<'a> {
    query: &'a LibraryQuery<'a>,
    words: String,
    has_local: bool,
    include: String,
    exclude: String,
    formats: String,
}

impl<'a> Filters<'a> {
    fn new(
        conn: &Connection,
        query: &'a LibraryQuery<'_>,
        expand: bool,
        local: Option<&Fields>,
    ) -> Result<Self, DbError> {
        LibraryQuery::validate_ratings(query.rating_min, query.rating_max, query.unrated)?;
        let tags_json = |ids: &[TagId]| {
            serde_json::json!(ids.iter().map(|id| id.0).collect::<Vec<_>>()).to_string()
        };
        let (words, has_local) =
            assist::words(conn, query.text.unwrap_or_default(), expand, local)?;
        Ok(Self {
            query,
            words,
            has_local,
            include: tags_json(query.include),
            exclude: tags_json(query.exclude),
            formats: serde_json::json!(query
                .formats
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>())
            .to_string(),
        })
    }

    fn params<'b>(&'b self, seed: &'b i64) -> impl Params + 'b {
        let q = self.query;
        (
            &self.words,
            q.root,
            q.rating_min,
            &self.include,
            &self.exclude,
            q.status.as_filter(),
            q.rating_max,
            q.unrated,
            &self.formats,
            q.series_id,
            seed,
        )
    }
}

// 先按词匹配不同的标签和系列名，作品筛选时按关联的主键查找。
// 可选的第六项单独展开，不让长数组留在每行要查的 words 里。这里必须把
// json_each.value 转回 INTEGER，否则 SQLite 会丢失 (work_id,word_id) 联合查找。
macro_rules! search_sql {
    ($extra:literal) => {
        concat!("WITH words AS MATERIALIZED (
             SELECT key AS word_id, value->>0 AS needle, value->>1 AS scope, value->>2 AS negative, value->>3 AS ids,value->>4 AS extra
             FROM json_each(?1) ORDER BY key
         ),
         alternatives AS MATERIALIZED (
            SELECT word_id,j.value AS term FROM words CROSS JOIN json_each(extra) j
         ),
         tag_hits AS MATERIALIZED (
             SELECT word_id,t.id AS tag_id FROM words CROSS JOIN tags t
             WHERE (scope IN ('any','tag') OR scope=t.namespace)
               AND instr(coalesce(t.search_key,t.name_norm),needle)>0
             UNION ALL SELECT word_id,j.value FROM words CROSS JOIN json_each(ids) j
         ),
         tag_works AS MATERIALIZED (
             SELECT h.word_id,wt.work_id FROM tag_hits h CROSS JOIN work_tags wt ON wt.tag_id=h.tag_id", $extra,"
         ),
         series_hits AS MATERIALIZED (
             SELECT word_id,s.id AS series_id FROM words CROSS JOIN series s
             WHERE scope IN ('any','series') AND instr(coalesce(s.search_key,s.name_norm),needle)>0
             UNION ALL SELECT word_id,s.id FROM alternatives CROSS JOIN series s WHERE instr(coalesce(s.search_key,s.name_norm),term)>0
         )")
    };
}

// 公共调用和无额外命中的条件直接使用原 SQL，不接触任何桌面数据。
macro_rules! query_sql {
    ($filters:expr, $($tail:expr),+ $(,)?) => {
        if $filters.has_local {
            concat!(search_sql!("
             UNION ALL SELECT x.key,CAST(j.value AS INTEGER) FROM json_each(?1) x CROSS JOIN json_each(x.value,'$[5]') j"), $($tail),+)
        } else {
            concat!(search_sql!(""), $($tail),+)
        }
    };
}

// 共同条件和主版本规则由列表及分面计数共用。
macro_rules! candidates_sql {
    () => {
        "SELECT w.id, w.title_norm, w.rating, e.id AS edition_id, e.format, e.status,
                e.root_id, e.added_at, e.page_count,
                e.root_id IS coalesce(?2,e.root_id) AS root_match,
                (NOT ?8 OR w.rating IS NULL)
                  AND (?3 IS NULL OR w.rating>=?3) AND (?7 IS NULL OR w.rating<=?7) AS rating_match,
                (?9='[]' OR e.format IN (SELECT value FROM json_each(?9))) AS format_match,
                (?6 IS NULL OR e.status=?6) AS status_match,
                (?10 IS NULL OR EXISTS (
                     SELECT 1 FROM work_series WHERE work_id=w.id AND series_id=?10
                 )) AS series_match
         FROM works w JOIN editions e ON e.id=(
             SELECT id FROM editions WHERE work_id=w.id ORDER BY (status='ok') DESC,id LIMIT 1)
         WHERE (?4='[]' OR w.id IN (
             SELECT work_id FROM work_tags
             WHERE tag_id IN (SELECT value FROM json_each(?4))
             GROUP BY work_id
             HAVING count(*)=(SELECT count(DISTINCT value) FROM json_each(?4))))
           AND (?5='[]' OR w.id NOT IN (
             SELECT work_id FROM work_tags WHERE tag_id IN (SELECT value FROM json_each(?5))))
           AND (?1='[]' OR NOT EXISTS (
             SELECT 1 FROM words
             WHERE negative = CASE
                 WHEN scope IN ('any','title') AND instr(coalesce(w.search_key,w.title_norm),needle)>0 THEN 1
                 WHEN scope NOT IN ('title','series') AND EXISTS (
                     SELECT 1 FROM tag_works h WHERE h.work_id=w.id AND h.word_id=words.word_id
                 ) THEN 1
                 WHEN scope IN ('any','series') AND EXISTS (
                     SELECT 1 FROM work_series ws CROSS JOIN series_hits h
                     WHERE ws.work_id=w.id AND h.series_id=ws.series_id AND h.word_id=words.word_id
                 ) THEN 1
                 WHEN extra<>'[]' AND EXISTS (SELECT 1 FROM alternatives a WHERE a.word_id=words.word_id AND instr(coalesce(w.search_key,w.title_norm),a.term)>0) THEN 1
                 ELSE 0 END
           ))"
    };
}

macro_rules! matches_sql {
    () => {
        " WHERE w.root_match AND w.rating_match AND w.format_match AND w.status_match
          AND w.series_match AND ?11 IS NOT NULL"
    };
}

/// 使用与资料库相同的条件计算合集数量，无需排序或传输作品 ID。
pub fn library_count(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
) -> Result<u64, DbError> {
    let snapshot = (expand && query.text.is_some() && conn.is_autocommit())
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let conn = snapshot.as_deref().unwrap_or(conn);
    count(conn, &Filters::new(conn, query, expand, None)?)
}

fn count(conn: &Connection, filters: &Filters<'_>) -> Result<u64, DbError> {
    let sql = query_sql!(
        filters,
        ", candidates AS (",
        candidates_sql!(),
        ") SELECT count(*) FROM candidates w",
        matches_sql!()
    );
    let mut statement = conn.prepare_cached(sql)?;
    Ok(statement.query_row(filters.params(&0), |row| row.get(0))?)
}

/// 返回排序后的作品 ID，主版本优先选择正常版本，同优先级取最小 ID。
pub fn library_query(conn: &Connection, query: &LibraryQuery<'_>) -> Result<Vec<WorkId>, DbError> {
    library_query_with_aliases(conn, query, true)
}

/// 使用指定的名字展开选项查询作品。
pub fn library_query_with_aliases(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
) -> Result<Vec<WorkId>, DbError> {
    list(conn, query, expand, None)
}

/// 沿用资料库筛选和排序，仅取前四部正常作品的代表版本。
pub fn collection_preview(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
) -> Result<Vec<crate::db::repo::tags::PreviewCover>, DbError> {
    // 封面版本 ID、设置及页标记必须来自同一快照，避免扫描并发删除版本。
    let snapshot = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let conn = snapshot.as_deref().unwrap_or(conn);
    preview(conn, &Filters::new(conn, query, expand, None)?)
}

fn preview(
    conn: &Connection,
    filters: &Filters<'_>,
) -> Result<Vec<crate::db::repo::tags::PreviewCover>, DbError> {
    use crate::db::repo::{settings, tags, EditionId};
    let ids: Vec<EditionId> = sorted_ids(conn, filters, true)?;
    Ok(tags::preview_covers(conn, &ids, &settings::get(conn)?)?)
}

pub(super) fn collection(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
    local: Option<&Fields>,
) -> Result<(u64, Vec<crate::db::repo::tags::PreviewCover>), DbError> {
    let filters = Filters::new(conn, query, expand, local)?;
    Ok((count(conn, &filters)?, preview(conn, &filters)?))
}

pub(super) fn list(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
    local: Option<&Fields>,
) -> Result<Vec<WorkId>, DbError> {
    let snapshot = (expand && query.text.is_some() && conn.is_autocommit())
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let conn = snapshot.as_deref().unwrap_or(conn);
    sorted_ids(conn, &Filters::new(conn, query, expand, local)?, false)
}

fn sorted_ids<T: rusqlite::types::FromSql>(
    conn: &Connection,
    filters: &Filters<'_>,
    preview: bool,
) -> Result<Vec<T>, DbError> {
    let query = filters.query;
    macro_rules! select_ids {
        ($join:literal, $key:literal, $direction:literal,$column:literal,$condition:literal,$limit:literal) => {
            query_sql!(
                filters,
                ", candidates AS (",
                candidates_sql!(),
                ")",
                " SELECT ",
                $column,
                " FROM candidates w",
                $join,
                matches_sql!(),
                $condition,
                " ORDER BY ",
                $key,
                " ",
                $direction,
                " NULLS LAST, w.id ASC",
                $limit,
            )
        };
    }
    macro_rules! projection {
        ($join:literal,$key:literal,$direction:literal) => {
            if preview {
                select_ids!(
                    $join,
                    $key,
                    $direction,
                    "w.edition_id",
                    " AND w.status='ok'",
                    " LIMIT 4"
                )
            } else {
                select_ids!($join, $key, $direction, "w.id", "", "")
            }
        };
    }
    macro_rules! sorted {
        ($join:literal, $key:literal) => {
            if query.descending {
                projection!($join, $key, "DESC")
            } else {
                projection!($join, $key, "ASC")
            }
        };
        ($key:literal) => {
            sorted!("", $key)
        };
    }
    let sql = match query.sort {
        SortKey::Added => sorted!("w.added_at"),
        SortKey::Title => sorted!("w.title_norm"),
        SortKey::Rating => sorted!("w.rating"),
        SortKey::LastRead => sorted!(
            " LEFT JOIN progress p ON p.edition_id=w.edition_id",
            "p.updated_at"
        ),
        SortKey::PageCount => sorted!("w.page_count"),
        // 在 31 位域内混合 ID 与种子，避免 SQLite 整数溢出转为浮点。
        SortKey::Random => sorted!(
            "((((w.id & 2147483647) * 1103515245 + ?11) & 2147483647)
               * ((?11 >> 31) | 1)) & 2147483647"
        ),
    };
    let mut hash = XxHash3_64::new();
    hash.write(&query.seed.to_le_bytes());
    let seed = (hash.finish() & ((1u64 << 62) - 1)) as i64;

    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement.query_map(filters.params(&seed), |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 一个系列及通过其余筛选条件的作品数。
#[derive(Debug, Eq, PartialEq)]
pub struct SeriesCount {
    pub series_id: SeriesId,
    pub name: String,
    pub count: u64,
}

/// 版本状态分面只展示正常和失效。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FacetStatus {
    Ok,
    Missing,
}

/// 当前结果及各筛选维度的作品数。
#[derive(Debug, Default)]
pub struct LibraryFacets {
    pub total: u64,
    pub formats: Vec<(EditionFormat, u64)>,
    pub statuses: Vec<(FacetStatus, u64)>,
    pub roots: Vec<(RootId, u64)>,
    pub ratings: Vec<(Option<u8>, u64)>,
    pub series: Vec<SeriesCount>,
    pub tags: Vec<TagCount>,
}

/// 一次读取中计算筛选计数。每个维度保留其余条件，标签使用完整条件。
pub fn library_facets(
    conn: &Connection,
    query: &LibraryQuery<'_>,
) -> Result<LibraryFacets, DbError> {
    library_facets_with_aliases(conn, query, true)
}

/// 使用指定的名字展开选项查询分面。
pub fn library_facets_with_aliases(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
) -> Result<LibraryFacets, DbError> {
    facets(conn, query, expand, None)
}

pub(super) fn facets(
    conn: &Connection,
    query: &LibraryQuery<'_>,
    expand: bool,
    local: Option<&Fields>,
) -> Result<LibraryFacets, DbError> {
    let snapshot = (expand && query.text.is_some() && conn.is_autocommit())
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let conn = snapshot.as_deref().unwrap_or(conn);
    let filters = Filters::new(conn, query, expand, local)?;
    let mut statement = conn.prepare_cached(query_sql!(
        filters, ", candidates AS (", candidates_sql!(), "),
         scored AS MATERIALIZED (
             SELECT id, format, status, root_id, rating,
                    (CASE WHEN coalesce(format_match,0) THEN 0 ELSE 1 END) +
                    (CASE WHEN coalesce(status_match,0) THEN 0 ELSE 2 END) +
                    (CASE WHEN coalesce(root_match,0) THEN 0 ELSE 4 END) +
                    (CASE WHEN coalesce(rating_match,0) THEN 0 ELSE 8 END) +
                    (CASE WHEN coalesce(series_match,0) THEN 0 ELSE 16 END) AS misses
             FROM candidates
         ),
         series_counts AS (
             SELECT ws.series_id, count(*) AS count FROM scored c
             JOIN work_series ws ON ws.work_id=c.id WHERE c.misses IN (0,16)
             GROUP BY ws.series_id ORDER BY count DESC, ws.series_id LIMIT 30
         ),
         tag_counts AS (
             SELECT wt.tag_id, count(*) AS count FROM scored c
             JOIN work_tags wt ON wt.work_id=c.id WHERE c.misses=0
               AND (?4='[]' OR wt.tag_id NOT IN (SELECT value FROM json_each(?4)))
             GROUP BY wt.tag_id ORDER BY count DESC, wt.tag_id LIMIT 30
         )
         SELECT 0, NULL, count(*), NULL, NULL, NULL FROM scored WHERE misses=0 AND ?11 IS NOT NULL
         UNION ALL
         SELECT 1, format, count(*), NULL, NULL, NULL FROM scored WHERE misses IN (0,1) GROUP BY format
         UNION ALL
         SELECT 2, status, count(*), NULL, NULL, NULL FROM scored
         WHERE misses IN (0,2) AND status IN ('ok','missing') GROUP BY status
         UNION ALL
         SELECT 3, root_id, count(*), NULL, NULL, NULL FROM scored WHERE misses IN (0,4) GROUP BY root_id
         UNION ALL
         SELECT 4, rating, count(*), NULL, NULL, NULL FROM scored WHERE misses IN (0,8) GROUP BY rating
         UNION ALL
         SELECT 5, s.id, c.count, s.name, NULL, NULL FROM series_counts c JOIN series s ON s.id=c.series_id
         UNION ALL
         SELECT 6, t.id, c.count, t.name, t.namespace,
                (SELECT count(*) FROM work_tags WHERE tag_id=t.id)
         FROM tag_counts c JOIN tags t ON t.id=c.tag_id
         ORDER BY 1, 3 DESC, 2"
    ))?;
    let mut rows = statement.query(filters.params(&0))?;
    let mut facets = LibraryFacets::default();
    while let Some(row) = rows.next()? {
        let count = row.get(2)?;
        match row.get::<_, u8>(0)? {
            0 => facets.total = count,
            1 => facets.formats.push((row.get(1)?, count)),
            2 => {
                let status = match row.get::<_, String>(1)?.as_str() {
                    "ok" => FacetStatus::Ok,
                    "missing" => FacetStatus::Missing,
                    _ => return Err(rusqlite::Error::InvalidQuery.into()),
                };
                facets.statuses.push((status, count));
            }
            3 => facets.roots.push((row.get(1)?, count)),
            4 => facets.ratings.push((row.get(1)?, count)),
            5 => facets.series.push(SeriesCount {
                series_id: row.get(1)?,
                name: row.get(3)?,
                count,
            }),
            6 => facets.tags.push(TagCount {
                tag: crate::db::repo::tags::Tag {
                    id: row.get(1)?,
                    name: row.get(3)?,
                    namespace: row.get(4)?,
                    work_count: row.get(5)?,
                },
                count,
            }),
            _ => return Err(rusqlite::Error::InvalidQuery.into()),
        }
    }
    Ok(facets)
}
