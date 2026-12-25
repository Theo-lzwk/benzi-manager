//! 阅读会话维护和历史分页。

use super::{editions, settings, EditionId, RootId, VolumeId, WorkId};
use crate::{error::DbError, thumbs};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

const RESUME_MS: i64 = 30 * 60 * 1_000;

fn current(tx: &Transaction<'_>, edition: EditionId, now: i64) -> Result<Option<i64>, DbError> {
    Ok(tx
        .prepare_cached(
            "SELECT id FROM reading_sessions WHERE edition_id=?1 AND ended_at>?2
             ORDER BY ended_at DESC, id DESC LIMIT 1",
        )?
        .query_row(params![edition, now.saturating_sub(RESUME_MS)], |row| {
            row.get(0)
        })
        .optional()?)
}

fn insert(tx: &Transaction<'_>, progress: editions::Progress) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO reading_sessions
         (edition_id, started_at, ended_at, start_page, end_page, max_page, page_count)
         VALUES (?1, ?2, ?2, ?3, ?3, ?3, ?4)",
        params![
            progress.edition_id,
            progress.updated_at,
            progress.page,
            progress.page_count
        ],
    )?;
    Ok(())
}

/// 从保存的进度算出起始页，并在没有可接续会话时记录一次打开。
pub fn open(
    tx: &Transaction<'_>,
    edition: EditionId,
    page_count: u32,
    now: i64,
) -> Result<u32, DbError> {
    let page = editions::get_progress(tx, edition)?.map_or(0, |p| {
        p.page.clamp(0, i64::from(page_count.saturating_sub(1))) as u32
    });
    if current(tx, edition, now)?.is_none() {
        insert(
            tx,
            editions::Progress {
                edition_id: edition,
                page: i64::from(page),
                page_count: i64::from(page_count),
                updated_at: now,
            },
        )?;
    }
    Ok(page)
}

/// 用显式传入的 UTC 毫秒，在同一事务内保存进度和会话。
pub fn set_progress(tx: &Transaction<'_>, progress: editions::Progress) -> Result<(), DbError> {
    editions::set_progress(tx, progress)?;
    if let Some(id) = current(tx, progress.edition_id, progress.updated_at)? {
        // 系统时钟回拨时保留已记录的结束时间。
        tx.execute(
            "UPDATE reading_sessions SET ended_at=max(ended_at, ?2), end_page=?3,
             max_page=max(max_page, ?3), page_count=?4, pages_turned=pages_turned+(end_page<>?3)
             WHERE id=?1",
            params![id, progress.updated_at, progress.page, progress.page_count],
        )?;
    } else {
        insert(tx, progress)?;
    }
    Ok(())
}

/// 历史分页使用的排他游标。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HistoryCursor {
    pub ended_at: i64,
    pub id: i64,
}

/// 阅读历史中版本不可用的原因。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unavailable {
    VolumeOffline,
    RootMissing,
    Missing,
}

/// 会话及其版本当前的展示信息。
#[derive(Debug)]
pub struct HistoryEntry {
    pub session_count: i64,
    pub session_id: i64,
    pub edition_id: EditionId,
    pub work_id: WorkId,
    pub title: String,
    pub cover_rev: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub start_page: u32,
    pub end_page: u32,
    pub max_page: u32,
    pub page_count: u32,
    pub pages_turned: i64,
    pub available: bool,
    pub unavailable: Option<Unavailable>,
}

/// 一页历史及下一页游标。
#[derive(Debug)]
pub struct HistoryPage {
    pub entries: Vec<HistoryEntry>,
    pub next: Option<HistoryCursor>,
}

macro_rules! list_sql {
    ($before:literal) => {
        concat!(
            "WITH ranked AS (
 SELECT s.*,row_number() OVER (PARTITION BY e.work_id ORDER BY s.ended_at DESC,s.id DESC) AS rn,
 count(*) OVER (PARTITION BY e.work_id) AS session_count
 FROM reading_sessions s JOIN editions e ON e.id=s.edition_id WHERE s.ended_at-s.started_at>=10000
), page AS (SELECT * FROM ranked WHERE rn=1 ", $before,
            "  ORDER BY ended_at DESC, id DESC LIMIT ?1
             )
             SELECT p.id,p.edition_id,w.id,w.title,p.started_at,p.ended_at,p.start_page,p.end_page,
                    p.max_page,p.page_count,p.pages_turned,e.status,r.volume_id,e.size_bytes,e.mtime_ns,e.fp,e.fp_algo,r.id,p.session_count,e.page_count
             FROM page p JOIN editions e ON e.id=p.edition_id
             JOIN works w ON w.id=e.work_id JOIN roots r ON r.id=e.root_id
             ORDER BY p.ended_at DESC, p.id DESC"
        )
    };
}

/// 按结束时间和 ID 倒序读取历史，使用同一读快照内的封面参数。
pub fn list(
    conn: &Connection,
    before: Option<HistoryCursor>,
    limit: i64,
    is_online: impl Fn(VolumeId) -> bool,
) -> Result<HistoryPage, DbError> {
    list_with_availability(conn, before, limit, |_, volume| {
        (!is_online(volume)).then_some(Unavailable::VolumeOffline)
    })
}

/// 读取历史，并根据根目录与卷状态为每条有效版本标注可用性。
pub fn list_with_availability(
    conn: &Connection,
    before: Option<HistoryCursor>,
    limit: i64,
    unavailable: impl Fn(RootId, VolumeId) -> Option<Unavailable>,
) -> Result<HistoryPage, DbError> {
    if !(1..=200).contains(&limit) {
        return Err(DbError::InvalidArgument("每页历史记录须为 1 至 200 条"));
    }
    let view = conn.unchecked_transaction()?;
    let opts = settings::get(&view)?;
    let mut stmt = view.prepare_cached(if before.is_some() {
        list_sql!("AND (ended_at, id) < (?2, ?3)")
    } else {
        list_sql!("")
    })?;
    let mut rows = match before {
        Some(cursor) => stmt.query(params![limit + 1, cursor.ended_at, cursor.id])?,
        None => stmt.query([limit + 1])?,
    };
    let mut entries = Vec::with_capacity(limit as usize);
    while entries.len() < limit as usize {
        let Some(row) = rows.next()? else { break };
        let unavailable =
            if row.get::<_, editions::EditionStatus>(11)? == editions::EditionStatus::Ok {
                unavailable(row.get(17)?, row.get(12)?)
            } else {
                Some(Unavailable::Missing)
            };
        entries.push(HistoryEntry {
            session_count: row.get(18)?,
            session_id: row.get(0)?,
            edition_id: row.get(1)?,
            work_id: row.get(2)?,
            title: row.get(3)?,
            started_at: row.get(4)?,
            ended_at: row.get(5)?,
            start_page: row.get(6)?,
            end_page: row.get(7)?,
            max_page: row.get(8)?,
            page_count: row.get(9)?,
            pages_turned: row.get(10)?,
            available: unavailable.is_none(),
            unavailable,
            cover_rev: crate::thumbs::page_cover_rev(
                thumbs::cover_rev(
                    editions::fingerprint(row, 15, 16)?,
                    row.get(13)?,
                    row.get(14)?,
                    opts.thumb_size,
                    opts.thumb_quality as u8,
                ),
                crate::thumbs::cover_page(&view, row.get(1)?, row.get(19)?)?,
            ),
        });
    }
    let next = if rows.next()?.is_some() {
        entries.last().map(|entry| HistoryCursor {
            ended_at: entry.ended_at,
            id: entry.session_id,
        })
    } else {
        None
    };
    Ok(HistoryPage { entries, next })
}

/// 在写事务内删除指定会话所属作品的全部历史，忽略未找到的 ID。
pub fn delete(tx: &Transaction<'_>, session_ids: &[i64]) -> Result<(), DbError> {
    if !(1..=10_000).contains(&session_ids.len()) {
        return Err(DbError::InvalidArgument("每次须删除 1 至 10000 条历史记录"));
    }
    tx.execute(
        "DELETE FROM reading_sessions WHERE edition_id IN (SELECT id FROM editions WHERE work_id IN (SELECT e.work_id FROM reading_sessions s JOIN editions e ON s.edition_id=e.id JOIN json_each(?1) j ON j.value=s.id))",
        [serde_json::json!(session_ids).to_string()],
    )?;
    Ok(())
}

/// 仅删除指定阅读会话，保留同作品的其他会话和进度。重复删除无副作用。
pub fn delete_session(tx: &Transaction<'_>, session_id: i64) -> Result<(), DbError> {
    tx.execute("DELETE FROM reading_sessions WHERE id=?1", [session_id])?;
    Ok(())
}

/// 在写事务内清空会话历史。
pub fn clear(tx: &Transaction<'_>) -> Result<(), DbError> {
    tx.execute("DELETE FROM reading_sessions", [])?;
    Ok(())
}
