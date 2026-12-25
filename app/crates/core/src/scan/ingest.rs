use super::{
    discover::{covered, Changes},
    issue,
    listing::*,
    now, root_available, ScanError, ScanMode, ScanOutcome, Session,
};
use crate::{
    db::{
        repo::{
            editions::{
                self, EditionFile, EditionFormat, EditionLocation, EditionStatus, Fingerprint,
                NewEdition,
            },
            folders::{Dir, DirKind, DirSnapshot},
            jobs,
            scans::ScanIssue,
            tags, DirId, EditionId, RootId, VolumeId, WorkId,
        },
        LibraryDb, MAX_BATCH_SIZE,
    },
    error::DbError,
    fingerprint::{folder_fp, hash_pages, FP_ALGO},
    pages::{list_folder_pages, mtime},
};
use rayon::prelude::*;
use rusqlite::{params, Transaction};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Clone)]
struct Old {
    id: EditionId,
    name: String,
    status: EditionStatus,
    format: EditionFormat,
    mtime: i64,
    bytes: i64,
    pages: i64,
    fp: Option<[u8; 16]>,
    algo: Option<i64>,
}
fn editions(db: &LibraryDb, root: RootId) -> Result<BTreeMap<String, Old>, DbError> {
    db.read(|c| {
        let mut q = c.prepare(
            "SELECT rel_path,id,status,format,mtime_ns,size_bytes,page_count,fp,fp_algo,name
             FROM editions WHERE root_id=?1",
        )?;
        let rows = q.query_map([root], |r| {
            Ok((
                r.get(0)?,
                Old {
                    id: r.get(1)?,
                    name: r.get(9)?,
                    status: r.get(2)?,
                    format: r.get(3)?,
                    mtime: r.get(4)?,
                    bytes: r.get(5)?,
                    pages: r.get(6)?,
                    fp: r.get(7)?,
                    algo: r.get(8)?,
                },
            ))
        })?;
        let editions = rows.collect::<rusqlite::Result<BTreeMap<String, _>>>()?;
        if editions.keys().any(|p| !valid(p)) {
            return Err(DbError::InvalidArgument("版本路径无效"));
        }
        Ok(editions)
    })
}
fn stop(s: &mut Session<'_>) -> bool {
    if s.cancelled() {
        s.summary.status = ScanOutcome::Cancelled;
        true
    } else {
        false
    }
}

pub(super) fn verify(s: &mut Session<'_>, ignore: &BTreeSet<String>) -> Result<(), ScanError> {
    let cancel = s.cancel;
    let base = &s.req.root_path;
    let root = s.req.root_id;
    let scope = s.req.subtree.as_deref().unwrap_or("");
    let all = editions(s.db, root)?
        .into_iter()
        .filter(|(p, e)| e.status == EditionStatus::Ok && within(p, scope) && !covered(ignore, p))
        .collect::<Vec<_>>();
    for chunk in all.chunks(256) {
        s.report("fingerprinting", Some(all.len()));
        if stop(s) {
            return Ok(());
        }
        let rows: Vec<_> = s.pool.install(|| {
            chunk
                .par_iter()
                .filter_map(|(p, old)| {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return None;
                    }
                    let path = base.join(p);
                    let result = (|| {
                        let path = fs::canonicalize(path)?;
                        if !path.starts_with(base) {
                            return Err(ScanError::OutsideRoot);
                        }
                        let (fp, bytes, pages) = if old.format == EditionFormat::Folder {
                            let mut pages = list_folder_pages(&path)?;
                            (
                                hash_pages(&path, &mut pages)?,
                                pages.iter().map(|p| p.size as i64).sum(),
                                pages.len() as i64,
                            )
                        } else {
                            let index = crate::pages::zip_index(&path)?;
                            (
                                crate::fingerprint::index_fp(&index),
                                index.file_size as i64,
                                index.pages.len() as i64,
                            )
                        };
                        Ok::<_, ScanError>((fp, bytes, pages, mtime(&fs::metadata(path)?)?))
                    })();
                    match result {
                        Ok((fp, bytes, pages, _))
                            if old.algo == Some(FP_ALGO)
                                && old.fp == Some(fp)
                                && old.bytes == bytes
                                && old.pages == pages =>
                        {
                            None
                        }
                        other => Some((p.clone(), old.id, other)),
                    }
                })
                .collect()
        });
        s.summary.stats.dirs_checked += chunk.len() as i64;
        let scan = s.summary.scan_id;
        s.check_volume()?;
        let volume = s.volume;
        let changed=s.write(move|tx|{
            let check_ads = crate::ads::enabled(tx)?;
            let mut changes=0;
            let mut issues=Vec::new();
            for (p,id,row) in rows{
                match row{
                    Ok((fp,size,pages,modified))=>{
                        tx.prepare_cached("UPDATE editions SET fp=?2,fp_algo=?3,fp_at=?4,updated_at=?4,size_bytes=?5,page_count=?6,mtime_ns=?7 WHERE id=?1")?
                            .execute(params![id,fp.as_slice(),FP_ALGO,now(),size,pages,modified])?;
                        invalidate_ads(tx,id)?;
                        if check_ads {
                            crate::ads::enqueue_change(tx, &crate::ads::job(id, volume, 3), now())?;
                        }
                        changes+=1;
                    }
                    Err(e)=>{
                        issues.push(issue(&p,e.code()));
                        if e.code()==crate::error::ErrorCode::CorruptFile { unreadable(tx,id,e.code())?; }
                    }
                }
            }
            crate::db::repo::scans::append_issues(tx,scan,&issues)?;
            Ok(changes)
        })?;
        s.summary.stats.editions_updated += changed;
    }
    if !stop(s) {
        root_available(s.req)?;
    }
    Ok(())
}

fn unreadable(
    tx: &Transaction<'_>,
    id: EditionId,
    code: crate::error::ErrorCode,
) -> Result<(), DbError> {
    tx.prepare_cached("UPDATE editions SET status='unreadable',error_code=?2,fp=NULL,fp_algo=NULL,fp_at=NULL WHERE id=?1")?.execute((id,code))?;
    Ok(())
}

#[derive(Clone)]
struct Item {
    new: NewEdition,
    old: Option<Old>,
    error: Option<crate::error::ErrorCode>,
    refresh: bool,
}

fn invalidate_ads(tx: &Transaction, id: EditionId) -> Result<(), DbError> {
    tx.prepare_cached("UPDATE editions SET ad_rev=NULL WHERE id=?1")?
        .execute([id])?;
    tx.prepare_cached("DELETE FROM page_marks WHERE edition_id=?1 AND source='auto'")?
        .execute([id])?;
    Ok(())
}

fn persist(
    tx: &Transaction<'_>,
    item: &Item,
    volume: VolumeId,
    time: i64,
    match_missing: bool,
    defer_fingerprints: bool,
    affected: &mut BTreeSet<WorkId>,
) -> Result<(i64, i64, i64), DbError> {
    let new = &item.new;
    let mut prior = item.old.as_ref();
    if let Some(old) = prior.filter(|e| e.status == EditionStatus::Missing) {
        // 失效版本只凭指纹认回；在写事务中读取当前指纹，包含后台刚提交的结果。
        let matched = if let Some(fp) = new.fingerprint {
            tx.prepare_cached(
                "SELECT format=?2 AND fp_algo IS ?3 AND fp IS ?4 FROM editions WHERE id=?1",
            )?
            .query_row(
                params![old.id, new.format, fp.algorithm, fp.bytes.as_slice()],
                |r| r.get::<_, bool>(0),
            )?
        } else {
            false
        };
        if !matched {
            // 唯一键要求让出原址。点目录不会被扫描，保留旧路径后缀供辨认；
            // 不访问磁盘，旧 ID、指纹和用户数据都能供日后重新关联。
            tx.prepare_cached("UPDATE editions SET dir_id=NULL,
                rel_path='.benzi-missing/' || id || CASE WHEN rel_path='' THEN '' ELSE '/' || rel_path END
                WHERE id=?1 AND status='missing'")?.execute([old.id])?;
            prior = None;
        }
    }
    let (id, counts) = if let Some(old) = prior {
        let f = new.file;
        let returning = old.status == EditionStatus::Missing;
        let content_changed = old.format != new.format
            || old.bytes != f.size_bytes
            || old.pages != f.page_count
            || new.fingerprint.is_some_and(|fp| Some(fp.bytes) != old.fp);
        if content_changed {
            invalidate_ads(tx, old.id)?;
        }
        let changed = old.status != EditionStatus::Ok
            || content_changed
            || old.mtime != f.mtime_ns
            || item.error.is_some();
        tx.prepare_cached("UPDATE editions SET dir_id=?2,format=?3,name=?4,size_bytes=?5,mtime_ns=?6,page_count=?7,
            seen_scan_id=?8,status='ok',missing_since=NULL,error_code=NULL,updated_at=CASE WHEN ?9 THEN ?10 ELSE updated_at END WHERE id=?1")?
            .execute(params![old.id,new.location.dir_id,new.format,new.location.name,f.size_bytes,f.mtime_ns,f.page_count,f.seen_scan_id,changed,time])?;
        if new.fingerprint.is_some() || item.refresh || old.format != new.format {
            editions::set_fingerprint(tx, old.id, new.fingerprint, time)?;
        }
        (
            old.id,
            (0, i64::from(changed && !returning), i64::from(returning)),
        )
    } else if let Some(id) = if match_missing && item.old.is_none() {
        editions::relink(tx, new, time)?
    } else {
        None
    } {
        (id, (0, 0, 1))
    } else {
        let ids = editions::insert_batch(tx, std::slice::from_ref(new), time)?;
        (*ids.first().ok_or(DbError::NotFound)?, (1, 0, 0))
    };
    if let Some(code) = item.error {
        unreadable(tx, id, code)?;
    } else if !defer_fingerprints
        && new.format == EditionFormat::Folder
        && new.fingerprint.is_none()
        && (item.old.is_none() || item.refresh)
    {
        jobs::enqueue(
            tx,
            &jobs::NewJob {
                kind: jobs::JobKind::Fingerprint,
                priority: 3,
                resource: jobs::JobResource::Io(volume),
                target: Some(jobs::JobTarget::Edition(id)),
                dedupe_key: Some(format!("fingerprint:{}", id.0)),
                payload: None,
                max_attempts: 3,
                not_before: None,
            },
            time,
        )?;
    }
    if counts != (0, 0, 0) && item.error.is_none() && crate::ads::enabled(tx)? {
        crate::ads::enqueue_change(tx, &crate::ads::job(id, volume, 3), time)?;
    }
    if counts.0 != 0 || counts.2 != 0 || prior.is_some_and(|old| old.name != new.location.name) {
        let work = tx
            .prepare_cached("SELECT work_id FROM editions WHERE id=?1")?
            .query_row([id], |row| row.get(0))?;
        affected.insert(work);
    }
    Ok(counts)
}

fn write_dirs(
    s: &mut Session<'_>,
    changes: &Changes,
    known: &BTreeMap<String, Dir>,
    ignored_dirs: &BTreeSet<String>,
) -> Result<BTreeMap<String, DirId>, ScanError> {
    let mut ids: BTreeMap<_, _> = known.iter().map(|(p, d)| (p.clone(), d.id)).collect();
    let root = s.req.root_id;
    let scan = s.summary.scan_id;
    let mut rows: Vec<_> = changes
        .listed
        .iter()
        .map(|(p, l)| {
            // 保留已发布的分类，重试时仍能识别多卷目录的分类变化。
            let previous = known.get(p).map(|d| &d.snapshot);
            DirSnapshot {
                root_id: root,
                rel_path: p.clone(),
                parent_id: None,
                mtime_ns: i64::MIN,
                kind: previous.map_or(l.kind, |d| d.kind),
                image_count: previous.map_or(l.images, |d| d.image_count),
                subdir_count: previous.map_or(l.children.len() as i64, |d| d.subdir_count),
                seen_scan_id: scan,
            }
        })
        .collect();
    // 保留 ignore 边界，解除规则时扫描器会检查该目录；规则生效期间父目录仍走快路径。
    for p in ignored_dirs {
        if !known.contains_key(p) {
            rows.push(DirSnapshot {
                root_id: root,
                rel_path: p.clone(),
                parent_id: None,
                mtime_ns: i64::MIN,
                kind: DirKind::Other,
                image_count: 0,
                subdir_count: 0,
                seen_scan_id: scan,
            });
        }
    }
    // 实时监控可能直接上报多层新目录。补齐父键，父快照保留待检查时间，不扫描旁支。
    let mut scope = s.req.subtree.as_deref().unwrap_or("");
    while !scope.is_empty() && !rows.is_empty() {
        scope = parent(scope);
        if ids.contains_key(scope) {
            break;
        }
        rows.push(DirSnapshot {
            root_id: root,
            rel_path: scope.into(),
            parent_id: None,
            mtime_ns: i64::MIN,
            kind: DirKind::Other,
            image_count: 0,
            subdir_count: 0,
            seen_scan_id: scan,
        });
    }
    rows.sort_unstable_by(|a, b| a.rel_path.cmp(&b.rel_path));
    // 父路径按字节排序总在子路径之前。本批新建父的 ID 在同一事务内传递。
    for chunk in rows.chunks(MAX_BATCH_SIZE) {
        s.report("ingesting", None);
        if stop(s) {
            break;
        }
        let batch = chunk.to_vec();
        let mut parents = BTreeMap::new();
        for d in &batch {
            let p = parent(&d.rel_path);
            if let Some(&id) = ids.get(p) {
                parents.insert(p.to_owned(), id);
            }
        }
        let added = s.write(move |tx| {
            let mut result = Vec::new();
            for mut d in batch {
                if !d.rel_path.is_empty() {
                    d.parent_id = Some(*parents.get(parent(&d.rel_path)).ok_or(DbError::NotFound)?);
                }
                let list = crate::db::repo::folders::upsert_dirs(tx, std::slice::from_ref(&d))?;
                let id = *list.first().ok_or(DbError::NotFound)?;
                parents.insert(d.rel_path.clone(), id);
                result.push((d.rel_path, id));
            }
            Ok(result)
        })?;
        ids.extend(added);
    }
    Ok(ids)
}

fn write_batch(s: &mut Session<'_>, items: &[Item], match_missing: bool) -> Result<(), ScanError> {
    let volume = s.volume;
    let time = now();
    s.report("ingesting", None);
    let batch = items.to_vec();
    let root = s.req.root_id;
    let (added, updated, relinked) = s.write(move |tx| {
        let mut total = (0, 0, 0);
        let mut affected = BTreeSet::new();
        let defer = crate::index_copy::pending(tx, root)?;
        for row in batch {
            let (a, u, r) = persist(tx, &row, volume, time, match_missing, defer, &mut affected)?;
            total.0 += a;
            total.1 += u;
            total.2 += r;
        }
        if !affected.is_empty() {
            jobs::enqueue_suggestions(tx, &affected.into_iter().collect::<Vec<_>>(), time)?;
        }
        Ok(total)
    })?;
    s.summary.stats.editions_added += added;
    s.summary.stats.editions_updated += updated;
    s.summary.stats.editions_relinked += relinked;
    Ok(())
}

fn folder_series(tx: &Transaction, work: WorkId) -> Result<Vec<i64>, DbError> {
    let mut q = tx.prepare_cached("SELECT series_id FROM work_series WHERE work_id=?1")?;
    let rows = q.query_map([work], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn prune_series(tx: &Transaction, ids: &[i64]) -> Result<(), DbError> {
    let mut q = tx.prepare_cached(
        "DELETE FROM series WHERE id=?1 AND source='folder'
         AND NOT EXISTS(SELECT 1 FROM work_series WHERE series_id=?1)",
    )?;
    for id in ids {
        q.execute([id])?;
    }
    Ok(())
}

// 目录时间不变时只打开历史零页包，不枚举同目录的正常版本。
fn recheck(s: &Session<'_>, rel: &str, format: EditionFormat) -> Result<Found, ScanError> {
    let path = s.req.root_path.join(rel);
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() || linked(&meta) || !fs::canonicalize(&path)?.starts_with(&s.req.root_path) {
        return Err(ScanError::OutsideRoot);
    }
    Ok(archive(
        &path,
        Found {
            path: rel.into(),
            format,
            bytes: meta.len() as i64,
            mtime: mtime(&meta)?,
            pages: 0,
            fp: None,
            error: None,
        },
        false,
    ))
}

pub(super) fn apply(
    s: &mut Session<'_>,
    mut changes: Changes,
    known: &BTreeMap<String, Dir>,
    ignore: &BTreeSet<String>,
) -> Result<(), ScanError> {
    if stop(s) {
        return Ok(());
    }
    root_available(s.req)?;
    let root = s.req.root_id;
    let scope = s.req.subtree.as_deref().unwrap_or("");
    let mut observed = Vec::new();
    let mut empty_archives = Vec::new();
    if s.req.mode != ScanMode::Full {
        let candidates = s.db.read(|c| {
            let mut q = c.prepare(
                "SELECT id,rel_path,format FROM editions WHERE root_id=?1
                AND page_count=0 AND format IN ('zip','cbz') AND status!='missing'",
            )?;
            let rows = q.query_map([root], |r| {
                Ok((
                    r.get::<_, EditionId>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, EditionFormat>(2)?,
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        for (id, p, format) in candidates {
            if stop(s) {
                return Ok(());
            }
            if !valid(&p)
                || p.split('/').any(crate::pages::skip)
                || !within(&p, scope)
                || covered(ignore, &p)
                || covered(&changes.removed, &p)
                || covered(&changes.protected, &p)
                || changes.listed.contains_key(parent(&p))
                || !known.contains_key(parent(&p))
            {
                continue;
            }
            match recheck(s, &p, format) {
                Err(err) => changes.issues.push(issue(&p, err.code())),
                Ok(f) => {
                    if let Some(code) = f.error {
                        changes.issues.push(issue(&p, code));
                    } else if f.pages == 0 {
                        empty_archives.push(id);
                    } else {
                        observed.push(f);
                    }
                }
            }
        }
    }
    if changes.removed.is_empty()
        && changes.listed.is_empty()
        && observed.is_empty()
        && empty_archives.is_empty()
    {
        s.check_volume()?;
        s.issues(changes.issues)?;
        return Ok(());
    }
    let old = editions(s.db, root)?;
    let mut found = BTreeSet::new();
    let mut skipped_empty = BTreeSet::new();
    for l in changes.listed.values() {
        found.extend(l.editions.iter().map(|f| f.path.as_str()));
        skipped_empty.extend(l.skipped_empty_archives.iter().map(String::as_str));
    }
    empty_archives.extend(
        old.iter()
            .filter(|(p, e)| {
                within(p, scope)
                    && !found.contains(p.as_str())
                    && !covered(&changes.protected, p)
                    && e.format != EditionFormat::Folder
                    && e.status != EditionStatus::Missing
                    && !covered(ignore, p)
                    && skipped_empty.contains(p.as_str())
            })
            .map(|(_, e)| e.id),
    );
    let missing: Vec<_> = old
        .iter()
        .filter(|(p, e)| {
            if !within(p, scope)
                || found.contains(p.as_str())
                || skipped_empty.contains(p.as_str())
                || covered(&changes.protected, p)
                || e.status == EditionStatus::Missing
            {
                return false;
            }
            let dir = if e.format == EditionFormat::Folder {
                p.as_str()
            } else {
                parent(p)
            };
            covered(&changes.removed, p)
                || changes.listed.contains_key(dir)
                || s.req.mode == ScanMode::Full
        })
        .map(|(_, e)| e.id)
        .collect();
    let candidates = !missing.is_empty()
        || s.db.read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM editions WHERE status='missing')",
                [],
                |r| r.get::<_, bool>(0),
            )?)
        })?;
    let ignored_dirs = ignore
        .iter()
        .filter(|p| {
            if !within(p, scope) || (!p.is_empty() && covered(ignore, parent(p))) {
                return false;
            }
            changes
                .listed
                .get(parent(p))
                .map_or_else(|| known.contains_key(*p), |l| l.children.contains(leaf(p)))
        })
        .cloned()
        .collect::<BTreeSet<_>>();
    for l in changes.listed.values_mut() {
        observed.append(&mut l.editions);
    }
    let mut updates = Vec::new();
    let mut additions = Vec::new();
    let mut returning = Vec::new();
    let cancel = s.cancel;
    let request = s.req;
    let defer = s.defer_fingerprints;
    for chunk in observed.chunks_mut(256) {
        s.report("fingerprinting", None);
        if stop(s) {
            return Ok(());
        }
        s.pool.install(|| {
            chunk.par_iter_mut().for_each(|f| {
                if !defer
                    && f.format == EditionFormat::Folder
                    && old
                        .get(&f.path)
                        .is_none_or(|e| e.status == EditionStatus::Missing)
                    && (request.mode != ScanMode::Full || candidates)
                    && !cancel.load(std::sync::atomic::Ordering::Relaxed)
                {
                    match folder_fp(&request.root_path.join(&f.path)) {
                        Ok(fp) => f.fp = Some(fp),
                        Err(e) => f.error = Some(e.code()),
                    }
                }
            })
        });
    }
    root_available(s.req)?;
    s.check_volume()?;
    if stop(s) {
        return Ok(());
    }
    s.issues(std::mem::take(&mut changes.issues))?;
    let ids = write_dirs(s, &changes, known, &ignored_dirs)?;
    for chunk in observed.chunks(256) {
        if stop(s) {
            return Ok(());
        }
        let mut issues = Vec::<ScanIssue>::new();
        for f in chunk {
            let prior = old.get(&f.path).cloned();
            let (dir, name) = if f.format == EditionFormat::Folder {
                if let Some(code) = f.error {
                    issues.push(issue(&f.path, code));
                }
                (
                    f.path.as_str(),
                    if f.path.is_empty() {
                        s.req
                            .root_path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("资料根目录")
                    } else {
                        leaf(&f.path)
                    },
                )
            } else {
                (
                    parent(&f.path),
                    Path::new(leaf(&f.path))
                        .file_stem()
                        .and_then(|n| n.to_str())
                        .ok_or(ScanError::Unicode)?,
                )
            };
            // 根目录的 mtime 仍用于发现变更，但创建 .benzi 不应使根目录版本失效。
            let mtime = prior.as_ref().map_or(f.mtime, |e| {
                if f.path.is_empty()
                    && f.format == EditionFormat::Folder
                    && e.format == f.format
                    && e.status == EditionStatus::Ok
                    && e.pages == f.pages
                    && e.bytes == f.bytes
                {
                    e.mtime
                } else {
                    f.mtime
                }
            });
            let refresh = f.format == EditionFormat::Folder
                && prior.as_ref().is_some_and(|e| {
                    e.mtime != mtime
                        || e.pages != f.pages
                        || e.bytes != f.bytes
                        || e.status != EditionStatus::Ok
                        || e.fp.is_none()
                });
            let new = NewEdition {
                location: EditionLocation {
                    root_id: root,
                    dir_id: ids.get(dir).copied(),
                    rel_path: f.path.clone(),
                    name: name.to_owned(),
                },
                format: f.format,
                file: EditionFile {
                    size_bytes: f.bytes,
                    mtime_ns: mtime,
                    page_count: f.pages,
                    seen_scan_id: s.summary.scan_id,
                },
                fingerprint: f.fp.map(|bytes| Fingerprint {
                    bytes,
                    algorithm: FP_ALGO,
                }),
            };
            let item = Item {
                new,
                old: prior,
                error: f.error,
                refresh,
            };
            match &item.old {
                Some(e) if e.status == EditionStatus::Missing => returning.push(item),
                Some(_) => updates.push(item),
                None => additions.push(item),
            }
        }
        s.issues(issues)?;
    }
    for batch in updates.chunks(MAX_BATCH_SIZE) {
        if stop(s) {
            return Ok(());
        }
        write_batch(s, batch, false)?;
    }
    root_available(s.req)?;
    s.check_volume()?;
    if stop(s) {
        return Ok(());
    }
    // 此处为发布边界。之后只操作数据库，即使收到取消也完成全部批次。
    super::reconcile::mark_missing(s, &missing)?;
    let mut affected_series = BTreeSet::new();
    for batch in empty_archives.chunks(MAX_BATCH_SIZE) {
        let rows = batch.to_vec();
        affected_series.extend(s.write(move |tx| {
            let mut affected = Vec::new();
            let mut del =
                tx.prepare_cached("DELETE FROM editions WHERE id=?1 RETURNING work_id")?;
            for id in rows {
                let work: WorkId = del.query_row([id], |r| r.get(0))?;
                let series = folder_series(tx, work)?;
                if tx
                    .prepare_cached(
                        "DELETE FROM works WHERE id=?1 AND NOT EXISTS
                    (SELECT 1 FROM editions WHERE work_id=?1)",
                    )?
                    .execute([work])?
                    > 0
                {
                    affected.extend(series);
                }
            }
            Ok(affected)
        })?);
    }
    // 优先确认原址返回的版本，再把剩余失效候选交给新路径。
    for batch in returning
        .chunks(MAX_BATCH_SIZE)
        .chain(additions.chunks(MAX_BATCH_SIZE))
    {
        write_batch(s, batch, candidates)?;
    }
    let removed: Vec<_> = known
        .iter()
        .rev()
        .filter(|(p, _)| {
            covered(&changes.removed, p)
                && !covered(&changes.protected, p)
                && !ignored_dirs.contains(*p)
                && !changes.listed.contains_key(*p)
        })
        .map(|(_, d)| d.id)
        .collect();
    s.write_batches(removed, |tx, rows| {
        let mut q = tx.prepare_cached("DELETE FROM dirs WHERE id=?1")?;
        for id in rows {
            q.execute([id])?;
        }
        Ok(())
    })?;
    affected_series.extend(update_series(s, known, &changes)?);
    // 等本次系列归属全部更新后再清理，以保留重新取得成员的系列。
    s.write_batches(affected_series, prune_series)?;
    // 仅在版本处理完整后发布目录时间。取消或中途失败留下的目录下次必然重查。
    let mut times: BTreeMap<_, _> = changes
        .listed
        .iter()
        .map(|(p, l)| (p.clone(), l.mtime))
        .collect();
    for p in ignored_dirs {
        if known
            .get(&p)
            .is_some_and(|d| d.snapshot.mtime_ns != i64::MIN)
        {
            times.insert(p, i64::MIN);
        }
    }
    for p in &changes.protected {
        if !p.is_empty() && ids.contains_key(parent(p)) {
            times.insert(parent(p).to_owned(), i64::MIN);
        }
    }
    let snapshots = times.into_iter().filter_map(|(p, t)| {
        let id = *ids.get(&p)?;
        let listing = changes.listed.get(&p);
        Some((
            id,
            t,
            listing.map(|l| l.kind),
            listing.map(|l| l.images),
            listing.map(|l| l.children.len() as i64),
        ))
    });
    s.write_batches(snapshots, |tx, rows| {
        let mut q = tx.prepare_cached(
            "UPDATE dirs SET mtime_ns=?2,kind=coalesce(?3,kind),
                image_count=coalesce(?4,image_count),subdir_count=coalesce(?5,subdir_count)
             WHERE id=?1",
        )?;
        for (id, t, kind, images, children) in rows {
            q.execute((id, t, kind, images, children))?;
        }
        Ok(())
    })?;
    Ok(())
}

fn update_series(
    s: &Session<'_>,
    known: &BTreeMap<String, Dir>,
    changes: &Changes,
) -> Result<BTreeSet<i64>, ScanError> {
    let mut members = BTreeMap::new();
    for (p, l) in &changes.listed {
        if !p.is_empty() && l.images > 0 {
            let par = parent(p);
            let kind = changes
                .listed
                .get(par)
                .map(|l| l.kind)
                .or_else(|| known.get(par).map(|d| d.snapshot.kind));
            members.insert(p.clone(), kind == Some(DirKind::Multivolume));
        }
        if l.kind == DirKind::Multivolume
            || known
                .get(p)
                .is_some_and(|d| d.snapshot.kind == DirKind::Multivolume)
        {
            for name in &l.children {
                members.insert(child(p, name), l.kind == DirKind::Multivolume);
            }
        }
    }
    let root = s.req.root_id;
    let root_name = s
        .req
        .root_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("资料根目录")
        .to_owned();
    let mut affected_series = BTreeSet::new();
    let members: Vec<_> = members.into_iter().collect();
    for batch in members.chunks(MAX_BATCH_SIZE) {
        let rows = batch.to_vec();
        let root_name = root_name.clone();
        affected_series.extend(s.write(move |tx| {
            use rusqlite::OptionalExtension;
            let mut affected = Vec::new();
            let mut work_for_path = tx.prepare_cached(
                "SELECT work_id FROM editions WHERE root_id=?1 AND rel_path=?2
                 AND format='folder' AND status='ok'",
            )?;
            for (p, attach) in &rows {
                let work: Option<WorkId> = work_for_path
                    .query_row((root, p), |r| r.get(0))
                    .optional()?;
                if let Some(work) = work {
                    affected.extend(folder_series(tx, work)?);
                    tags::delete_series_source(tx, work, tags::SeriesSource::Folder)?;
                    let par = parent(p);
                    let valid_count: i64 = if *attach {
                        tx.prepare_cached(
                            "SELECT count(DISTINCT e.work_id)
                             FROM editions e
                             JOIN dirs d ON d.id = e.dir_id
                             LEFT JOIN dirs pd ON pd.id = d.parent_id
                             WHERE e.root_id = ?1 AND e.format = 'folder' AND e.status = 'ok'
                               AND (d.rel_path = ?2 OR pd.rel_path = ?2)",
                        )?
                        .query_row((root, par), |r| r.get(0))?
                    } else {
                        0
                    };
                    if *attach && valid_count >= 2 {
                        let name = leaf(par);
                        let id = tags::get_or_create_series(
                            tx,
                            if name.is_empty() { &root_name } else { name },
                            tags::SeriesSource::Folder,
                            now(),
                        )?;
                        tags::set_series(
                            tx,
                            tags::WorkSeries {
                                work_id: work,
                                series_id: id,
                                ordinal: volume_name(leaf(p)).1,
                                source: tags::SeriesSource::Folder,
                            },
                        )?;
                    }
                }
            }
            Ok(affected)
        })?);
    }
    Ok(affected_series)
}
