//! 单次读快照中的资料库与阅读统计。

use super::{
    editions::{self, EditionFormat},
    settings,
    tags::{Tag, TagCount, TagNamespace},
    EditionId, WorkId,
};
use crate::{error::DbError, thumbs};
use rusqlite::{Connection, Params, Row};

/// 资料库总览及阅读统计。
pub struct Overview {
    pub works: u64,
    pub editions: u64,
    pub pages: u64,
    pub bytes: u64,
    pub missing_editions: u64,
    pub formats: Vec<Format>,
    pub ratings: Vec<Rating>,
    pub tags: Vec<Namespace>,
    pub added_by_month: Vec<Month>,
    pub reading: Reading,
}

/// 状态正常的版本按格式汇总。
pub struct Format {
    pub format: EditionFormat,
    pub editions: u64,
    pub bytes: u64,
}

/// 作品评分直方图，每单位对应 0.5 分。
pub struct Rating {
    pub half_points: Option<u8>,
    pub works: u64,
}

/// 命名空间标签总数及使用次数最多的标签。
pub struct Namespace {
    pub namespace: TagNamespace,
    pub total: u64,
    pub top: Vec<TagCount>,
}

/// 本地月份内新增的作品数。
pub struct Month {
    pub month: String,
    pub works: u64,
}

/// 阅读会话统计。
pub struct Reading {
    pub total_ms: u64,
    pub sessions: u64,
    pub pages_turned: u64,
    pub days: Vec<Day>,
    pub top_works: Vec<ReadWork>,
}

/// 本地日期内结束的阅读会话汇总。
pub struct Day {
    pub date: String,
    pub ms: u64,
    pub pages_turned: u64,
}

/// 阅读时间及最近阅读版本的展示信息。
pub struct ReadWork {
    pub work_id: WorkId,
    pub edition_id: EditionId,
    pub title: String,
    pub cover_rev: String,
    pub ms: u64,
    pub sessions: u64,
}

fn rows<T>(
    conn: &Connection,
    sql: &str,
    params: impl Params,
    map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, DbError> {
    let mut stmt = conn.prepare_cached(sql)?;
    let mapped = stmt.query_map(params, map)?;
    Ok(mapped.collect::<rusqlite::Result<_>>()?)
}

/// 按给定 UTC 偏移及当前毫秒时间读取总览，所有查询共享同一事务。
pub fn overview(conn: &Connection, utc_offset_minutes: i32, now: i64) -> Result<Overview, DbError> {
    if !(-840..=840).contains(&utc_offset_minutes) {
        return Err(DbError::InvalidArgument(
            "utcOffsetMinutes 须为 -840 至 840",
        ));
    }
    let view = conn.unchecked_transaction()?;
    let offset = i64::from(utc_offset_minutes) * 60;
    let local_now = now.div_euclid(1000) + offset;
    let (works, editions, pages, bytes) = view.query_row(
        "SELECT count(DISTINCT work_id),count(*),coalesce(sum(page_count),0),
                coalesce(sum(size_bytes),0) FROM editions WHERE status='ok'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let missing_editions = view.query_row(
        "SELECT count(*) FROM editions WHERE status='missing'",
        [],
        |r| r.get(0),
    )?;
    let formats = rows(
        &view,
        "SELECT format,count(*),sum(size_bytes) FROM editions WHERE status='ok'
         GROUP BY format ORDER BY format",
        [],
        |r| {
            Ok(Format {
                format: r.get(0)?,
                editions: r.get(1)?,
                bytes: r.get(2)?,
            })
        },
    )?;
    let ratings = rows(
        &view,
        "SELECT rating,count(*) FROM works GROUP BY rating ORDER BY rating",
        [],
        |r| {
            Ok(Rating {
                half_points: r.get(0)?,
                works: r.get(1)?,
            })
        },
    )?;
    let added_by_month = rows(&view,
        "WITH months AS (
            SELECT strftime('%Y-%m',(created_at/1000 - (created_at%1000<0))+?1,'unixepoch') AS month FROM works
         )
         SELECT month,count(*) FROM months
         WHERE month BETWEEN strftime('%Y-%m',?2,'unixepoch','start of month','-35 months')
                         AND strftime('%Y-%m',?2,'unixepoch')
         GROUP BY month ORDER BY month",
        [offset, local_now],
        |r| Ok(Month { month: r.get(0)?, works: r.get(1)? }),
    )?;
    let tags = namespaces(&view)?;
    let reading = reading(&view, offset, local_now)?;
    view.commit()?;
    Ok(Overview {
        works,
        editions,
        pages,
        bytes,
        missing_editions,
        formats,
        ratings,
        tags,
        added_by_month,
        reading,
    })
}

fn namespaces(conn: &Connection) -> Result<Vec<Namespace>, DbError> {
    let tags = rows(
        conn,
        "WITH counts AS (
            SELECT t.id,t.namespace,t.name,count(wt.tag_id) AS work_count
            FROM tags t LEFT JOIN work_tags wt ON wt.tag_id=t.id GROUP BY t.id
         ), ranked AS (
            SELECT *,count(*) OVER (PARTITION BY namespace) AS total,
                row_number() OVER (PARTITION BY namespace ORDER BY work_count DESC,id) AS rank
            FROM counts
         )
         SELECT id,namespace,name,work_count,total FROM ranked
         WHERE rank<=20 ORDER BY namespace,rank",
        [],
        |r| {
            Ok((
                Tag {
                    id: r.get(0)?,
                    namespace: r.get(1)?,
                    name: r.get(2)?,
                    work_count: r.get(3)?,
                },
                r.get(4)?,
            ))
        },
    )?;
    let mut result: Vec<Namespace> = Vec::new();
    for (tag, total) in tags {
        if result
            .last()
            .is_none_or(|group| group.namespace != tag.namespace)
        {
            result.push(Namespace {
                namespace: tag.namespace,
                total,
                top: Vec::new(),
            });
        }
        if let Some(group) = result.last_mut() {
            group.top.push(TagCount {
                count: tag.work_count as u64,
                tag,
            });
        }
    }
    Ok(result)
}

fn reading(conn: &Connection, offset: i64, local_now: i64) -> Result<Reading, DbError> {
    let (total_ms, sessions, pages_turned) = conn.query_row(
        "SELECT coalesce(sum(ended_at-started_at),0),count(*),coalesce(sum(pages_turned),0)
         FROM reading_sessions WHERE ended_at-started_at>=10000",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    // 按结束日期归属，与历史列表使用同一个时间字段。
    let first_day = (local_now.div_euclid(86_400) - 89) * 86_400;
    let next_day = (local_now.div_euclid(86_400) + 1) * 86_400;
    let days = rows(
        conn,
        "SELECT date((ended_at/1000 - (ended_at%1000<0))+?1,'unixepoch') AS local_date,
                sum(ended_at-started_at),sum(pages_turned)
         FROM reading_sessions WHERE ended_at>=?2 AND ended_at<?3 AND ended_at-started_at>=10000
         GROUP BY local_date ORDER BY local_date",
        [
            offset,
            (first_day - offset) * 1000,
            (next_day - offset) * 1000,
        ],
        |r| {
            Ok(Day {
                date: r.get(0)?,
                ms: r.get(1)?,
                pages_turned: r.get(2)?,
            })
        },
    )?;
    let opts = settings::get(conn)?;
    let top_works = rows(
        conn,
        "WITH ranked AS (
            SELECT e.work_id,sum(s.ended_at-s.started_at) AS ms,count(*) AS sessions
            FROM reading_sessions s JOIN editions e ON e.id=s.edition_id
            WHERE s.ended_at-s.started_at>=10000
            GROUP BY e.work_id ORDER BY ms DESC,e.work_id LIMIT 10
         )
         SELECT w.id,e.id,w.title,e.size_bytes,e.mtime_ns,e.fp,e.fp_algo,r.ms,r.sessions,e.page_count
         FROM ranked r JOIN works w ON w.id=r.work_id JOIN editions e ON e.id=(
             SELECT recent.id FROM editions recent JOIN reading_sessions s ON s.edition_id=recent.id
             WHERE recent.work_id=r.work_id AND s.ended_at-s.started_at>=10000
             ORDER BY s.ended_at DESC,s.id DESC LIMIT 1
         ) ORDER BY r.ms DESC,w.id",
        [],
        |r| {
            Ok(ReadWork {
                work_id: r.get(0)?,
                edition_id: r.get(1)?,
                title: r.get(2)?,
                cover_rev: crate::thumbs::page_cover_rev(thumbs::cover_rev(
                    editions::fingerprint(r, 5, 6)?,
                    r.get(3)?,
                    r.get(4)?,
                    opts.thumb_size,
                    opts.thumb_quality as u8,
                ),crate::thumbs::cover_page(conn,r.get(1)?,r.get(9)?)?),
                ms: r.get(7)?,
                sessions: r.get(8)?,
            })
        },
    )?;
    Ok(Reading {
        total_ms,
        sessions,
        pages_turned,
        days,
        top_works,
    })
}
