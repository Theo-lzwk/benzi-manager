//! 版本、关联作品、卡片与阅读进度。

use super::{
    check_batch, check_dir, check_path, normalize, scans, tags::TagChip, text_enum, DirId,
    EditionId, RootId, ScanRunId, WorkId,
};
use crate::{
    error::{DbError, ErrorCode},
    query::search_fold,
};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

text_enum! {
    /// 版本载体。
    EditionFormat { Folder => "folder", Zip => "zip", Cbz => "cbz" }
}

text_enum! {
    /// 持久化的版本状态。离线状态由卷状态决定。
    EditionStatus { Ok => "ok", Missing => "missing", Unreadable => "unreadable" }
}

/// 版本指纹与算法编号。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fingerprint {
    pub bytes: [u8; 16],
    pub algorithm: i64,
}

/// 版本的相对位置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditionLocation {
    pub root_id: RootId,
    pub dir_id: Option<DirId>,
    pub rel_path: String,
    pub name: String,
}

/// 新入库或刷新时使用的文件信息。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditionFile {
    pub size_bytes: i64,
    pub mtime_ns: i64,
    pub page_count: i64,
    pub seen_scan_id: ScanRunId,
}

/// 新版本所需的信息。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewEdition {
    pub location: EditionLocation,
    pub format: EditionFormat,
    pub file: EditionFile,
    pub fingerprint: Option<Fingerprint>,
}

/// 主库中的一个版本。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edition {
    pub id: EditionId,
    pub work_id: WorkId,
    pub location: EditionLocation,
    pub format: EditionFormat,
    pub file: EditionFile,
    pub fingerprint: Option<Fingerprint>,
    pub fingerprint_at: Option<i64>,
    pub status: EditionStatus,
    pub missing_since: Option<i64>,
    pub error_code: Option<ErrorCode>,
    pub added_at: i64,
    pub updated_at: i64,
}

fn check_location(tx: &Transaction<'_>, location: &EditionLocation) -> Result<(), DbError> {
    check_path(&location.rel_path)?;
    check_dir(tx, location.root_id, location.dir_id)
}

/// 在写事务中插入至多 1,000 个版本及一对一作品，按输入顺序返回版本 ID。
pub fn insert_batch(
    tx: &Transaction<'_>,
    editions: &[NewEdition],
    now: i64,
) -> Result<Vec<EditionId>, DbError> {
    check_batch(editions)?;
    let mut add_work = tx.prepare_cached(
        "INSERT INTO works(title,title_norm,search_key,created_at,updated_at)
         VALUES (?1,?2,?3,?4,?4) RETURNING id",
    )?;
    let mut add_edition = tx.prepare_cached(
        "INSERT INTO editions(work_id,root_id,dir_id,rel_path,name,format,size_bytes,mtime_ns,
            page_count,fp,fp_algo,fp_at,added_at,updated_at,seen_scan_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?13,?14) RETURNING id",
    )?;
    editions
        .iter()
        .map(|new| {
            check_location(tx, &new.location)?;
            let work: WorkId = add_work.query_row(
                params![
                    new.location.name,
                    normalize(&new.location.name),
                    search_fold(&new.location.name),
                    now
                ],
                |r| r.get(0),
            )?;
            Ok(add_edition.query_row(
                params![
                    work,
                    new.location.root_id,
                    new.location.dir_id,
                    new.location.rel_path,
                    new.location.name,
                    new.format,
                    new.file.size_bytes,
                    new.file.mtime_ns,
                    new.file.page_count,
                    new.fingerprint.as_ref().map(|f| f.bytes.as_slice()),
                    new.fingerprint.map(|f| f.algorithm),
                    new.fingerprint.map(|_| now),
                    now,
                    new.file.seen_scan_id
                ],
                |r| r.get(0),
            )?)
        })
        .collect()
}

/// 一条版本的文件信息更新。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditionUpdate {
    pub id: EditionId,
    pub file: EditionFile,
}

/// 在写事务中刷新至多 1,000 个存在的版本，并将成功读取的版本恢复为正常状态。
pub fn update_batch(
    tx: &Transaction<'_>,
    updates: &[EditionUpdate],
    now: i64,
) -> Result<usize, DbError> {
    check_batch(updates)?;
    let mut stmt = tx.prepare_cached(
        "UPDATE editions SET size_bytes=?2,mtime_ns=?3,page_count=?4,seen_scan_id=?5,updated_at=?6,
         status='ok',missing_since=NULL,error_code=NULL WHERE id=?1",
    )?;
    let mut changed = 0;
    for update in updates {
        changed += stmt.execute(params![
            update.id,
            update.file.size_bytes,
            update.file.mtime_ns,
            update.file.page_count,
            update.file.seen_scan_id,
            now
        ])?;
    }
    Ok(changed)
}

/// 在写事务中将根中扫描序号早于本次的版本标记为失效。
pub fn mark_missing_unseen(
    tx: &Transaction<'_>,
    root: RootId,
    scan: ScanRunId,
    now: i64,
) -> Result<usize, DbError> {
    Ok(tx.execute(
        "UPDATE editions SET status='missing',missing_since=?3,updated_at=?3,error_code=NULL
         WHERE root_id=?1 AND seen_scan_id<?2 AND status<>'missing'",
        params![root, scan, now],
    )?)
}

/// 在写事务中将指定子树中的版本标记为失效，保留此前失效的时间。
pub fn mark_missing_subtree(
    tx: &Transaction<'_>,
    root: RootId,
    prefix: &str,
    now: i64,
) -> Result<usize, DbError> {
    check_path(prefix)?;
    Ok(tx.execute(
        "UPDATE editions SET status='missing',missing_since=?3,updated_at=?3,error_code=NULL
         WHERE root_id=?1 AND status<>'missing'
         AND (?2='' OR rel_path=?2 OR (rel_path>=?2||'/' AND rel_path<?2||'0'))",
        params![root, prefix, now],
    )?)
}

macro_rules! select_editions {
    ($clause:literal) => {
        concat!(
            "SELECT id,work_id,root_id,dir_id,rel_path,name,format,size_bytes,
             mtime_ns,page_count,seen_scan_id,fp,fp_algo,fp_at,status,missing_since,error_code,added_at,updated_at
             FROM editions ",
            $clause
        )
    };
}

pub(super) fn fingerprint(
    r: &Row<'_>,
    blob: usize,
    algorithm: usize,
) -> rusqlite::Result<Option<Fingerprint>> {
    let bytes: Option<[u8; 16]> = r.get(blob)?;
    let algorithm: Option<i64> = r.get(algorithm)?;
    Ok(bytes
        .zip(algorithm)
        .map(|(bytes, algorithm)| Fingerprint { bytes, algorithm }))
}

/// 仅清理索引。主版本由卡片查询按剩余版本选取，作品表不存版本指针。
pub fn prune_missing(tx: &Transaction<'_>, root: Option<RootId>) -> Result<(u64, u64), DbError> {
    let removed = match root {
        Some(id) => tx.execute(
            "DELETE FROM editions WHERE status='missing' AND root_id=?1",
            [id],
        )?,
        None => tx.execute("DELETE FROM editions WHERE status='missing'", [])?,
    };
    if removed == 0 {
        return Ok((0, 0));
    }
    let works = tx.execute(
        "DELETE FROM works WHERE NOT EXISTS (SELECT 1 FROM editions WHERE work_id=works.id)",
        [],
    )?;
    Ok((removed as u64, works as u64))
}

fn as_edition(r: &Row<'_>) -> rusqlite::Result<Edition> {
    Ok(Edition {
        id: r.get(0)?,
        work_id: r.get(1)?,
        location: EditionLocation {
            root_id: r.get(2)?,
            dir_id: r.get(3)?,
            rel_path: r.get(4)?,
            name: r.get(5)?,
        },
        format: r.get(6)?,
        file: EditionFile {
            size_bytes: r.get(7)?,
            mtime_ns: r.get(8)?,
            page_count: r.get(9)?,
            seen_scan_id: r.get(10)?,
        },
        fingerprint: fingerprint(r, 11, 12)?,
        fingerprint_at: r.get(13)?,
        status: r.get(14)?,
        missing_since: r.get(15)?,
        error_code: r.get(16)?,
        added_at: r.get(17)?,
        updated_at: r.get(18)?,
    })
}

/// 在读连接上按 ID 读取版本。
pub fn get(conn: &Connection, id: EditionId) -> Result<Option<Edition>, DbError> {
    Ok(conn
        .query_row(select_editions!("WHERE id=?1"), [id], as_edition)
        .optional()?)
}

/// 在读连接或现有写事务上查找相同算法和格式的失效版本，最近失效的排在最前。
pub fn find_missing(
    conn: &Connection,
    fp: Fingerprint,
    format: EditionFormat,
) -> Result<Vec<Edition>, DbError> {
    let mut stmt = conn.prepare_cached(select_editions!(
        "WHERE status='missing' AND fp=?1 AND fp_algo=?2 AND format=?3
         ORDER BY missing_since DESC,id DESC"
    ))?;
    let rows = stmt.query_map(
        params![fp.bytes.as_slice(), fp.algorithm, format],
        as_edition,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在写事务中关联最近失效的匹配版本，保留其 ID 和用户数据。
/// 有多个候选时，在新位置所属的扫描中记录冲突；无候选时返回空值。
pub fn relink(
    tx: &Transaction<'_>,
    new: &NewEdition,
    now: i64,
) -> Result<Option<EditionId>, DbError> {
    let Some(fp) = new.fingerprint else {
        return Ok(None);
    };
    let candidates = find_missing(tx, fp, new.format)?;
    let Some(previous) = candidates.first() else {
        return Ok(None);
    };
    check_location(tx, &new.location)?;
    tx.execute(
        "UPDATE editions SET root_id=?2,dir_id=?3,rel_path=?4,name=?5,size_bytes=?6,mtime_ns=?7,
         page_count=?8,seen_scan_id=?9,updated_at=?10,status='ok',missing_since=NULL,error_code=NULL
         WHERE id=?1",
        params![
            previous.id,
            new.location.root_id,
            new.location.dir_id,
            new.location.rel_path,
            new.location.name,
            new.file.size_bytes,
            new.file.mtime_ns,
            new.file.page_count,
            new.file.seen_scan_id,
            now
        ],
    )?;
    if candidates.len() > 1 {
        scans::append_issues(
            tx,
            new.file.seen_scan_id,
            &[scans::ScanIssue {
                rel_path: new.location.rel_path.clone(),
                code: ErrorCode::Conflict,
                detail: Some(format!(
                    "匹配到 {} 个失效版本，已关联最近失效的一项",
                    candidates.len()
                )),
            }],
        )?;
    }
    Ok(Some(previous.id))
}

/// 在写事务中写入或清空版本指纹及其算法和时间。
pub fn set_fingerprint(
    tx: &Transaction<'_>,
    id: EditionId,
    fp: Option<Fingerprint>,
    now: i64,
) -> Result<bool, DbError> {
    Ok(tx.execute(
        "UPDATE editions SET fp=?2,fp_algo=?3,fp_at=?4,updated_at=?5 WHERE id=?1",
        params![
            id,
            fp.as_ref().map(|fp| fp.bytes.as_slice()),
            fp.map(|fp| fp.algorithm),
            fp.map(|_| now),
            now
        ],
    )? != 0)
}

/// 已保存的阅读进度，页码从 0 开始。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    pub edition_id: EditionId,
    pub page: i64,
    pub page_count: i64,
    pub updated_at: i64,
}

/// 在写事务中保存版本的阅读进度。
pub fn set_progress(tx: &Transaction<'_>, progress: Progress) -> Result<(), DbError> {
    if progress.page < 0 || progress.page >= progress.page_count {
        return Err(DbError::InvalidArgument("阅读进度页码超出范围"));
    }
    tx.execute(
        "INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES (?1,?2,?3,?4)
         ON CONFLICT(edition_id) DO UPDATE SET page=excluded.page,page_count=excluded.page_count,
         updated_at=excluded.updated_at",
        params![
            progress.edition_id,
            progress.page,
            progress.page_count,
            progress.updated_at
        ],
    )?;
    Ok(())
}

/// 在读连接上读取版本的阅读进度。
pub fn get_progress(conn: &Connection, id: EditionId) -> Result<Option<Progress>, DbError> {
    Ok(conn
        .query_row(
            "SELECT page,page_count,updated_at FROM progress WHERE edition_id=?1",
            [id],
            |r| {
                Ok(Progress {
                    edition_id: id,
                    page: r.get(0)?,
                    page_count: r.get(1)?,
                    updated_at: r.get(2)?,
                })
            },
        )
        .optional()?)
}

/// 组装作品卡片所需的主库字段，封面版本号可用文件信息和缩略图设置计算。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CardFields {
    pub cover_page: u32,
    pub kind: String,
    pub work_id: WorkId,
    pub title: String,
    pub rating: Option<i64>,
    pub edition_id: EditionId,
    pub volume_id: super::VolumeId,
    pub format: EditionFormat,
    pub status: EditionStatus,
    pub file: EditionFile,
    pub fingerprint: Option<Fingerprint>,
    pub added_at: i64,
    pub progress: Option<Progress>,
    pub tags: Vec<TagChip>,
}

/// 在读连接上按输入顺序读取作品卡片数据，跳过不存在的作品。
/// 多版本时优先取正常版本，再按 ID 升序选择。
pub fn cards_by_work_ids(conn: &Connection, ids: &[WorkId]) -> Result<Vec<CardFields>, DbError> {
    cards(
        conn,
        &serde_json::json!(ids.iter().map(|id| id.0).collect::<Vec<_>>()).to_string(),
        true,
    )
}

/// 在读连接上按输入顺序读取指定版本的卡片数据，跳过不存在的版本。
pub fn cards_by_edition_ids(
    conn: &Connection,
    ids: &[EditionId],
) -> Result<Vec<CardFields>, DbError> {
    cards(
        conn,
        &serde_json::json!(ids.iter().map(|id| id.0).collect::<Vec<_>>()).to_string(),
        false,
    )
}

fn cards(conn: &Connection, ids: &str, by_work: bool) -> Result<Vec<CardFields>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT w.id,w.title,w.rating,e.id,e.format,e.status,e.size_bytes,e.mtime_ns,e.page_count,
         e.seen_scan_id,e.fp,e.fp_algo,e.added_at,p.page,p.page_count,p.updated_at,roots.volume_id,coalesce(w.kind,'comic')
         FROM json_each(?1) requested
         JOIN editions e ON e.id=CASE WHEN ?2
             THEN (SELECT id FROM editions WHERE work_id=requested.value ORDER BY (status='ok') DESC,id LIMIT 1)
             ELSE requested.value END
         JOIN works w ON w.id=e.work_id
         JOIN roots ON roots.id=e.root_id
         LEFT JOIN progress p ON p.edition_id=e.id ORDER BY requested.key",
    )?;
    let mut tags = conn.prepare_cached(
        "SELECT t.id,t.namespace,t.name,wt.source FROM work_tags wt JOIN tags t ON t.id=wt.tag_id
         WHERE wt.work_id=?1 ORDER BY (wt.source<>'manual'),
           CASE t.namespace WHEN 'author' THEN 0 WHEN 'circle' THEN 1 WHEN 'ip' THEN 2
             WHEN 'character' THEN 3 WHEN 'content' THEN 4 WHEN 'language' THEN 5
             WHEN 'group' THEN 6 WHEN 'attribute' THEN 7 WHEN 'source' THEN 8
             WHEN 'type' THEN 9 ELSE 10 END, t.id LIMIT 8",
    )?;
    let mut rows = stmt.query(params![ids, by_work])?;
    let mut result = Vec::new();
    while let Some(r) = rows.next()? {
        let work_id: WorkId = r.get(0)?;
        let edition_id = r.get(3)?;
        let progress = if let Some(page) = r.get(13)? {
            Some(Progress {
                edition_id,
                page,
                page_count: r.get(14)?,
                updated_at: r.get(15)?,
            })
        } else {
            None
        };
        let chips = tags
            .query_map([work_id], |row| {
                Ok(TagChip {
                    id: row.get(0)?,
                    namespace: row.get(1)?,
                    name: row.get(2)?,
                    source: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        result.push(CardFields {
            cover_page: crate::thumbs::cover_page(conn, edition_id, r.get(8)?)?,
            kind: r.get(17)?,
            work_id,
            edition_id,
            progress,
            volume_id: r.get(16)?,
            tags: chips,
            title: r.get(1)?,
            rating: r.get(2)?,
            format: r.get(4)?,
            status: r.get(5)?,
            file: EditionFile {
                size_bytes: r.get(6)?,
                mtime_ns: r.get(7)?,
                page_count: r.get(8)?,
                seen_scan_id: r.get(9)?,
            },
            fingerprint: fingerprint(r, 10, 11)?,
            added_at: r.get(12)?,
        });
    }
    Ok(result)
}
/// 按 ID 顺序查询作品的所有版本及它们所在的卷。
pub fn list_for_work(
    conn: &Connection,
    id: WorkId,
) -> Result<Vec<(Edition, super::VolumeId)>, DbError> {
    let mut statement = conn.prepare_cached(select_editions!("WHERE work_id=?1 ORDER BY id"))?;
    let mut volume = conn.prepare_cached("SELECT volume_id FROM roots WHERE id=?1")?;
    let mut rows = statement.query([id])?;
    let mut editions = Vec::new();
    while let Some(row) = rows.next()? {
        let edition = as_edition(row)?;
        let volume_id = volume.query_row([edition.location.root_id], |r| r.get(0))?;
        editions.push((edition, volume_id));
    }
    Ok(editions)
}

/// 列出主库中仍然存在的版本，包括标记为 missing 的版本。
pub fn list_ids(conn: &Connection) -> Result<Vec<EditionId>, DbError> {
    let mut statement = conn.prepare("SELECT id FROM editions")?;
    let rows = statement.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prune_missing_scopes_and_reselects_primary() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::LibraryDb::open(dir.path()).unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,1);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES(1,1,'a','a',1),(2,1,'b','b',1);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'a','a',1,1),(2,'b','b',1,1),(3,'c','c',1,1);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,
                 size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
             VALUES(1,1,1,'a','a','folder',1,1,1,'missing',1,1,1),
                   (2,2,2,'b','b','folder',1,1,1,'ok',1,1,1),
                   (3,1,1,'c','c','folder',1,1,1,'missing',1,1,1),
                   (4,3,2,'d','d','folder',1,1,1,'missing',1,1,1),
                   (5,1,2,'e','e','folder',1,1,1,'ok',1,1,1),
                   (6,2,2,'f','f','folder',1,1,1,'unreadable',1,1,1);",
            )?;
            assert_eq!(prune_missing(tx, Some(RootId(1)))?, (2, 0));
            assert_eq!(list_ids(tx)?.len(), 4);
            assert!(get(tx, EditionId(4))?.is_some());
            assert_eq!(
                cards_by_work_ids(tx, &[WorkId(1)])?[0].edition_id,
                EditionId(5)
            );
            assert_eq!(prune_missing(tx, Some(RootId(1)))?, (0, 0));
            assert_eq!(prune_missing(tx, None)?, (1, 1));
            assert_eq!(list_ids(tx)?.len(), 3);
            for id in [2, 5, 6] {
                assert!(get(tx, EditionId(id))?.is_some());
            }
            Ok(())
        })
        .unwrap();
    }
}
