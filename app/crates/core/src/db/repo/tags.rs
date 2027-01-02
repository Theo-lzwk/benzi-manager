//! 标签、手工否决和作品的系列归属。

use super::{
    normalize,
    tag_aliases::{self, Aliases},
    text_enum, SeriesId, TagId, WorkId,
};
use crate::reading_tags::policy;
use crate::{error::DbError, jobs::now_ms, query::search_fold};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

pub mod deletion;
pub mod selection;
pub(in crate::db) mod targets;

text_enum! {
    /// S002 定义的标签命名空间。
    #[derive(Hash, serde::Deserialize, serde::Serialize)]
    #[serde(rename_all = "snake_case")]
    TagNamespace {
        Author => "author", Circle => "circle", Ip => "ip", Character => "character",
        Content => "content", Language => "language", Group => "group", Attribute => "attribute",
        Source => "source", Type => "type", Personal => "personal",
    }
}

text_enum! {
    /// 标签关联来源。
    TagSource { Manual => "manual", Plugin => "plugin", Rule => "rule", Folder => "folder", Filename => "filename" }
}

impl TagSource {
    fn priority(self) -> u8 {
        match self {
            Self::Manual => 5,
            Self::Plugin => 4,
            Self::Rule => 3,
            Self::Folder => 2,
            Self::Filename => 1,
        }
    }
}

macro_rules! source_priority {
    ($source:literal) => {
        concat!(
            "CASE ",
            $source,
            " WHEN 'manual' THEN 5 WHEN 'plugin' THEN 4
               WHEN 'rule' THEN 3 WHEN 'folder' THEN 2 WHEN 'filename' THEN 1 END"
        )
    };
}

/// 卡片展示的标签及关联来源。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagChip {
    pub id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub source: TagSource,
}

/// 标签资料与对应作品数。
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tag {
    #[serde(serialize_with = "serialize_id")]
    pub id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub work_count: i64,
}

fn serialize_id<S: serde::Serializer>(id: &TagId, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_i64(id.0)
}

/// 标签及指定作品集合内的计数。标签资料仍带全库计数。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TagCount {
    pub tag: Tag,
    pub count: u64,
}

/// 读取一个标签及其全库作品数。
pub fn get(conn: &Connection, id: TagId) -> Result<Tag, DbError> {
    conn.prepare_cached(
        "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id)
         FROM tags t WHERE t.id=?1",
    )?
    .query_row([id], tag_from_row)
    .optional()?
    .ok_or(DbError::NotFound)
}

pub(crate) fn tag_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: row.get(0)?,
        namespace: row.get(1)?,
        name: row.get(2)?,
        work_count: row.get(3)?,
    })
}

/// 在写事务中按命名空间和归一化名称取得或创建标签，保留第一次存入的显示名。
pub fn get_or_create(
    tx: &Transaction<'_>,
    namespace: TagNamespace,
    name: &str,
    now: i64,
) -> Result<TagId, DbError> {
    let normalized = normalize(name);
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(DbError::InvalidArgument("标签名不能为空"));
    }
    tx.prepare_cached(
        "INSERT INTO tags(namespace,name,name_norm,search_key,created_at) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(namespace,name_norm) DO NOTHING",
    )?
    .execute(params![namespace, name, normalized, search_fold(name), now])?;
    Ok(tx
        .prepare_cached("SELECT id FROM tags WHERE namespace=?1 AND name_norm=?2")?
        .query_row(params![namespace, normalized], |r| r.get(0))?)
}

/// 标签和作品之间的关联。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkTag {
    pub work_id: WorkId,
    pub tag_id: TagId,
    pub source: TagSource,
    pub confidence: f64,
    pub confirmed: bool,
    pub created_at: i64,
}

/// 在写事务中添加标签关联。自动来源遵守否决且不会覆盖更高优先级来源。
/// 手动添加解除否决。若实际写入关联则返回 true。
pub fn add(tx: &Transaction<'_>, tag: WorkTag) -> Result<bool, DbError> {
    add_in(tx, tag, false)
}

// 阅读面板在动作事务里逐个核对并消费原建议编号，旧手动入口则按目标清理。
fn add_in(tx: &Transaction<'_>, tag: WorkTag, clear_pending: bool) -> Result<bool, DbError> {
    if !(0.0..=1.0).contains(&tag.confidence) {
        return Err(DbError::InvalidArgument("标签置信度须为 0 至 1"));
    }
    if tag.source == TagSource::Manual {
        policy::restore(tx, tag.work_id.0, tag.tag_id.0, clear_pending)?;
    } else if policy::protect_target(tx, tag.work_id.0, tag.tag_id.0)? {
        return Ok(false);
    }
    let changed =
        tx.prepare_cached(concat!(
            "INSERT INTO work_tags(work_id,tag_id,source,confidence,confirmed,created_at)
         SELECT ?1,?2,?3,?4,?5,?6 WHERE NOT EXISTS
            (SELECT 1 FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2)
         ON CONFLICT(work_id,tag_id) DO UPDATE SET source=excluded.source,
            confidence=excluded.confidence,confirmed=max(work_tags.confirmed,excluded.confirmed)
         WHERE ?7 >= ",
            source_priority!("work_tags.source")
        ))?
        .execute(params![
            tag.work_id,
            tag.tag_id,
            tag.source,
            tag.confidence,
            tag.confirmed,
            tag.created_at,
            tag.source.priority()
        ])? != 0;
    if changed && tag.source == TagSource::Manual {
        policy::choose(
            tx,
            tag.work_id.0,
            tag.tag_id.0,
            &[],
            false,
            true,
            tag.created_at,
        )?;
    }
    Ok(changed)
}

/// 添加一条已确认的手动标签关联并解除否决。
pub fn add_manual(
    tx: &Transaction<'_>,
    work_id: WorkId,
    tag_id: TagId,
    now: i64,
) -> Result<(), DbError> {
    add_in(
        tx,
        WorkTag {
            work_id,
            tag_id,
            source: TagSource::Manual,
            confidence: 1.0,
            confirmed: true,
            created_at: now,
        },
        true,
    )?;
    Ok(())
}

/// 在写事务中手动删除标签关联，对实际移除的关联记录否决，包括仅手动来源。
pub fn remove(tx: &Transaction<'_>, work: WorkId, tag: TagId, now: i64) -> Result<bool, DbError> {
    if !tx
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM work_tags WHERE work_id=?1 AND tag_id=?2)")?
        .query_row(params![work, tag], |r| r.get::<_, bool>(0))?
    {
        return Ok(false);
    }
    policy::remove(tx, work.0, tag.0, now)?;
    Ok(tx
        .prepare_cached("DELETE FROM work_tags WHERE work_id=?1 AND tag_id=?2")?
        .execute(params![work, tag])?
        != 0)
}

/// 在写事务中批量删除作品上指定来源的标签关联。自动重算不会产生人工否决。
pub fn delete_source(
    tx: &Transaction<'_>,
    work: WorkId,
    source: TagSource,
) -> Result<usize, DbError> {
    Ok(tx.execute(
        "DELETE FROM work_tags WHERE work_id=?1 AND source=?2 AND NOT EXISTS(SELECT 1 FROM reading_choices r WHERE r.work_id=work_tags.work_id AND r.tag_id=work_tags.tag_id)",
        params![work, source],
    )?)
}

/// 在读连接或写事务上检查作品和标签的组合是否被手工否决。
pub fn is_vetoed(conn: &Connection, work: WorkId, tag: TagId) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=?1 AND tag_id=?2)",
        params![work, tag],
        |r| r.get(0),
    )?)
}

/// 在读连接上按命名空间和归一化名称前缀查找标签，附带作品数。
pub fn list(
    conn: &Connection,
    namespace: Option<TagNamespace>,
    prefix: Option<&str>,
    limit: u16,
) -> Result<Vec<Tag>, DbError> {
    if !(1..=500).contains(&limit) {
        return Err(DbError::InvalidArgument("标签条数须为 1 至 500"));
    }
    let normalized = prefix.map(normalize);
    let normalized = normalized.as_deref().map(str::trim);
    let mut stmt = conn.prepare(
        "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags wt WHERE wt.tag_id=t.id)
         FROM tags t WHERE (?1 IS NULL OR t.namespace=?1)
         AND (?2 IS NULL OR substr(t.name_norm,1,length(?2))=?2)
         ORDER BY t.name_norm,t.namespace,t.id LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![namespace, normalized, limit], tag_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 标签使用量及可供用户合并的规范名。
#[derive(Debug)]
pub struct TagUsage {
    pub tag: Tag,
    pub alias_of: Option<String>,
    pub ip_names: Option<crate::naming::IpNames>,
    pub aliases: Vec<tag_aliases::TagAlias>,
    pub other_names: Vec<String>,
}

/// 按作品数及标签 ID 稳定排序的一页标签。
#[derive(Debug)]
pub struct UsagePage {
    pub items: Vec<TagUsage>,
    pub next: Option<i64>,
}

/// 分页查询标签使用量，支持按命名空间和名称搜索。
pub fn usage(
    conn: &Connection,
    namespace: Option<TagNamespace>,
    query: Option<&str>,
    cursor: Option<i64>,
    limit: u32,
) -> Result<UsagePage, DbError> {
    let view = conn.unchecked_transaction()?;
    usage_in(
        &view,
        namespace,
        query,
        cursor,
        limit,
        std::iter::empty(),
        None,
    )
}

fn usage_in(
    view: &Connection,
    namespace: Option<TagNamespace>,
    query: Option<&str>,
    cursor: Option<i64>,
    limit: u32,
    extra: impl Iterator<Item = i64>,
    exact_name: Option<&str>,
) -> Result<UsagePage, DbError> {
    let offset = cursor.unwrap_or(0);
    if limit == 0 || offset < 0 {
        return Err(DbError::InvalidArgument("标签分页参数无效"));
    }
    let limit = limit.min(200) as usize;
    let query = query.map(search_fold);
    let entries = tag_aliases::list(view)?;
    let aliases = Aliases::from_list(&entries);
    let groups = crate::naming::groups::Groups::with_aliases(view, &entries)?;
    // 同一页只规范化每个别名目标一次，保留原列表顺序和同名不同分类。
    let mut by_target = std::collections::HashMap::new();
    for entry in entries {
        if let Some((ns, name)) = &entry.target {
            by_target
                .entry((*ns, normalize(name).trim().to_owned()))
                .or_insert_with(Vec::new)
                .push(entry);
        }
    }
    let hits: Vec<_> = groups
        .groups
        .iter()
        .filter(|g| query.as_ref().is_some_and(|q| g.matches(q, true)))
        .flat_map(|g| g.tags.iter().map(|(id, _)| id.0))
        .chain(extra)
        .collect();
    let mut stmt = view.prepare_cached(
        "SELECT t.id,t.namespace,t.name,
                 (SELECT count(*) FROM work_tags WHERE tag_id=t.id) AS works
         FROM tags t
         WHERE (?1 IS NULL OR t.namespace=?1)
           AND (?2 IS NULL OR t.name_norm=?6 OR instr(coalesce(t.search_key,t.name_norm),?2)>0 OR t.id IN (SELECT value FROM json_each(?5)))
         ORDER BY CASE WHEN t.name_norm=?6 THEN -1
                   WHEN ?2 IS NULL OR instr(coalesce(t.search_key,t.name_norm),?2)>0 THEN 0 ELSE 1 END,
                  works DESC,t.id LIMIT ?3 OFFSET ?4",
    )?;
    let rows = stmt.query_map(
        params![
            namespace,
            query,
            limit + 1,
            offset,
            serde_json::json!(hits).to_string(),
            exact_name
        ],
        tag_from_row,
    )?;
    // 词表和模糊关键词也会指向尚未建档的名字。只推荐本库中另一个正式标签。
    let mut target = view
        .prepare_cached("SELECT name FROM tags WHERE namespace=?1 AND name_norm=?2 AND id<>?3")?;
    let mut items = Vec::new();
    let mut next = None;
    for tag in rows {
        let tag = tag?;
        if items.len() == limit {
            next = offset.checked_add(limit as i64);
            break;
        }
        let alias_of = match aliases.resolve_tag(tag.namespace, &tag.name) {
            Some((ns, name)) => target
                .query_row(params![ns, normalize(name).trim(), tag.id], |r| r.get(0))
                .optional()?,
            None => None,
        };
        let group = groups.get(tag.namespace, &tag.name);
        let ip_names = group.and_then(|g| g.official.clone());
        let other_names = group
            .into_iter()
            .flat_map(|g| &g.names)
            .filter(|(name, _)| *name != tag.name)
            .map(|(name, _)| name.clone())
            .collect();
        let aliases = by_target
            .get(&(tag.namespace, normalize(&tag.name).trim().to_owned()))
            .cloned()
            .unwrap_or_default();
        items.push(TagUsage {
            tag,
            alias_of,
            ip_names,
            aliases,
            other_names,
        });
    }
    Ok(UsagePage { items, next })
}

// 做决定时可能还没有此标签。改名或合并前绑定旧规范名，别名随后被撤销也保持有效。
fn bind_decisions(c: &Connection, tag: &Tag) -> Result<(), DbError> {
    if c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))? < 24 {
        return Ok(());
    }
    let key = super::suggestions::comparison_key(tag.namespace, &tag.name);
    c.execute(
        "UPDATE reading_blocks SET tag_id=?1 WHERE tag_id IS NULL AND id IN
        (SELECT block_id FROM reading_block_keys WHERE namespace=?2 AND key=?3)",
        params![tag.id, tag.namespace, key],
    )?;
    c.execute(
        "UPDATE reading_denials SET tag_id=?1
        WHERE tag_id IS NULL AND namespace=?2 AND key=?3",
        params![tag.id, tag.namespace, key],
    )?;
    Ok(())
}

// 双方任一作品已有相反的人工决定时，拒绝整笔合并，避免删除旧关联或复活否决。
pub(crate) fn check_destination(c: &Connection, from: &Tag, to: &Tag) -> Result<(), DbError> {
    // 仅合并会删除来源 ID。预检和最终写事务共用此检查，防止确认期间新增引用。
    if from.id != to.id {
        let names = super::collections::tag_references(c, from.id)?;
        if !names.is_empty() {
            return Err(DbError::TagCollections(names));
        }
    }
    let blocked: bool = c.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM work_tags w JOIN tag_vetoes v ON v.work_id=w.work_id
             WHERE (w.tag_id=?1 AND v.tag_id=?2) OR (w.tag_id=?2 AND v.tag_id=?1)
           UNION ALL SELECT 1 FROM work_tags w JOIN tag_suggestions s ON s.work_id=w.work_id
             WHERE s.state='rejected' AND ((w.tag_id=?1 AND s.namespace=?3 AND s.name_norm=?4)
               OR (?1<>?2 AND w.tag_id=?2 AND s.namespace=?5 AND s.name_norm=?6))
           UNION ALL SELECT 1 FROM tag_suggestions s JOIN tag_vetoes v ON v.work_id=s.work_id
             WHERE s.state='pending' AND ((v.tag_id=?1 AND s.namespace=?3 AND s.name_norm=?4)
               OR (?1<>?2 AND v.tag_id=?2 AND s.namespace=?5 AND s.name_norm=?6))
        )",
        params![
            from.id,
            to.id,
            to.namespace,
            normalize(&to.name).trim(),
            from.namespace,
            normalize(&from.name).trim()
        ],
        |r| r.get(0),
    )?;
    // 旧库迁移验证也复用本函数，24 之前尚无原词否决。
    let denied = c.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))? >= 24
        && c.query_row(
            "SELECT EXISTS(SELECT 1 FROM work_tags w JOIN reading_denials d ON d.work_id=w.work_id
             WHERE (w.tag_id=?1 AND d.namespace=?3 AND d.key=?4)
                OR (?1<>?2 AND w.tag_id=?2 AND d.namespace=?5 AND d.key=?6))",
            params![
                from.id,
                to.id,
                to.namespace,
                super::suggestions::comparison_key(to.namespace, &to.name),
                from.namespace,
                super::suggestions::comparison_key(from.namespace, &from.name)
            ],
            |r| r.get::<_, bool>(0),
        )?;
    if blocked || denied {
        return Err(DbError::Conflict(
            "部分关联作品曾拒绝或移除这个标签。已保留原标签，请换一个名称或先核对这些作品。",
        ));
    }
    Ok(())
}

/// 在同一事务内合并标签，返回受影响的作品 ID。
pub fn merge(tx: &Transaction<'_>, from: TagId, to: TagId) -> Result<Vec<WorkId>, DbError> {
    let from_tag = get(tx, from)?;
    if from == to {
        return Ok(Vec::new());
    }
    let to_tag = get(tx, to)?;
    check_destination(tx, &from_tag, &to_tag)?;
    let works = affected_works(tx, &from_tag)?;
    targets::bind(tx, &from_tag, &to_tag, &works)?;
    bind_decisions(tx, &from_tag)?;
    tx.execute(
        concat!(
            "INSERT INTO work_tags(work_id,tag_id,source,confidence,confirmed,created_at)
             SELECT work_id,?2,source,confidence,confirmed,created_at FROM work_tags WHERE tag_id=?1
             ON CONFLICT(work_id,tag_id) DO UPDATE SET confirmed=max(work_tags.confirmed,excluded.confirmed),
             source=CASE WHEN ", source_priority!("excluded.source"),
            " > ", source_priority!("work_tags.source"),
            " THEN excluded.source ELSE work_tags.source END,
             confidence=CASE WHEN ", source_priority!("excluded.source"),
            " > ", source_priority!("work_tags.source"),
            " THEN excluded.confidence ELSE work_tags.confidence END"
        ),
        params![from, to],
    )?;
    tx.execute(
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at)
         SELECT work_id,?2,created_at FROM tag_vetoes WHERE tag_id=?1
         ON CONFLICT(work_id,tag_id) DO NOTHING",
        params![from, to],
    )?;
    move_suggestions(tx, &from_tag, to_tag.namespace, &to_tag.name)?;
    tag_aliases::remember_old_name(tx, &from_tag, to_tag.namespace, &to_tag.name, now_ms())?;
    local_name(tx, &from_tag, &to_tag)?;
    if tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))? >= 24 {
        policy::merge(tx, from.0, to.0)?;
    }
    tx.execute("DELETE FROM tags WHERE id=?1", [from])?;
    Ok(works)
}

// 全局别名无法同时表示两个分类的同名标签。另存来源分类和稳定 ID，合并时一并迁移。
fn local_name(tx: &Transaction<'_>, from: &Tag, to: &Tag) -> Result<(), DbError> {
    let now = now_ms();
    if from.id != to.id {
        tx.execute("UPDATE settings SET value=?1,updated_at=?2 WHERE key GLOB 'local.renamed.*' AND value=?3",params![to.id.0.to_string(),now,from.id.0.to_string()])?;
    }
    let old = normalize(&from.name);
    let new = normalize(&to.name);
    if from.namespace != to.namespace || old.trim() != new.trim() {
        let key = format!(
            "local.renamed.{}",
            serde_json::json!([from.namespace, old.trim()])
        );
        tx.execute(
            "INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
            params![key, to.id.0.to_string(), now],
        )?;
    }
    Ok(())
}

fn affected_works(conn: &Connection, tag: &Tag) -> Result<Vec<WorkId>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT work_id FROM work_tags WHERE tag_id=?1
         UNION SELECT work_id FROM tag_vetoes WHERE tag_id=?1
         UNION SELECT work_id FROM tag_suggestions WHERE namespace=?2 AND name_norm=?3",
    )?;
    let normalized = normalize(&tag.name);
    let rows = stmt.query_map(params![tag.id, tag.namespace, normalized.trim()], |row| {
        row.get(0)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn move_suggestions(
    tx: &Transaction<'_>,
    from: &Tag,
    namespace: TagNamespace,
    name: &str,
) -> Result<(), DbError> {
    let from_norm = normalize(&from.name);
    let to_norm = normalize(name);
    if from.namespace != namespace || from_norm.trim() != to_norm.trim() {
        // 合并时目标已实际关联，旧名下的本地待选失去作用。
        // 限定旧键和来源，不清理其他作品上的同名记录，也不触碰拒绝和其他来源。
        tx.execute(
            "DELETE FROM tag_suggestions AS src
             WHERE namespace=?1 AND name_norm=?2 AND origin='local' AND state='pending'
             AND EXISTS(SELECT 1 FROM work_tags w JOIN tags t ON t.id=w.tag_id
                        WHERE w.work_id=src.work_id AND t.namespace=?3 AND t.name_norm=?4)",
            params![from.namespace, from_norm.trim(), namespace, to_norm.trim()],
        )?;
        // 同一作品目标已有记录时保留原目标 ID，拒绝优先于待确认。
        tx.execute(
            "UPDATE tag_suggestions AS dst SET state='rejected'
             WHERE namespace=?3 AND name_norm=?4 AND state='pending' AND EXISTS(
               SELECT 1 FROM tag_suggestions src WHERE src.work_id=dst.work_id
                 AND src.namespace=?1 AND src.name_norm=?2 AND src.state='rejected'
             )",
            params![from.namespace, from_norm.trim(), namespace, to_norm.trim()],
        )?;
        tx.execute(
            "DELETE FROM tag_suggestions AS src WHERE namespace=?1 AND name_norm=?2 AND EXISTS(
               SELECT 1 FROM tag_suggestions dst WHERE dst.work_id=src.work_id
                 AND dst.namespace=?3 AND dst.name_norm=?4
             )",
            params![from.namespace, from_norm.trim(), namespace, to_norm.trim()],
        )?;
    }
    tx.execute(
        "UPDATE tag_suggestions SET namespace=?3,name_norm=?4,name=?5
         WHERE namespace=?1 AND name_norm=?2",
        params![
            from.namespace,
            from_norm.trim(),
            namespace,
            to_norm.trim(),
            name
        ],
    )?;
    Ok(())
}

/// 改名并更新搜索键，同命名空间撞名时合并到已有标签。
pub fn rename(tx: &Transaction<'_>, id: TagId, name: &str) -> Result<(Tag, Vec<WorkId>), DbError> {
    rename_in(tx, id, get(tx, id)?.namespace, name)
}

/// 保留原 ID 调整分类和名称，冲突时沿用合并路径。
pub(crate) fn rename_in(
    tx: &Transaction<'_>,
    id: TagId,
    namespace: TagNamespace,
    name: &str,
) -> Result<(Tag, Vec<WorkId>), DbError> {
    let from = get(tx, id)?;
    let normalized = normalize(name);
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(DbError::InvalidArgument("标签名不能为空"));
    }
    let target = tx
        .query_row(
            "SELECT id FROM tags WHERE namespace=?1 AND name_norm=?2 AND id<>?3",
            params![namespace, normalized, id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(target) = target {
        let works = merge(tx, id, target)?;
        return Ok((get(tx, target)?, works));
    }
    let to = Tag {
        id,
        namespace,
        name: name.into(),
        work_count: 0,
    };
    check_destination(tx, &from, &to)?;
    let works = affected_works(tx, &from)?;
    targets::bind(tx, &from, &to, &works)?;
    bind_decisions(tx, &from)?;
    move_suggestions(tx, &from, namespace, name)?;
    tx.execute(
        "UPDATE tags SET name=?2,name_norm=?3,search_key=?4,namespace=?5 WHERE id=?1",
        params![id, name, normalized, search_fold(name), namespace],
    )?;
    tag_aliases::remember_old_name(tx, &from, namespace, name, now_ms())?;
    let result = get(tx, id)?;
    local_name(tx, &from, &result)?;
    Ok((result, works))
}

text_enum! {
    /// 系列或系列归属的来源。
    SeriesSource { Manual => "manual", Folder => "folder", Rule => "rule" }
}

/// 在写事务中按归一化系列名取得或创建系列，保留原有名称和来源。
pub fn get_or_create_series(
    tx: &Transaction<'_>,
    name: &str,
    source: SeriesSource,
    now: i64,
) -> Result<SeriesId, DbError> {
    let normalized = normalize(name);
    let normalized = normalized.trim();
    if normalized.is_empty() {
        return Err(DbError::InvalidArgument("系列名不能为空"));
    }
    tx.prepare_cached(
        "INSERT INTO series(name,name_norm,search_key,source,created_at) VALUES (?1,?2,?3,?4,?5)
         ON CONFLICT(name_norm) DO NOTHING",
    )?
    .execute(params![name, normalized, search_fold(name), source, now])?;
    Ok(tx
        .prepare_cached("SELECT id FROM series WHERE name_norm=?1")?
        .query_row([normalized], |r| r.get(0))?)
}

/// 按卷号返回系列成员，未编号作品排在最后。
pub fn series_members(conn: &Connection, id: SeriesId) -> Result<Vec<WorkId>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT work_id FROM work_series WHERE series_id=? ORDER BY ordinal ASC NULLS LAST,work_id",
    )?;
    let ids = stmt.query_map([id], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// 在同一事务中检查重名并更新检索键，返回需要刷新的作品。
pub fn rename_series(
    tx: &Transaction<'_>,
    id: SeriesId,
    name: &str,
) -> Result<Vec<WorkId>, DbError> {
    let name = name.trim();
    let norm = normalize(name);
    let norm = norm.trim();
    if norm.is_empty() || name.chars().count() > 128 {
        return Err(DbError::InvalidArgument("系列名需为 1–128 个字符"));
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM series WHERE name_norm=? AND id<>?)",
        params![norm, id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(DbError::Conflict("系列名称已存在"));
    }
    if tx.execute(
        "UPDATE series SET name=?,name_norm=?,search_key=? WHERE id=?",
        params![name, norm, search_fold(name), id],
    )? == 0
    {
        return Err(DbError::NotFound);
    }
    // 用户显式改名的系列晋升为 manual 归属，防止后续扫描或目录规则将其还原。
    tx.execute(
        "UPDATE work_series SET source='manual' WHERE series_id=?",
        [id],
    )?;
    series_members(tx, id)
}

/// 仅解散逻辑系列，返回原成员供刷新。
pub fn series_delete(tx: &Transaction<'_>, id: SeriesId) -> Result<Vec<WorkId>, DbError> {
    let ids = series_members(tx, id)?;
    tx.execute("DELETE FROM work_series WHERE series_id=?", [id])?;
    if tx.execute("DELETE FROM series WHERE id=?", [id])? == 0 {
        return Err(DbError::NotFound);
    }
    Ok(ids)
}

/// 指定有效成员版本，或恢复按序选择封面。
pub fn series_set_cover(
    tx: &Transaction<'_>,
    id: SeriesId,
    edition: Option<super::EditionId>,
) -> Result<SeriesSummary, DbError> {
    if let Some(e) = edition {
        if !tx.query_row("SELECT EXISTS(SELECT 1 FROM work_series ws JOIN editions e ON e.work_id=ws.work_id WHERE ws.series_id=? AND e.id=? AND e.status='ok')",params![id,e],|r|r.get::<_,bool>(0))? {
            return Err(DbError::InvalidArgument("请选择系列内的有效版本"));
        }
    }
    if tx.execute(
        "UPDATE series SET cover_edition_id=? WHERE id=?",
        params![edition, id],
    )? == 0
    {
        return Err(DbError::NotFound);
    }
    series_summary(tx, id)
}

/// 拼贴中的一个有效版本。
#[derive(Debug, PartialEq)]
pub struct PreviewCover {
    pub edition_id: super::EditionId,
    pub cover_rev: String,
}

pub(crate) fn preview_covers(
    conn: &Connection,
    ids: &[super::EditionId],
    opts: &super::settings::Settings,
) -> rusqlite::Result<Vec<PreviewCover>> {
    let mut stmt = conn.prepare_cached(
        "SELECT size_bytes,mtime_ns,fp,fp_algo,page_count FROM editions WHERE id=?1",
    )?;
    ids.iter()
        .map(|&edition_id| {
            stmt.query_row([edition_id], |r| {
                let rev = crate::thumbs::cover_rev(
                    super::editions::fingerprint(r, 2, 3)?,
                    r.get(0)?,
                    r.get(1)?,
                    opts.thumb_size,
                    opts.thumb_quality as u8,
                );
                Ok(PreviewCover {
                    edition_id,
                    cover_rev: crate::thumbs::page_cover_rev(
                        rev,
                        crate::thumbs::cover_page(conn, edition_id, r.get(4)?)?,
                    ),
                })
            })
        })
        .collect()
}

/// 系列联想项及关联作品数。
#[derive(Debug, PartialEq)]
pub struct SeriesSummary {
    pub preview_covers: Vec<PreviewCover>,
    pub cover_edition_id: Option<super::EditionId>,
    pub cover_rev: Option<String>,
    pub id: SeriesId,
    pub name: String,
    pub work_count: i64,
}

const SERIES_QUERY: &str = "SELECT s.id,s.name,
    (SELECT count(*) FROM work_series WHERE series_id=s.id) AS work_count,
    cover.id,cover.size_bytes,cover.mtime_ns,cover.fp,cover.fp_algo,cover.page_count
    FROM series s LEFT JOIN editions cover ON cover.id=coalesce(
        (SELECT e.id FROM editions e JOIN work_series ws ON ws.work_id=e.work_id
         WHERE e.id=s.cover_edition_id AND e.status='ok' AND ws.series_id=s.id),
        (SELECT e.id FROM work_series ws JOIN editions e ON e.work_id=ws.work_id
        WHERE ws.series_id=s.id AND e.status='ok'
        ORDER BY (e.page_count>0 AND (SELECT count(*) FROM page_marks m
            WHERE m.edition_id=e.id AND m.kind='ad' AND m.page_index<e.page_count)=e.page_count),
            ws.ordinal ASC NULLS LAST,ws.work_id,e.id LIMIT 1
    ))";

fn series_row(
    conn: &Connection,
    row: &rusqlite::Row<'_>,
    opts: &super::settings::Settings,
) -> rusqlite::Result<SeriesSummary> {
    let cover_edition_id = row.get::<_, Option<super::EditionId>>(3)?;
    let cover_rev = if let Some(id) = cover_edition_id {
        Some(crate::thumbs::page_cover_rev(
            crate::thumbs::cover_rev(
                super::editions::fingerprint(row, 6, 7)?,
                row.get(4)?,
                row.get(5)?,
                opts.thumb_size,
                opts.thumb_quality as u8,
            ),
            crate::thumbs::cover_page(conn, id, row.get(8)?)?,
        ))
    } else {
        None
    };
    let id: SeriesId = row.get(0)?;
    let mut stmt = conn.prepare_cached(
        "SELECT e.id FROM work_series ws JOIN editions e ON e.work_id=ws.work_id
      WHERE ws.series_id=?1 AND e.status='ok' AND e.id IS NOT ?2
      AND e.id=(SELECT min(v.id) FROM editions v WHERE v.work_id=ws.work_id AND v.status='ok')
      AND e.work_id IS NOT (SELECT work_id FROM editions WHERE id=?2)
      ORDER BY ws.ordinal ASC NULLS LAST,ws.work_id LIMIT 3",
    )?;
    let ids = stmt
        .query_map((id, cover_edition_id), |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut previews = preview_covers(conn, &ids, opts)?;
    if let (Some(edition_id), Some(rev)) = (cover_edition_id, &cover_rev) {
        previews.insert(
            0,
            PreviewCover {
                edition_id,
                cover_rev: rev.clone(),
            },
        );
    }
    Ok(SeriesSummary {
        preview_covers: previews,
        id: row.get(0)?,
        name: row.get(1)?,
        work_count: row.get(2)?,
        cover_edition_id,
        cover_rev,
    })
}

pub(super) fn series_summary(conn: &Connection, id: SeriesId) -> Result<SeriesSummary, DbError> {
    let opts = super::settings::get(conn)?;
    Ok(
        conn.query_row(&format!("{SERIES_QUERY} WHERE s.id=?1"), [id], |row| {
            series_row(conn, row, &opts)
        })?,
    )
}

/// 按名称或折叠检索键查找系列，优先展示关联作品较多的系列。
pub fn list_series(
    conn: &Connection,
    query: Option<&str>,
    limit: u32,
) -> Result<Vec<SeriesSummary>, DbError> {
    let query = query.unwrap_or_default().trim();
    let mut stmt = conn.prepare_cached(&format!(
        "{SERIES_QUERY} WHERE (instr(s.name_norm,?1)>0 OR (?2<>'' AND instr(s.search_key,?2)>0))
          AND (s.source='manual' OR EXISTS(SELECT 1 FROM work_series ws WHERE ws.series_id=s.id))
         ORDER BY work_count DESC,s.name_norm,s.id LIMIT ?3"
    ))?;
    let opts = super::settings::get(conn)?;
    let rows = stmt
        .query_map(
            params![normalize(query), search_fold(query), limit.max(1)],
            |row| series_row(conn, row, &opts),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// 移除单本归属，同时清理不再关联作品的系列。
pub fn remove_series(
    tx: &Transaction<'_>,
    work: WorkId,
    series_id: SeriesId,
) -> Result<bool, DbError> {
    let changed = tx.execute(
        "DELETE FROM work_series WHERE work_id=?1 AND series_id=?2",
        params![work, series_id],
    )?;
    tx.execute(
        "DELETE FROM series WHERE id=?1
         AND NOT EXISTS(SELECT 1 FROM work_series WHERE series_id=?1)",
        [series_id],
    )?;
    Ok(changed > 0)
}

/// 作品的系列归属与可选序号。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkSeries {
    pub work_id: WorkId,
    pub series_id: SeriesId,
    pub ordinal: Option<f64>,
    pub source: SeriesSource,
}

/// 在写事务中设置系列归属和序号，自动更新保留手动关联。
pub fn set_series(tx: &Transaction<'_>, series: WorkSeries) -> Result<bool, DbError> {
    if series.ordinal.is_some_and(|ordinal| !ordinal.is_finite()) {
        return Err(DbError::InvalidArgument("系列序号须为有限数值"));
    }
    Ok(tx.execute(
        "INSERT INTO work_series(work_id,series_id,ordinal,source) VALUES (?1,?2,?3,?4)
         ON CONFLICT(work_id,series_id) DO UPDATE SET ordinal=excluded.ordinal,source=excluded.source
         WHERE work_series.source<>'manual' OR excluded.source='manual'",
        params![series.work_id, series.series_id, series.ordinal, series.source],
    )? != 0)
}

/// 在写事务中删除作品上指定来源的系列归属。
pub fn delete_series_source(
    tx: &Transaction<'_>,
    work: WorkId,
    source: SeriesSource,
) -> Result<usize, DbError> {
    Ok(tx.execute(
        "DELETE FROM work_series WHERE work_id=?1 AND source=?2",
        params![work, source],
    )?)
}
