//! 广告指纹、人工决定与只读页面检查。
use crate::{
    db::{
        repo::{
            duplicates,
            editions::{self, Edition},
            jobs, normalize, EditionId, JobId, VolumeId,
        },
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
    jobs::{now_ms, JobContext, JobError, JobKind, JobResource, JobSpec, JobTarget},
    pages::{
        read_raw_page, read_raw_page_cached, CatalogCache, EditionLocation, PageError, PageRead,
        RawPage,
    },
    thumbs::{
        cover_rev,
        render::{dhash, page_rgb},
    },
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

/// 用原始页字节校验身份，与用于相似匹配的感知指纹分开。
pub fn page_content_hash(bytes: &[u8]) -> String {
    format!("{:016x}", twox_hash::XxHash3_64::oneshot(bytes))
}

/// 手工标记会覆盖此前对此页的否决。
pub fn mark(
    tx: &Transaction,
    id: EditionId,
    page: u32,
    hash: i64,
    name: &str,
    content_hash: &str,
) -> Result<Vec<u32>, DbError> {
    let before = pages(tx, id)?;
    let signature = remember(tx, hash, group(tx, id)?, Some(id), Some(page))?;
    tx.execute(
        "DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2",
        params![id, page],
    )?;
    tx.execute(
        "INSERT INTO page_marks VALUES(?1,?2,'ad','manual',?3,?4,NULL,?5,?6)",
        params![id, page, now_ms(), signature, name, content_hash],
    )?;
    tx.execute("UPDATE editions SET ad_rev=NULL WHERE id=?1", [id])?;
    refresh_cover(tx, id, &before)
}

/// 取消人工决定，或永久否决此页的自动判断。
pub fn unmark(tx: &Transaction, id: EditionId, page: u32) -> Result<Vec<u32>, DbError> {
    let before = pages(tx, id)?;
    tx.execute("INSERT OR IGNORE INTO page_marks SELECT edition_id,page_index,'not_ad','manual',?3,NULL,NULL,page_name,page_hash FROM page_marks
    WHERE edition_id=?1 AND page_index=?2 AND kind='ad' AND source='auto'",params![id,page,now_ms()])?;
    tx.execute(
        "DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2 AND kind='ad'",
        params![id, page],
    )?;
    tx.execute("UPDATE editions SET ad_rev=NULL WHERE id=?1", [id])?;
    refresh_cover(tx, id, &before)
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
    let rows = stmt.query_map([], |r| Ok(job(r.get(0)?, r.get(1)?, 3)))?;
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

mod qr;
use std::collections::{BTreeMap, BTreeSet};

// 运行中的检查可能已经读取旧版本或旧指纹。保留它的任务 ID，另排一次最新检查。
pub(crate) fn enqueue_change(tx: &Transaction, task: &JobSpec, time: i64) -> Result<(), DbError> {
    tx.prepare_cached("UPDATE jobs SET dedupe_key=NULL WHERE kind='ad_check' AND state='running' AND dedupe_key=?1")?
        .execute([&task.dedupe_key])?;
    jobs::enqueue(tx, task, time)?;
    Ok(())
}

pub(crate) fn job(id: EditionId, volume: VolumeId, priority: u8) -> JobSpec {
    JobSpec {
        kind: JobKind::AdCheck,
        priority,
        resource: JobResource::Io(volume),
        target: Some(JobTarget::Edition(id)),
        dedupe_key: Some(format!("ad_check:{}", id.0)),
        payload: None,
        max_attempts: 1,
        not_before: None,
    }
}

/// 复用重复作品页的分组算法，在写事务外读取封面和分组。
pub fn related(
    db: &LibraryDb,
    thumbs: &ThumbsDb,
    id: EditionId,
) -> Result<BTreeSet<EditionId>, DbError> {
    if !db.read(enabled)? {
        return Ok(BTreeSet::new());
    }
    Ok(duplicates::list(db, thumbs, None, true)?
        .into_iter()
        .filter(|g| g.members.iter().any(|m| m.id == id))
        .flat_map(|g| g.members.into_iter().map(|m| m.id))
        .collect())
}

/// 与手工标记在同一事务排队，已有任务直接提升优先级。
pub fn enqueue_related(
    tx: &Transaction,
    id: EditionId,
    related: &BTreeSet<EditionId>,
) -> Result<(), DbError> {
    if !enabled(tx)? {
        return Ok(());
    }
    let ids = related.iter().map(|i| i.0).collect::<Vec<_>>();
    let mut stmt = tx.prepare(
        "SELECT e.id,r.volume_id FROM editions e JOIN roots r ON r.id=e.root_id
      WHERE e.status='ok' AND e.id<>?1 AND (e.work_id=(SELECT work_id FROM editions WHERE id=?1)
      OR e.id IN (SELECT value FROM json_each(?2)))",
    )?;
    for task in stmt.query_map(params![id, serde_json::json!(ids).to_string()], |r| {
        Ok(job(r.get(0)?, r.get(1)?, 2))
    })? {
        enqueue_change(tx, &task?, now_ms())?;
    }
    Ok(())
}

/// 二维码开关默认开启。
pub fn qr_enabled(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM settings WHERE key='ads.qr' AND value='false')",
        [],
        |r| r.get(0),
    )?)
}

/// 保存二维码检查偏好。
pub fn enable_qr(tx: &Transaction, value: bool) -> Result<(), DbError> {
    tx.execute(
        "INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES('ads.qr',?1,?2)",
        params![value.to_string(), now_ms()],
    )?;
    Ok(())
}

/// 读取详情页标记原因。
pub fn reasons(conn: &Connection, id: EditionId) -> Result<Vec<(u32, String)>, DbError> {
    let mut stmt=conn.prepare("SELECT page_index,coalesce(reason,'manual') FROM page_marks WHERE edition_id=?1 AND kind='ad' ORDER BY page_index")?;
    let rows = stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[derive(Clone, Copy)]
struct Evidence {
    hash: i64,
    z: bool,
    qr: Option<bool>,
}
#[derive(PartialEq, Hash)]
struct Rules {
    qr: bool,
    signatures: Vec<(i64, i64)>,
    manual: BTreeMap<u32, bool>,
    identities: BTreeMap<u32, (String, String)>,
}
impl Rules {
    fn load(conn: &Connection, id: EditionId) -> Result<Self, DbError> {
        let signatures = conn
            .prepare(
                "SELECT id,hash FROM ad_signatures ORDER BY (group_tag_id=?1) IS TRUE DESC,id",
            )?
            .query_map([group(conn, id)?], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut manual = BTreeMap::new();
        let mut identities = BTreeMap::new();
        let mut stmt=conn.prepare("SELECT page_index,kind='ad',page_name,page_hash FROM page_marks WHERE edition_id=?1 AND source='manual'")?;
        let mut rows = stmt.query([id])?;
        while let Some(row) = rows.next()? {
            let p = row.get(0)?;
            manual.insert(p, row.get(1)?);
            if let (Some(name), Some(hash)) = (row.get(2)?, row.get(3)?) {
                identities.insert(p, (name, hash));
            }
        }
        Ok(Self {
            identities,
            qr: qr_enabled(conn)?,
            signatures,
            manual,
        })
    }
    fn signature(&self, hash: i64) -> Option<i64> {
        self.signatures
            .iter()
            .find(|(_, h)| (hash ^ h).count_ones() <= 5)
            .map(|s| s.0)
    }
}

type Hits = BTreeMap<u32, (&'static str, Option<i64>)>;

fn runs(tail: std::ops::Range<u32>, manual: &BTreeMap<u32, bool>, hits: &mut Hits) {
    let ad = |p: &u32| {
        manual
            .get(p)
            .copied()
            .unwrap_or_else(|| hits.contains_key(p))
    };
    let direct = tail.clone().filter(ad).collect::<BTreeSet<_>>();
    let mut pair = false;
    for p in tail.clone() {
        let prev = p > tail.start && direct.contains(&(p - 1));
        pair |= prev && direct.contains(&p);
        if !manual.contains_key(&p) && (pair || (prev && direct.contains(&(p + 1)))) {
            hits.entry(p).or_insert(("run", None));
        }
    }
}

fn check_page(
    location: &EditionLocation,
    page: u32,
    catalog: &CatalogCache,
) -> Result<RawPage, PageError> {
    if location.format == editions::EditionFormat::Folder {
        return read_raw_page(location, page, PageRead::Full);
    }
    // 只复用本次检查的归档页表。每页仍完整读取并校验，失败后重新建表。
    let result = read_raw_page_cached(location, page, PageRead::Full, catalog);
    if result.is_err() {
        catalog.clear();
    }
    result
}

/// 前 3 页和末尾 10 页各算一次指纹，仅在尾部倒序探测二维码。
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
    // 指纹存在时封面 rev 会忽略时间和大小。广告检查还需感知改名和页数变化。
    let rev = format!(
        "{rev}:{}:{}:{count}",
        edition.file.size_bytes, edition.file.mtime_ns
    );
    let first = count.min(3);
    let tail = first.max(count.saturating_sub(10))..count;
    let rules = db.read(|conn| Rules::load(conn, id))?;
    // 即使版本修订号相同也要复核人工决定，包括首尾探测范围之外的页。
    let catalog = CatalogCache::default();
    let mut manual = rules.manual.clone();
    for (&p, (name, hash)) in &rules.identities {
        if ctx.is_some_and(JobContext::is_cancelled) {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let stale = if p >= count {
            true
        } else {
            match check_page(location, p, &catalog) {
                Ok(raw) => raw.name != *name || page_content_hash(&raw.bytes) != *hash,
                Err(PageError::OutOfRange) => true,
                // 无法核实人工决定时保留原有状态，避免它为连续规则提供证据。
                Err(e) => return Err(JobError::Code(e.code())),
            }
        };
        if stale {
            manual.remove(&p);
        }
    }
    use std::hash::{Hash, Hasher};
    let mut key = twox_hash::XxHash3_64::new();
    rules.hash(&mut key);
    let checked = format!("{rev}:{:016x}", key.finish());
    if ctx.is_none()
        && manual == rules.manual
        && db.read(|conn| {
            Ok(conn.query_row(
                "SELECT ad_rev IS ?2 FROM editions WHERE id=?1",
                params![id, checked],
                |r| r.get::<_, bool>(0),
            )?)
        })?
    {
        return Ok(db.read(|conn| pages(conn, id))?);
    }
    let cached = thumbs.read(|conn| {
        let mut stmt = conn.prepare_cached(
            "SELECT page_index, hash, starts_z, qr, rev FROM page_hashes
             WHERE edition_id=?1 AND starts_z IS NOT NULL",
        )?;
        let rows = stmt.query_map([id], |r| {
            Ok((
                r.get(0)?,
                (
                    r.get::<_, String>(4)?,
                    Evidence {
                        hash: r.get(1)?,
                        z: r.get(2)?,
                        qr: r.get(3)?,
                    },
                ),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<BTreeMap<u32, _>>>()?)
    })?;
    let mut hits = Hits::new();
    let mut fresh = Vec::new();
    let mut identities = BTreeMap::new();
    let mut failure = None;
    let mut unreadable = Vec::new();
    let mut names = false;
    let mut normal = 0;
    for p in (0..first).chain(tail.clone().rev()) {
        if ctx.is_some_and(JobContext::is_cancelled) {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let probe = p >= first && normal < 3 && !manual.contains_key(&p);
        let need_qr = |e: Evidence| {
            probe
                && rules.qr
                && e.qr.is_none()
                && !(names && e.z)
                && rules.signature(e.hash).is_none()
        };
        // 只复用同一页字节和文件名对应的识别结果，避免给旧命中补上新图的证明。
        let decoded = check_page(location, p, &catalog)
            .map_err(|e| e.code())
            .and_then(|raw| {
                let hash = page_content_hash(&raw.bytes);
                let z = raw
                    .name
                    .rsplit(['/', '\\'])
                    .next()
                    .is_some_and(|s| s.starts_with(['z', 'Z']));
                let page_rev = format!("{rev}:{hash}:{z}");
                identities.insert(p, (raw.name, hash));
                if let Some((_, e)) = cached
                    .get(&p)
                    .filter(|(r, e)| r == &page_rev && !need_qr(*e))
                {
                    return Ok(*e);
                }
                let image = page_rgb(&raw.bytes).map_err(|e| e.code())?;
                let hash = dhash(image::DynamicImage::ImageLuma8(image::imageops::grayscale(
                    &image,
                )));
                let mut e = Evidence { hash, z, qr: None };
                if need_qr(e) {
                    e.qr = Some(qr::detect(&image));
                }
                fresh.push((p, page_rev, e));
                Ok(e)
            });
        let evidence = match decoded {
            Ok(v) => v,
            Err(code) => {
                failure = Some(code);
                unreadable.push(p);
                // 早停后仍读指纹，解码失败不能重新开启探测。人工否决无需解码。
                if p >= first && normal < 3 {
                    if manual.get(&p) == Some(&false) {
                        normal += 1;
                    } else {
                        normal = 0;
                    }
                }
                continue;
            }
        };
        if p == 0 {
            names = !evidence.z;
        }
        if !manual.contains_key(&p) {
            if let Some(sig) = rules.signature(evidence.hash) {
                hits.insert(p, ("signature", Some(sig)));
            } else if probe && names && evidence.z {
                hits.insert(p, ("filename", None));
            } else if probe && rules.qr && evidence.qr == Some(true) {
                hits.insert(p, ("qr", None));
            }
        }
        if p >= first && normal < 3 {
            if manual
                .get(&p)
                .copied()
                .unwrap_or_else(|| hits.contains_key(&p))
            {
                normal = 0
            } else {
                normal += 1
            }
        }
    }
    runs(tail, &manual, &mut hits);
    if !fresh.is_empty() {
        thumbs.write(move |tx| {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO page_hashes(edition_id,page_index,rev,hash,starts_z,qr)
                 VALUES(?1,?2,?3,?4,?5,?6)",
            )?;
            for (p, rev, e) in fresh {
                stmt.execute(params![id, p, rev, e.hash, e.z, e.qr])?;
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
            || Rules::load(tx, id)? != rules
        {
            return pages(tx, id);
        }
        let before = pages(tx, id)?;
        for p in rules.manual.keys().filter(|p| !manual.contains_key(p)) {
            tx.execute(
                "DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2 AND source='manual'",
                params![id, p],
            )?;
        }
        let old = tx
            .prepare("SELECT page_index FROM page_marks WHERE edition_id=?1 AND source='auto'")?
            .query_map([id], |r| r.get::<_, u32>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for p in old {
            if !hits.contains_key(&p) && !unreadable.contains(&p) {
                tx.execute("DELETE FROM page_marks WHERE edition_id=?1 AND page_index=?2 AND source='auto'",params![id,p])?;
            }
        }
        for (p, (reason, sig)) in hits {
            let Some((name, hash)) = identities.get(&p) else {
                continue;
            };
            tx.execute("INSERT INTO page_marks VALUES(?1,?2,'ad','auto',?3,?4,?5,?6,?7)
                ON CONFLICT DO UPDATE SET created_at=excluded.created_at,signature_id=excluded.signature_id,
                reason=excluded.reason,page_name=excluded.page_name,page_hash=excluded.page_hash
                WHERE signature_id IS NOT ?4 OR reason IS NOT ?5 OR page_name IS NOT ?6 OR page_hash IS NOT ?7",
                params![id,p,now_ms(),sig,reason,name,hash])?;
        }
        tx.execute(
            "UPDATE editions SET ad_rev=?2 WHERE id=?1",
            params![
                id,
                (failure.is_none() && manual == rules.manual).then_some(checked)
            ],
        )?;
        refresh_cover(tx, id, &before)
    };
    if let Some(ctx) = ctx {
        let result = ctx.write_unless_cancelled(publish)?;
        if let Some(code) = failure {
            return Err(JobError::Code(code));
        }
        Ok(result)
    } else {
        Ok(db.write(publish)?)
    }
}

// 标记变化不改变文件指纹，显式刷新受影响的封面。
fn refresh_cover(tx: &Transaction, id: EditionId, before: &[u32]) -> Result<Vec<u32>, DbError> {
    let after = pages(tx, id)?;
    if before == after {
        return Ok(after);
    }
    let count = tx.query_row("SELECT page_count FROM editions WHERE id=?", [id], |r| {
        r.get(0)
    })?;
    if crate::thumbs::first_content(before, count) != crate::thumbs::first_content(&after, count) {
        enqueue_cover(tx, id)?;
    }
    Ok(after)
}
pub(crate) fn enqueue_cover(tx: &Transaction, id: EditionId) -> Result<(), DbError> {
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind='cover' AND state='queued'
         AND target_kind='edition' AND target_id=?)",
        [id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(());
    }
    let volume = tx.query_row(
        "SELECT r.volume_id FROM editions e JOIN roots r ON r.id=e.root_id WHERE e.id=?",
        [id],
        |r| r.get(0),
    )?;
    // 当前任务可能已完成最后一次源校验，广告变动需要独立的后续任务。
    let mut job = crate::thumbs::cover_job(id, volume, 2);
    job.dedupe_key = None;
    jobs::enqueue(tx, &job, now_ms())?;
    Ok(())
}

// 两页共用一次完整建表；坏页仍须校验 CRC，之后不得沿用旧表。
#[test]
fn check_page_reuses_archive_until_read_failure() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Cursor, Write};
    let dir = tempfile::tempdir()?;
    let location = EditionLocation {
        path: dir.path().join("book.cbz"),
        format: editions::EditionFormat::Cbz,
    };
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for page in 0..3 {
        writer.start_file(
            format!("{page}.jpg"),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )?;
        writer.write_all(&[page; 16])?;
    }
    let mut bytes = writer.finish()?.into_inner();
    let offset = bytes.windows(16).position(|b| b == [2; 16]).unwrap();
    bytes[offset] ^= 1;
    std::fs::write(&location.path, bytes)?;

    let catalog = CatalogCache::default();
    for page in 0..2 {
        assert_eq!(
            check_page(&location, page, &catalog)?.bytes,
            [page as u8; 16]
        );
    }
    assert_eq!(catalog.parse_count(), 1);
    assert!(matches!(
        check_page(&location, 2, &catalog),
        Err(PageError::Corrupt)
    ));
    assert_eq!(catalog.parse_count(), 1);
    assert_eq!(check_page(&location, 0, &catalog)?.bytes, [0; 16]);
    assert_eq!(catalog.parse_count(), 2);
    Ok(())
}
