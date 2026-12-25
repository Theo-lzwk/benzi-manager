use super::{CopySummary, IndexCopy, Work};
use crate::{
    db::repo::{
        jobs, normalize, roots, suggestions, tag_aliases::Aliases, tags, EditionId, RootId, WorkId,
    },
    error::DbError,
    jobs::now_ms,
    query::search_fold,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::{BTreeMap, HashMap};

/// 把等待恢复决定的状态和首次扫描任务放进同一事务。
pub fn hold_registration(
    tx: &Transaction<'_>,
    root: RootId,
    summary: CopySummary,
) -> Result<(), DbError> {
    tx.execute(
        "INSERT OR IGNORE INTO settings(key,value,updated_at) VALUES(
            'index.pending.'||?1,json_object('written_at',?2,'works',?3,'editions',?4),?5)",
        params![
            root,
            summary.written_at,
            summary.works,
            summary.editions,
            now_ms()
        ],
    )?;
    Ok(())
}

/// 列出尚未收到决定的根目录。旧版的布尔标记没有持久化副本摘要。
pub fn undecided_copies(c: &Connection) -> Result<HashMap<RootId, Option<CopySummary>>, DbError> {
    let mut stmt = c.prepare_cached(
        "SELECT r.id, s.value FROM roots r JOIN settings s ON s.key='index.pending.'||r.id
         WHERE NOT EXISTS(SELECT 1 FROM jobs WHERE dedupe_key='restore_index:'||r.id
                          AND state IN ('queued','running'))",
    )?;
    let rows = stmt.query_map([], |row| {
        let value: String = row.get(1)?;
        Ok((row.get(0)?, serde_json::from_str(&value).ok()))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 扫描时据此延后指纹，写副本时也保留原件。
pub fn pending(c: &Connection, root: RootId) -> Result<bool, DbError> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key='index.pending.'||?1)",
        [root],
        |r| r.get(0),
    )?)
}
/// 保留未完成恢复的原件，独立于扫描和指纹任务的待决标记。
pub fn protect(tx: &Transaction<'_>, root: RootId) -> Result<(), DbError> {
    tx.execute(
        "INSERT OR REPLACE INTO settings VALUES('index.restore.'||?1,'blocked',?2)",
        params![root, now_ms()],
    )?;
    Ok(())
}

/// 释放待决状态，补排文件夹规则和仍然缺指纹的可读版本，返回是否清除了标记。
pub fn finish_registration(tx: &Transaction<'_>, root: RootId) -> Result<bool, DbError> {
    if tx.execute(
        "DELETE FROM settings WHERE key='index.pending.'||?1",
        [root],
    )? != 0
    {
        protect(tx, root)?;
        let now = now_ms();
        tx.execute("INSERT OR IGNORE INTO jobs(kind,priority,state,resource,target_kind,target_id,dedupe_key,created_at,updated_at)
            SELECT 'fingerprint',3,'queued','io:'||r.volume_id,'edition',e.id,'fingerprint:'||e.id,?2,?2
            FROM editions e JOIN roots r ON r.id=e.root_id WHERE e.root_id=?1 AND e.status='ok' AND e.fp IS NULL",params![root,now])?;
        jobs::enqueue_folder_rules(tx, root, now)?;
        if crate::db::repo::settings::get(tx)?.library_index_copy {
            tx.execute("INSERT INTO copy_dirty VALUES(?1,?2) ON CONFLICT(root) DO UPDATE SET changed=excluded.changed",params![root,now])?;
        }
        return Ok(true);
    }
    Ok(false)
}

type Matches = HashMap<String, (EditionId, WorkId, i64)>;

/// 在一个事务内按文件身份匹配、恢复并补排任务；重复执行保持幂等。
pub fn restore(
    tx: &Transaction<'_>,
    root: RootId,
    copy: &IndexCopy,
) -> Result<(usize, usize), DbError> {
    let now = now_ms();
    let mut groups: HashMap<i64, Matches> = HashMap::new();
    let mut covers = Vec::new();
    // 首次创建 .benzi 会改变根目录自身的 mtime，此版本改用页数辅助匹配。
    let mut lookup = tx.prepare_cached(
        "SELECT id,work_id,page_count FROM editions
         WHERE root_id=?1 AND rel_path=?2 AND format=?3 AND size_bytes=?4 AND status='ok'
           AND CASE WHEN rel_path='' AND format='folder' THEN page_count=?6 ELSE mtime_ns=?5 END",
    )?;
    for e in &copy.editions {
        let matched = lookup
            .query_row(
                params![
                    root,
                    e.rel_path,
                    e.format,
                    e.size_bytes,
                    e.mtime_ns,
                    e.page_count
                ],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((id, work, pages)) = matched {
            if let (Some(bytes), Some(algo)) = (&e.fp, e.fp_algo) {
                let changed = tx
                    .prepare_cached(
                        "UPDATE editions SET fp=?2,fp_algo=?3,fp_at=?4
                     WHERE id=?1 AND (fp IS NOT ?2 OR fp_algo IS NOT ?3)",
                    )?
                    .execute(params![id, bytes.as_slice(), algo, now])?;
                if changed != 0 {
                    covers.push(id);
                }
            }
            groups
                .entry(e.work)
                .or_default()
                .insert(e.rel_path.clone(), (id, work, pages));
        }
    }
    let mut count = 0;
    let aliases = Aliases::load(tx)?;
    let mut restored = 0;
    let all_works_matched = groups.len() == copy.works.len();
    for w in &copy.works {
        let Some(mut matches) = groups.remove(&w.key) else {
            continue;
        };
        count += matches.len();
        // 无用户数据且仅含本次匹配版本的临时作品可安全归并。已有独立编辑的作品保留。
        let mut ids = BTreeMap::new();
        for (_, work, _) in matches.values() {
            *ids.entry(*work).or_insert(0i64) += 1;
        }
        let primary = *ids.keys().next().ok_or(DbError::NotFound)?;
        for (&work, &n) in ids.iter().skip(1) {
            let disposable=tx.prepare_cached("SELECT (SELECT count(*) FROM editions WHERE work_id=?1)=?2 AND rating_source IS NOT 'manual'
                AND notes IS NULL
                AND NOT EXISTS(SELECT 1 FROM work_tags WHERE work_id=?1 AND (confirmed=1 OR source='manual'))
                AND acquired_at IS NULL AND EXISTS(SELECT 1 FROM editions WHERE work_id=?1 AND name=works.title)
                AND NOT EXISTS(SELECT 1 FROM page_favorites WHERE work_id=?1)
                AND NOT EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=?1)
                AND NOT EXISTS(SELECT 1 FROM work_series WHERE work_id=?1 AND source='manual') FROM works WHERE id=?1")?
                .query_row(params![work,n],|r|r.get::<_,bool>(0))?;
            if disposable {
                tx.prepare_cached("UPDATE editions SET work_id=?2 WHERE work_id=?1")?
                    .execute(params![work, primary])?;
                tx.prepare_cached("DELETE FROM works WHERE id=?1")?
                    .execute([work])?;
                for (_, id, _) in matches.values_mut() {
                    if *id == work {
                        *id = primary;
                    }
                }
            }
        }
        let work_ids = matches
            .values()
            .map(|m| m.1)
            .collect::<std::collections::BTreeSet<_>>();
        for &id in &work_ids {
            restore_work(tx, id, w, now)?;
            suggestions::prune_blocked(tx, id, &aliases)?;
            restored += 1;
        }
        for f in &w.favorites {
            // 原版本丢失时，只要能唯一确定作品，仍可按页名找回收藏。
            let (work, edition) = match matches.get(&f.rel_path) {
                Some(&(edition, work, _)) => (work, Some(edition)),
                None if work_ids.len() == 1 => (primary, None),
                None => continue,
            };
            crate::db::repo::favorites::insert(
                tx,
                work,
                edition,
                &f.page_name,
                f.page_index,
                f.created_at,
            )?;
        }
        for p in &w.progress {
            if let Some((id, _, _)) = matches.get(&p.rel_path) {
                tx.prepare_cached("INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES(?1,?2,?3,?4)
                    ON CONFLICT(edition_id) DO UPDATE SET page=excluded.page,page_count=excluded.page_count,updated_at=excluded.updated_at
                    WHERE excluded.updated_at>progress.updated_at")?.execute(params![id,p.page,p.page_count,p.updated_at])?;
            }
        }
        for s in &w.sessions {
            if let Some((id, _, pages)) = matches.get(&s.rel_path) {
                tx.prepare_cached("INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned)
                   SELECT ?1,?2,?3,0,0,0,?4,?5 WHERE NOT EXISTS(SELECT 1 FROM reading_sessions WHERE edition_id=?1 AND started_at=?2)")?
                   .execute(params![id,s.started_at,s.ended_at,pages,s.pages_turned])?;
            }
        }
    }
    if !groups.is_empty() {
        return Err(DbError::InvalidArgument("副本缺少作品记录"));
    }
    let existing: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM folder_rules WHERE root_id=?1)",
        [root],
        |r| r.get(0),
    )?;
    // 旧副本升级前导入缺失的规则，同一路径以本地规则为准。
    if !existing || copy.format == 1 {
        for rule in &copy.folder_rules {
            if !crate::scan::valid_relative(&rule.rel_path) {
                return Err(DbError::InvalidArgument("副本规则路径无效"));
            }
            tx.prepare_cached(
                "INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at)
                VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(root_id,rel_path) DO NOTHING",
            )?
            .execute(params![
                root,
                rule.rel_path,
                rule.meaning,
                rule.value,
                rule.source,
                rule.updated_at
            ])?;
        }
    }
    if !covers.is_empty() {
        let volume = roots::get(tx, root)?.ok_or(DbError::NotFound)?.volume_id;
        crate::thumbs::enqueue_covers(tx, &covers, volume)?;
    }
    finish_registration(tx, root)?;
    if count == copy.editions.len() && all_works_matched {
        tx.execute(
            "DELETE FROM settings WHERE key='index.restore.'||?1",
            [root],
        )?;
        if let Some(identity) = &copy.legacy_id {
            tx.execute(
                "INSERT INTO settings VALUES('index.restore.'||?1,?2,?3)",
                params![root, identity, now],
            )?;
        }
    } else {
        protect(tx, root)?;
    }
    Ok((count, restored))
}

fn restore_work(tx: &Transaction<'_>, id: WorkId, w: &Work, now: i64) -> Result<(), DbError> {
    tx.prepare_cached(
        "UPDATE works SET title=?2,title_norm=?3,search_key=?4,
        rating=CASE WHEN rating_source='manual' THEN rating ELSE ?5 END,
        rating_source=CASE WHEN rating_source='manual' THEN rating_source ELSE ?6 END,
        acquired_at=coalesce(acquired_at,?7),updated_at=?8 WHERE id=?1",
    )?
    .execute(params![
        id,
        w.title,
        normalize(&w.title),
        search_fold(&w.title),
        w.rating,
        w.rating_source,
        w.acquired_at,
        now
    ])?;
    for t in &w.tags {
        if t.source != "manual" && !t.confirmed {
            continue;
        }
        let tag = tags::get_or_create(tx, t.tag.namespace, &t.tag.name, now)?;
        tx.prepare_cached("INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(?1,?2,?3,?4,?5)
           ON CONFLICT(work_id,tag_id) DO UPDATE SET confirmed=max(work_tags.confirmed,excluded.confirmed),
           source=CASE WHEN work_tags.source='manual' THEN 'manual' ELSE excluded.source END")?.execute(params![id,tag,t.source,t.confirmed,now])?;
    }
    for t in &w.vetoes {
        let tag = tags::get_or_create(tx, t.namespace, &t.name, now)?;
        tx.prepare_cached("INSERT OR IGNORE INTO tag_vetoes VALUES(?1,?2,?3)")?
            .execute(params![id, tag, now])?;
    }
    for s in &w.series {
        let series = tags::get_or_create_series(tx, &s.name, tags::SeriesSource::Manual, now)?;
        tx.prepare_cached("INSERT INTO work_series VALUES(?1,?2,?3,'manual') ON CONFLICT(work_id,series_id) DO UPDATE SET source='manual',ordinal=excluded.ordinal WHERE work_series.source!='manual'")?.execute(params![id,series,s.index])?;
    }
    Ok(())
}
