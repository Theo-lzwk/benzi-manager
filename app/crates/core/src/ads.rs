//! 广告指纹、人工决定与只读页面检查。
use crate::{
    db::{
        repo::{
            editions::{self, Edition},
            normalize, EditionId, JobId,
        },
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
    jobs::{now_ms, JobContext, JobError, JobKind, JobResource, JobSpec, JobTarget},
    pages::{read_raw_page, EditionLocation, PageRead},
    thumbs::{cover_rev, page_hash},
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

/// 设置页的指纹摘要。命中数只统计仍有效的自动标记。
pub struct Signature {
    pub id: i64,
    pub group: Option<String>,
    pub sample: Option<EditionId>,
    pub page: Option<u32>,
    pub created: i64,
    pub hits: u32,
}

/// 未设置时默认开启。
pub fn enabled(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM settings WHERE key='ads.enabled' AND value='false')",
        [],
        |r| r.get(0),
    )?)
}

/// 保存打开阅读器时的检查偏好。
pub fn enable(tx: &Transaction, enabled: bool) -> Result<(), DbError> {
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES('ads.enabled',?1,?2)",
        params![enabled.to_string(), now_ms()],
    )?;
    Ok(())
}

/// 按创建顺序列出指纹。
pub fn signatures(conn: &Connection) -> Result<Vec<Signature>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT s.id,t.name,s.sample_edition_id,s.sample_page,s.created_at,
    (SELECT count(*) FROM page_marks m WHERE m.signature_id=s.id AND m.source='auto')
    FROM ad_signatures s LEFT JOIN tags t ON t.id=s.group_tag_id ORDER BY s.id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Signature {
            id: r.get(0)?,
            group: r.get(1)?,
            sample: r.get(2)?,
            page: r.get(3)?,
            created: r.get(4)?,
            hits: r.get(5)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 仅移除指纹，自动判断在下次检查时刷新。
pub fn delete(tx: &Transaction, id: i64) -> Result<(), DbError> {
    tx.execute("DELETE FROM ad_signatures WHERE id=?1", [id])?;
    Ok(())
}

/// 返回原始的零基页码。
pub fn pages(conn: &Connection, id: EditionId) -> Result<Vec<u32>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT page_index FROM page_marks WHERE edition_id=?1 AND kind='ad' ORDER BY page_index",
    )?;
    let rows = stmt.query_map([id], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn group(conn: &Connection, id: EditionId) -> Result<Option<i64>, DbError> {
    Ok(conn
        .query_row(
            "SELECT t.id FROM editions e JOIN work_tags w ON e.work_id=w.work_id
         JOIN tags t ON t.id=w.tag_id WHERE e.id=?1 AND t.namespace='group'
         ORDER BY w.confirmed DESC,t.id LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()?)
}

fn remember(
    tx: &Transaction,
    hash: i64,
    tag: Option<i64>,
    sample: Option<EditionId>,
    page: Option<u32>,
) -> Result<i64, DbError> {
    if let Some(id) = tx
        .query_row(
            "SELECT id FROM ad_signatures WHERE hash=?1 AND group_tag_id IS ?2",
            params![hash, tag],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        if sample.is_some() {
            tx.execute(
                "UPDATE ad_signatures SET sample_edition_id=?2,sample_page=?3
                 WHERE id=?1 AND sample_edition_id IS NULL",
                params![id, sample, page],
            )?;
        }
        return Ok(id);
    }
    tx.execute(
        "INSERT INTO ad_signatures(hash,group_tag_id,sample_edition_id,sample_page,created_at)
         VALUES(?1,?2,?3,?4,?5)",
        params![hash, tag, sample, page, now_ms()],
    )?;
    Ok(tx.last_insert_rowid())
}

/// 手工标记会覆盖此前对此页的否决。
pub fn mark(tx: &Transaction, id: EditionId, page: u32, hash: i64) -> Result<Vec<u32>, DbError> {
    let signature = remember(tx, hash, group(tx, id)?, Some(id), Some(page))?;
    tx.execute(
        "DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2",
        params![id, page],
    )?;
    tx.execute(
        "INSERT INTO page_marks VALUES(?1,?2,'ad','manual',?3,?4)",
        params![id, page, now_ms(), signature],
    )?;
    pages(tx, id)
}

/// 取消人工决定，或永久否决此页的自动判断。
pub fn unmark(tx: &Transaction, id: EditionId, page: u32) -> Result<Vec<u32>, DbError> {
    tx.execute("INSERT OR IGNORE INTO page_marks SELECT edition_id,page_index,'not_ad','manual',?3,NULL FROM page_marks
    WHERE edition_id=?1 AND page_index=?2 AND kind='ad' AND source='auto'",params![id,page,now_ms()])?;
    tx.execute(
        "DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2 AND kind='ad'",
        params![id, page],
    )?;
    pages(tx, id)
}

#[derive(Serialize, Deserialize)]
struct Archive {
    version: u8,
    signatures: Vec<Entry>,
}
#[derive(Serialize, Deserialize)]
struct Entry {
    hash: i64,
    group: Option<String>,
}

/// 在 Rust 侧直接序列化，避免 JavaScript 舍入 64 位整数。
pub fn export(conn: &Connection) -> Result<String, DbError> {
    let mut stmt=conn.prepare("SELECT s.hash,t.name FROM ad_signatures s LEFT JOIN tags t ON t.id=s.group_tag_id ORDER BY s.id")?;
    let signatures = stmt
        .query_map([], |r| {
            Ok(Entry {
                hash: r.get(0)?,
                group: r.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    serde_json::to_string(&Archive {
        version: 1,
        signatures,
    })
    .map_err(|_| DbError::InvalidArgument("指纹无法序列化"))
}

/// 按规范化的汉化组名合并，不新建标签。
pub fn import(tx: &Transaction, json: &str) -> Result<(), DbError> {
    let archive: Archive =
        serde_json::from_str(json).map_err(|_| DbError::InvalidArgument("无效的指纹库"))?;
    if archive.version != 1 {
        return Err(DbError::InvalidArgument("不支持的指纹库版本"));
    }
    for entry in archive.signatures {
        let tag = tx
            .query_row(
                "SELECT id FROM tags WHERE namespace='group' AND name_norm=?1",
                [entry.group.map(|s| normalize(s.trim()))],
                |r| r.get(0),
            )
            .optional()?;
        remember(tx, entry.hash, tag, None, None)?;
    }
    Ok(())
}

/// 每个版本独立排队，暂停后不会继续领取下一本。
pub fn jobs(conn: &Connection) -> Result<Vec<JobSpec>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT e.id,r.volume_id FROM editions e JOIN roots r ON r.id=e.root_id
         WHERE e.status='ok'",
    )?;
    let rows = stmt.query_map([], |r| {
        let id: EditionId = r.get(0)?;
        Ok(JobSpec {
            kind: JobKind::AdCheck,
            priority: 3,
            resource: JobResource::Io(r.get(1)?),
            target: Some(JobTarget::Edition(id)),
            dedupe_key: Some(format!("ad_check:{}", id.0)),
            payload: None,
            max_attempts: 1,
            not_before: None,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 整批取消待领取的版本，返回需通知调度器的运行中任务。
pub fn cancel(tx: &Transaction) -> Result<Vec<JobId>, DbError> {
    tx.execute(
        "UPDATE jobs SET state='cancelled',updated_at=?1,finished_at=?1
         WHERE kind='ad_check' AND state='queued'",
        [now_ms()],
    )?;
    let mut stmt = tx.prepare("SELECT id FROM jobs WHERE kind='ad_check' AND state='running'")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    let ids = rows.collect::<rusqlite::Result<Vec<JobId>>>()?;
    for id in &ids {
        crate::db::repo::jobs::request_cancel(tx, *id, now_ms())?;
    }
    Ok(ids)
}

/// 读取首三尾五，重复页只读一次。解码和文件访问均在写事务之外。
pub fn check(
    db: &LibraryDb,
    thumbs: &ThumbsDb,
    edition: Edition,
    location: &EditionLocation,
    ctx: Option<&JobContext>,
) -> Result<Vec<u32>, JobError> {
    let id = edition.id;
    let count = u32::try_from(edition.file.page_count)
        .map_err(|_| JobError::Code(ErrorCode::InvalidArgument))?;
    let settings = db.read(crate::db::repo::settings::get)?;
    let rev = cover_rev(
        edition.fingerprint,
        edition.file.size_bytes,
        edition.file.mtime_ns,
        settings.thumb_size,
        settings.thumb_quality as u8,
    );
    let first = count.min(3);
    let mut hashes = thumbs.read(|conn| {
        let mut stmt = conn.prepare_cached(
            "SELECT hash FROM page_hashes WHERE edition_id=?1 AND page_index=?2 AND rev=?3",
        )?;
        let mut hashes = Vec::new();
        for page in (0..first).chain(first.max(count.saturating_sub(5))..count) {
            let hash: Option<i64> = stmt
                .query_row(params![id, page, rev], |r| r.get(0))
                .optional()?;
            hashes.push((page, hash));
        }
        Ok(hashes)
    })?;
    let mut fresh = Vec::new();
    let mut failure = None;
    for (page, hash) in &mut hashes {
        if ctx.is_some_and(JobContext::is_cancelled) {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        if hash.is_none() {
            match read_raw_page(location, *page, PageRead::Full)
                .map_err(|e| e.code())
                .and_then(|raw| page_hash(&raw.bytes).map_err(|e| e.code()))
            {
                Ok(value) => {
                    fresh.push((*page, value));
                    *hash = Some(value);
                }
                Err(code) => failure = Some(code),
            }
        }
    }
    if !fresh.is_empty() {
        thumbs.write(move |tx| {
            let mut stmt =
                tx.prepare_cached("INSERT OR REPLACE INTO page_hashes VALUES(?1,?2,?3,?4)")?;
            for (page, hash) in fresh {
                stmt.execute(params![id, page, rev, hash])?;
            }
            Ok(())
        })?;
    }
    let publish = move |tx: &Transaction<'_>| {
        let current = editions::get(tx, id)?.ok_or(DbError::NotFound)?;
        if current.file != edition.file
            || current.location != edition.location
            || current.fingerprint != edition.fingerprint
            || current.status != editions::EditionStatus::Ok
        {
            return pages(tx, id);
        }
        let mut stmt = tx.prepare(
            "SELECT id,hash FROM ad_signatures ORDER BY (group_tag_id=?1) IS TRUE DESC,id",
        )?;
        let signatures = stmt
            .query_map([group(tx, id)?], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // 单页临时读失败不应抹掉仍有关联指纹的判断。
        let unreadable = hashes
            .iter()
            .filter_map(|(page, hash)| hash.is_none().then_some(*page))
            .collect::<Vec<_>>();
        tx.execute(
            "DELETE FROM page_marks WHERE edition_id=?1 AND source='auto'
             AND (signature_id IS NULL OR page_index NOT IN (SELECT value FROM json_each(?2)))",
            params![id, serde_json::json!(unreadable).to_string()],
        )?;
        for (page, hash) in hashes {
            let Some(hash) = hash else { continue };
            if let Some((signature, _)) = signatures
                .iter()
                .find(|(_, h)| (hash ^ h).count_ones() <= 5)
            {
                tx.execute("INSERT INTO page_marks SELECT ?1,?2,'ad','auto',?3,?4
                     WHERE NOT EXISTS(SELECT 1 FROM page_marks WHERE edition_id=?1 AND page_index=?2)",params![id,page,now_ms(),signature])?;
            }
        }
        pages(tx, id)
    };
    match ctx {
        Some(ctx) => {
            let result = ctx.write_unless_cancelled(publish)?;
            if let Some(code) = failure {
                return Err(JobError::Code(code));
            }
            Ok(result)
        }
        None => Ok(db.write(publish)?),
    }
}
