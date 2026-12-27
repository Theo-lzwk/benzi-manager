//! 待确认建议的查询和写入。

use super::{
    editions, normalize, settings, tag_aliases::Aliases, tags, tags::TagNamespace, EditionId,
    WorkId,
};
use crate::{error::DbError, naming, thumbs};
use rusqlite::{params, Connection, Row, Transaction};
use std::collections::{BTreeSet, HashMap, HashSet};

/// 线上建议的 ID、名称、来源和置信度。
#[derive(Debug, PartialEq)]
pub struct Item {
    pub id: i64,
    pub namespace: TagNamespace,
    pub name: String,
    pub confidence: f64,
    pub origin: naming::Origin,
    pub source_provider: Option<String>,
}

/// 一件作品的待确认建议与封面信息。
#[derive(Debug)]
pub struct WorkSuggestions {
    pub work_id: WorkId,
    pub title: String,
    pub cover_rev: Option<String>,
    pub edition_id: Option<EditionId>,
    pub items: Vec<Item>,
}

/// 按作品分组的一页结果以及下一页游标。
#[derive(Debug)]
pub struct Page {
    pub works: Vec<WorkSuggestions>,
    pub next: Option<WorkId>,
}

/// 命名空间的待确认建议数及其中的高置信度建议数。
#[derive(Debug)]
pub struct NamespaceCount {
    pub namespace: TagNamespace,
    pub count: u64,
    pub high: u64,
}

/// 全库待确认建议统计。
#[derive(Debug)]
pub struct Summary {
    pub total: u64,
    pub works: u64,
    pub by_namespace: Vec<NamespaceCount>,
}

/// 列表和批量接受共用的筛选条件。
#[derive(Clone, Copy, Default)]
pub struct Filter {
    pub namespace: Option<TagNamespace>,
    pub high_only: bool,
}

macro_rules! filters {
    () => {
        " AND (?1 IS NULL OR namespace=?1) AND (NOT ?2 OR confidence>=0.8) "
    };
}

/// 统计待确认建议的总数。
pub fn total(conn: &Connection) -> Result<u64, DbError> {
    Ok(conn.query_row(
        "SELECT count(*) FROM tag_suggestions WHERE state='pending'",
        [],
        |row| row.get(0),
    )?)
}

/// 在同一快照读取待确认建议的各项计数。
pub fn summary(conn: &Connection) -> Result<Summary, DbError> {
    let view = conn.unchecked_transaction()?;
    let mut stmt = view.prepare_cached(
        "SELECT namespace,count(*),count(*) FILTER(WHERE confidence>=0.8)
         FROM tag_suggestions WHERE state='pending' GROUP BY namespace ORDER BY namespace",
    )?;
    let by_namespace = stmt
        .query_map([], |row| {
            Ok(NamespaceCount {
                namespace: row.get(0)?,
                count: row.get(1)?,
                high: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let works = view.query_row(
        "SELECT count(*) FROM (SELECT work_id FROM tag_suggestions INDEXED BY tag_suggestions_pending_work
                              WHERE state='pending' GROUP BY work_id)",
        [],
        |row| row.get(0),
    )?;
    Ok(Summary {
        total: by_namespace.iter().map(|row| row.count).sum(),
        works,
        by_namespace,
    })
}

fn item(row: &Row<'_>, start: usize) -> rusqlite::Result<Item> {
    let origin = match row.get_ref(start + 4)?.as_str()? {
        "filename" => naming::Origin::Filename,
        "online" => naming::Origin::Online,
        "local" => naming::Origin::Local,
        "title" => naming::Origin::Title,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Item {
        id: row.get(start)?,
        namespace: row.get(start + 1)?,
        name: row.get(start + 2)?,
        confidence: row.get(start + 3)?,
        origin,
        source_provider: row.get(start + 5)?,
    })
}

/// 读取单件作品的全部待确认建议。
pub fn for_work(conn: &Connection, work: WorkId) -> Result<Vec<Item>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,namespace,name,confidence,origin,source_provider FROM tag_suggestions
         WHERE work_id=?1 AND state='pending' ORDER BY namespace,name_norm",
    )?;
    let items = stmt.query_map([work], |row| item(row, 0))?;
    Ok(items.collect::<rusqlite::Result<_>>()?)
}

/// 按作品 ID 倒序分页。每组只含符合条件的建议。
pub fn list(
    conn: &Connection,
    filter: Filter,
    cursor: Option<WorkId>,
    limit: i64,
) -> Result<Page, DbError> {
    if limit < 1 {
        return Err(DbError::InvalidArgument("每页至少需要一个作品"));
    }
    if cursor == Some(WorkId(i64::MIN)) {
        return Ok(Page {
            works: Vec::new(),
            next: None,
        });
    }
    let limit = limit.min(100) as usize;
    let view = conn.unchecked_transaction()?;
    let opts = settings::get(&view)?;
    let mut stmt = view.prepare_cached(concat!(
        "WITH page AS MATERIALIZED (
           SELECT work_id FROM tag_suggestions INDEXED BY tag_suggestions_pending_work
           WHERE state='pending' AND work_id<=?3 ",
        filters!(),
        " GROUP BY work_id ORDER BY work_id DESC LIMIT ?4
         )
         SELECT w.id,w.title,e.id,e.size_bytes,e.mtime_ns,e.fp,e.fp_algo,
                s.id,s.namespace,s.name,s.confidence,s.origin,s.source_provider,e.page_count
         FROM page p CROSS JOIN works w ON w.id=p.work_id
         LEFT JOIN editions e ON e.id=(
           SELECT id FROM editions WHERE work_id=w.id ORDER BY id LIMIT 1
         )
         CROSS JOIN tag_suggestions s INDEXED BY tag_suggestions_pending_work ON s.work_id=p.work_id
         WHERE s.state='pending' ",
        filters!(),
        " ORDER BY w.id DESC,s.namespace,s.name_norm",
    ))?;
    let last_id = cursor.map_or(i64::MAX, |id| id.0 - 1);
    let mut rows = stmt.query(params![
        filter.namespace,
        filter.high_only,
        last_id,
        limit + 1
    ])?;
    let mut works: Vec<WorkSuggestions> = Vec::with_capacity(limit);
    let mut next = None;
    while let Some(row) = rows.next()? {
        let work_id = row.get(0)?;
        if let Some(work) = works.last_mut().filter(|work| work.work_id == work_id) {
            work.items.push(item(row, 7)?);
            continue;
        }
        if works.len() == limit {
            next = works.last().map(|work| work.work_id);
            break;
        }
        let edition_id: Option<EditionId> = row.get(2)?;
        let cover_rev = if let Some(id) = edition_id {
            Some(crate::thumbs::page_cover_rev(
                thumbs::cover_rev(
                    editions::fingerprint(row, 5, 6)?,
                    row.get(3)?,
                    row.get(4)?,
                    opts.thumb_size,
                    opts.thumb_quality as u8,
                ),
                crate::thumbs::cover_page(&view, id, row.get(13)?)?,
            ))
        } else {
            None
        };
        works.push(WorkSuggestions {
            work_id,
            title: row.get(1)?,
            cover_rev,
            edition_id,
            items: vec![item(row, 7)?],
        });
    }
    Ok(Page { works, next })
}

pub(crate) fn comparison_key(namespace: TagNamespace, name: &str) -> String {
    let name = naming::canonical_tag(namespace, name).unwrap_or(name);
    if namespace == TagNamespace::Ip {
        naming::ip_key(name)
    } else {
        normalize(name).trim().to_owned()
    }
}

type TagKey = (&'static str, String);

fn block_tag(keys: &mut HashSet<TagKey>, aliases: &Aliases, namespace: TagNamespace, name: &str) {
    keys.insert((namespace.as_str(), comparison_key(namespace, name)));
    if let Some((target_ns, target)) = aliases.resolve_tag(namespace, name) {
        keys.insert((target_ns.as_str(), comparison_key(target_ns, target)));
    }
}

fn blocked_keys(
    tx: &Transaction<'_>,
    work: WorkId,
    aliases: &Aliases,
) -> Result<HashSet<TagKey>, DbError> {
    let mut keys = HashSet::new();
    let mut blocked = tx.prepare_cached(
        "SELECT namespace,name FROM tags JOIN (
           SELECT tag_id FROM work_tags WHERE work_id=?1 UNION
           SELECT tag_id FROM tag_vetoes WHERE work_id=?1
         ) used ON tags.id=used.tag_id",
    )?;
    for tag in blocked.query_map([work], |row| Ok((row.get(0)?, row.get::<_, String>(1)?)))? {
        let (namespace, name) = tag?;
        block_tag(&mut keys, aliases, namespace, &name);
    }
    Ok(keys)
}

/// 首扫可能已生成建议，恢复后只清理与标签或否决冲突的待确认项。
pub(crate) fn prune_blocked(
    tx: &Transaction<'_>,
    work: WorkId,
    aliases: &Aliases,
) -> Result<(), DbError> {
    let pending = for_work(tx, work)?;
    if pending.is_empty() {
        return Ok(());
    }
    let blocked = blocked_keys(tx, work, aliases)?;
    let mut delete =
        tx.prepare_cached("DELETE FROM tag_suggestions WHERE id=?1 AND state='pending'")?;
    for item in pending {
        if blocked.contains(&(
            item.namespace.as_str(),
            comparison_key(item.namespace, &item.name),
        )) {
            delete.execute([item.id])?;
        }
    }
    Ok(())
}

pub(crate) fn ip_names(conn: &Connection) -> Result<HashMap<String, String>, DbError> {
    let mut stmt = conn.prepare_cached("SELECT name FROM tags WHERE namespace='ip' ORDER BY id")?;
    let mut names = HashMap::new();
    for name in stmt.query_map([], |row| row.get::<_, String>(0))? {
        let name = name?;
        if naming::canonical_ip(&name).is_none() {
            names.entry(naming::ip_key(&name)).or_insert(name);
        }
    }
    Ok(names)
}

pub(crate) struct Generation<'a> {
    pub ip_names: &'a mut HashMap<String, String>,
    pub aliases: &'a Aliases,
    pub auto_accept: &'a [TagNamespace],
    pub now: i64,
}

// 仅在真正写入另一来源时保护本地批次。预览和未选中项不进入此处。
pub(crate) fn protect_local(
    tx: &Transaction<'_>,
    work: WorkId,
    ns: &str,
    norm: &str,
) -> Result<(), DbError> {
    tx.prepare_cached(
        "UPDATE local_changes SET protected=1
        WHERE batch IN (SELECT batch FROM local_items WHERE work=?1)
        AND work=?1 AND ns=?2 AND norm=?3 AND protected=0",
    )?
    .execute(params![work, ns, norm])?;
    Ok(())
}

pub(crate) fn replace(
    tx: &Transaction<'_>,
    work: WorkId,
    candidates: Vec<naming::Suggestion>,
    options: &mut Generation<'_>,
) -> Result<(usize, usize), DbError> {
    let now = options.now;
    let mut merged = HashMap::<_, naming::Suggestion>::new();
    for mut suggestion in candidates {
        let key = comparison_key(suggestion.namespace, &suggestion.name);
        if key.is_empty() {
            continue;
        }
        if suggestion.namespace == TagNamespace::Ip
            && !options
                .aliases
                .is_target(suggestion.namespace, &suggestion.name)
        {
            if let Some(name) = options.ip_names.get(&key) {
                suggestion.name.clone_from(name);
            }
        }
        use std::collections::hash_map::Entry;
        match merged.entry((suggestion.namespace.as_str(), key)) {
            Entry::Vacant(entry) => {
                entry.insert(suggestion);
            }
            Entry::Occupied(mut entry) if suggestion.confidence > entry.get().confidence => {
                entry.insert(suggestion);
            }
            Entry::Occupied(_) => {}
        }
    }
    let mut blocked = blocked_keys(tx, work, options.aliases)?;
    let mut pending = Vec::new();
    let mut existing = tx.prepare_cached("SELECT id,namespace,name,state='rejected' OR origin IN ('online','local') FROM tag_suggestions WHERE work_id=?1 ORDER BY id")?;
    let mut rows = existing.query([work])?;
    while let Some(row) = rows.next()? {
        let namespace: TagNamespace = row.get(1)?;
        let name: String = row.get(2)?;
        if row.get(3)? {
            block_tag(&mut blocked, options.aliases, namespace, &name);
        } else {
            pending.push((
                row.get::<_, i64>(0)?,
                (namespace.as_str(), comparison_key(namespace, &name)),
            ));
        }
    }
    for key in &blocked {
        if merged.remove(key).is_some() {
            // 先有本地建议或自动关联，随后文件名也生成同词。撤销不得删除另一来源。
            protect_local(tx, work, key.0, &key.1)?;
        }
    }
    let mut changes = 0;
    let mut delete = tx.prepare_cached("DELETE FROM tag_suggestions WHERE id=?1")?;
    let mut updates = Vec::new();
    let mut retain = tx.prepare_cached(
        "UPDATE tag_suggestions SET origin='local',source_provider='local',updated_at=?5
        WHERE id=?1 AND work_id=?2 AND state='pending' AND origin IN ('filename','title')
        AND EXISTS(SELECT 1 FROM local_evidence WHERE work=?2 AND ns=?3 AND norm=?4 AND active=1)",
    )?;
    for (id, key) in pending {
        if let Some(suggestion) = merged.remove(&key) {
            updates.push((id, suggestion));
        } else {
            // 文件名已不匹配，但当前附带文件仍支持同词，保留旧 ID 与人工状态。
            if !blocked.contains(&key) && retain.execute(params![id, work, key.0, key.1, now])? != 0
            {
                changes += 1;
            } else {
                changes += delete.execute([id])?;
            }
        }
    }
    let mut refresh = tx.prepare_cached(
        "UPDATE tag_suggestions SET confidence=?2,name=?3,name_norm=?4,updated_at=?5,origin=?6
         WHERE id=?1 AND (confidence<>?2 OR name<>?3 OR name_norm<>?4 OR origin<>?6)",
    )?;
    for (id, suggestion) in updates {
        changes += refresh.execute(params![
            id,
            stored_confidence(suggestion.confidence),
            suggestion.name,
            normalize(&suggestion.name).trim(),
            now,
            suggestion.origin.as_str(),
        ])?;
    }
    let mut insert = tx.prepare_cached(
        "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
         SELECT ?1,?2,?3,?4,?5,?6,?7,?7 WHERE EXISTS(SELECT 1 FROM works WHERE id=?1)",
    )?;
    // 固定插入顺序，使同一输入的建议 ID 分配可复现。
    let mut remaining: Vec<_> = merged.into_iter().collect();
    remaining.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    let work_exists = !remaining
        .iter()
        .any(|(_, suggestion)| options.auto_accept.contains(&suggestion.namespace))
        || tx
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)")?
            .query_row([work], |row| row.get::<_, bool>(0))?;
    let mut accepted = 0;
    for ((_, key), mut suggestion) in remaining {
        if options.auto_accept.contains(&suggestion.namespace) {
            if work_exists {
                if suggestion.namespace == TagNamespace::Ip
                    && naming::canonical_ip(&suggestion.name).is_none()
                    && !options
                        .aliases
                        .is_target(suggestion.namespace, &suggestion.name)
                {
                    suggestion.name = options
                        .ip_names
                        .entry(key)
                        .or_insert(suggestion.name)
                        .clone();
                }
                apply_accepted(
                    tx,
                    work,
                    suggestion.namespace,
                    &suggestion.name,
                    stored_confidence(suggestion.confidence),
                    now,
                )?;
                accepted += 1;
            }
            continue;
        }
        let normalized = normalize(&suggestion.name);
        changes += insert.execute(params![
            work,
            suggestion.namespace,
            suggestion.name,
            normalized.trim(),
            stored_confidence(suggestion.confidence),
            suggestion.origin.as_str(),
            now,
        ])?;
    }
    Ok((changes, accepted))
}

fn stored_confidence(confidence: f32) -> f64 {
    (f64::from(confidence) * 100.0).round() / 100.0
}

/// 接受建议时的计数和需要刷新的作品。
#[derive(Debug, Default)]
pub struct Accepted {
    pub count: u64,
    pub works: Vec<WorkId>,
}

fn accept_selected<P: rusqlite::Params>(
    tx: &Transaction<'_>,
    sql: &str,
    params: P,
    now: i64,
) -> Result<Accepted, DbError> {
    let mut stmt = tx.prepare_cached(sql)?;
    let selected = stmt
        .query_map(params, |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get::<_, String>(3)?,
                row.get(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut canonical = if selected.iter().any(|row| row.2 == TagNamespace::Ip) {
        ip_names(tx)?
    } else {
        HashMap::new()
    };
    let aliases = if selected.iter().any(|row| row.2 == TagNamespace::Ip) {
        Aliases::load(tx)?
    } else {
        Aliases::default()
    };
    let mut result = Accepted::default();
    let mut works = BTreeSet::new();
    let mut delete = tx.prepare_cached("DELETE FROM tag_suggestions WHERE id=?1")?;
    for (id, work_id, namespace, name, confidence, alias) in selected {
        let name = if namespace == TagNamespace::Ip
            && naming::canonical_ip(&name).is_none()
            && !aliases.is_target(namespace, &name)
        {
            canonical
                .entry(naming::ip_key(&name))
                .or_insert(name)
                .as_str()
        } else {
            &name
        };
        apply_accepted(tx, work_id, namespace, name, confidence, now)?;

        if let Some(raw) = alias.filter(|s| normalize(s) != normalize(name)) {
            // 同名别名可能在建议产生后被用户占用，保留用户选择。
            match super::tag_aliases::upsert(tx, None, &raw, Some((namespace, name)), now) {
                Ok(_) | Err(DbError::Conflict(_)) => {}
                Err(e) => return Err(e),
            }
        }
        result.count += delete.execute([id])? as u64;
        works.insert(work_id);
    }
    result.works = works.into_iter().collect();
    Ok(result)
}

fn apply_accepted(
    tx: &Transaction<'_>,
    work_id: WorkId,
    namespace: TagNamespace,
    name: &str,
    confidence: f64,
    now: i64,
) -> Result<(), DbError> {
    let tag_id = tags::get_or_create(tx, namespace, name, now)?;
    tx.prepare_cached("DELETE FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2")?
        .execute(params![work_id, tag_id])?;
    if !tags::add(
        tx,
        tags::WorkTag {
            work_id,
            tag_id,
            source: tags::TagSource::Filename,
            confidence,
            confirmed: true,
            created_at: now,
        },
    )? {
        // 已解除否决；普通写入受更高优先级来源保护时，仍须确认现有关联。
        tx.prepare_cached(
            "UPDATE work_tags SET confirmed=1,confidence=max(confidence,?3)
                 WHERE work_id=?1 AND tag_id=?2",
        )?
        .execute(params![work_id, tag_id, confidence])?;
    }
    Ok(())
}

/// 接受待确认 ID，跳过重复、已处理或不存在的 ID。
pub fn accept(tx: &Transaction<'_>, ids: &[i64], now: i64) -> Result<Accepted, DbError> {
    accept_selected(
        tx,
        "SELECT id,work_id,namespace,name,confidence,online_alias FROM tag_suggestions
         WHERE state='pending' AND id IN (SELECT value FROM json_each(?1)) ORDER BY id",
        [serde_json::json!(ids).to_string()],
        now,
    )
}

/// 文件名及在线建议的快捷确认。重建可保留原 ID 并切换到本地来源，
/// 因此在采纳事务内重新按来源筛选，和逐项接受共用写入与计数。
pub fn accept_non_local(tx: &Transaction<'_>, ids: &[i64], now: i64) -> Result<Accepted, DbError> {
    if ids.is_empty() || ids.len() > crate::db::MAX_BATCH_SIZE || ids.iter().any(|&id| id <= 0) {
        return Err(DbError::InvalidArgument("建议编号或数量无效"));
    }
    accept_selected(
        tx,
        "SELECT id,work_id,namespace,name,confidence,online_alias FROM tag_suggestions
         WHERE state='pending' AND origin<>'local' AND id IN (SELECT value FROM json_each(?1)) ORDER BY id",
        [serde_json::json!(ids).to_string()],
        now,
    )
}

/// 在调用方的同一写事务内接受全部符合条件的建议。
pub fn accept_where(tx: &Transaction<'_>, filter: Filter, now: i64) -> Result<Accepted, DbError> {
    accept_selected(
        tx,
        concat!(
            "SELECT id,work_id,namespace,name,confidence,online_alias FROM tag_suggestions
                 WHERE state='pending' ",
            filters!(),
            " ORDER BY id"
        ),
        params![filter.namespace, filter.high_only],
        now,
    )
}

/// 拒绝待确认 ID，返回实际改变状态的数量。
pub fn reject(tx: &Transaction<'_>, ids: &[i64], now: i64) -> Result<u64, DbError> {
    Ok(tx
        .prepare_cached(
            "UPDATE tag_suggestions SET state='rejected',updated_at=?2
         WHERE state='pending' AND id IN (SELECT value FROM json_each(?1))",
        )?
        .execute(params![serde_json::json!(ids).to_string(), now])? as u64)
}

pub(crate) fn add_online(
    tx: &Transaction<'_>,
    work: WorkId,
    provider: &str,
    items: Vec<(TagNamespace, String, Option<String>)>,
    now: i64,
) -> Result<(u64, Accepted), DbError> {
    let mut inserted = 0;
    let aliases = Aliases::load(tx)?;
    let mut blocked = blocked_keys(tx, work, &aliases)?;
    let mut stmt = tx.prepare("SELECT namespace,name FROM tag_suggestions WHERE work_id=?1")?;
    for row in stmt.query_map([work], |r| Ok((r.get(0)?, r.get::<_, String>(1)?)))? {
        let (ns, name) = row?;
        block_tag(&mut blocked, &aliases, ns, &name);
    }
    let auto = settings::get(tx)?.suggest_auto_accept;
    let mut ids = Vec::new();
    for (ns, name, alias) in items {
        let key = comparison_key(ns, &name);
        if key.is_empty() || !blocked.insert((ns.as_str(), key)) {
            continue;
        }
        let confidence = if ns == TagNamespace::Content {
            0.7
        } else {
            0.9
        };
        tx.execute("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at,online_alias,source_provider)
        VALUES(?1,?2,?3,?4,?5,'online',?6,?6,?7,?8)",params![work,ns,name,normalize(&name).trim(),confidence,now,alias,provider])?;
        inserted += 1;
        if auto.contains(&ns) {
            ids.push(tx.last_insert_rowid())
        }
    }
    Ok((inserted, accept(tx, &ids, now)?))
}
