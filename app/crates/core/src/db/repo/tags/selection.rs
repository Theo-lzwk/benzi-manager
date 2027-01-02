//! 桌面已有标签选择。读候选时就固定身份，不能凭旧的 ID 和显示名另换新身份。
use super::{normalize, policy, search_fold, tag_aliases, Tag, TagId, TagNamespace, TagUsage};
use crate::{
    db::{registration, Database, LibraryDb},
    error::DbError,
    local_metadata::mapping,
    online::Dictionary,
};
use rusqlite::{Connection, Transaction};
use std::{collections::BTreeMap, sync::Arc};
use twox_hash::XxHash3_128;

const STALE: DbError = DbError::Conflict("标签或名称对照已变化，请刷新后重新选择");

#[cfg(test)]
mod commit_tests;

/// 在原写线程上提交桌面已有标签操作。业务闭包在返回前完成选择与文件复核，
/// 最后仅以本库已发布词表保护提交，不在读锁内回调业务、访问缓存或发送结果。
pub fn write_selected<T: Send + 'static>(
    db: &Arc<LibraryDb>,
    expected: Arc<Dictionary>,
    write: impl FnOnce(&Transaction<'_>) -> Result<T, DbError> + Send + 'static,
) -> Result<T, DbError> {
    let library = db.clone();
    db.0.run_on_writer(move |connection| {
        // 事务在闭包返回后才真正提交或回滚，因此读保护必须留在事务外层。
        let mut pinned = None;
        let result = Database::transaction(connection, |tx| {
            let value = write(tx)?;
            let published = library
                .0
                .dictionary
                .try_read()
                .map_err(|_| DbError::Conflict("无法核实本地词表，请刷新后重试"))?;
            if !Arc::ptr_eq(&published, &expected) {
                return Err(DbError::Conflict("本地词表已变化，请刷新后重新选择"));
            }
            pinned = Some(published);
            Ok(value)
        });
        drop(pinned);
        result
    })
}

/// 由当前窗口已绑定的库提供，不接受前端自报的 UID 和代次。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    pub uid: String,
    pub generation: u64,
}

impl Library {
    fn check(&self, conn: &Connection) -> Result<(), DbError> {
        if self.generation == 0
            || registration::identity(conn)? != self.uid
            || !conn
                .prepare_cached("SELECT 1 FROM meta WHERE key='data_generation' AND value=?1")?
                .exists([self.generation.to_string()])?
        {
            return Err(DbError::Conflict("资料库已变化，请重新选择"));
        }
        Ok(())
    }
}

type Originals = Vec<(String, Option<String>)>;

/// 只由候选读快照构造。库身份、实际条目及阅读身份均留在宿主。
#[derive(Clone, Debug)]
pub struct Choice {
    library: Arc<Library>,
    tag: Tag,
    identity: String,
    aliases: u128,
    originals: Option<u128>,
}

fn alias_revision(conn: &Connection) -> Result<u128, DbError> {
    let mut hash = XxHash3_128::new();
    hash.write(&tag_aliases::revision(conn)?.to_le_bytes());
    let mut stmt = conn.prepare_cached(
        "SELECT json_array(id,pattern,pattern_norm,namespace,name) FROM tag_aliases ORDER BY id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        hash.write(row.get::<_, String>(0)?.as_bytes());
    }
    Ok(hash.finish_128())
}

fn original_revision(names: &Originals) -> Result<Option<u128>, DbError> {
    if names.is_empty() {
        return Ok(None);
    }
    let mut hash = XxHash3_128::new();
    hash.write(&serde_json::to_vec(names).map_err(|_| STALE)?);
    Ok(Some(hash.finish_128()))
}

fn identity(conn: &Connection, tag: &Tag) -> Result<(String, String), DbError> {
    let normalized = normalize(&tag.name);
    if tag.id.0 <= 0
        || normalized.trim().is_empty()
        || !conn
            .prepare_cached("SELECT 1 FROM tags WHERE id=? AND name_norm=?")?
            .exists(rusqlite::params![tag.id, normalized.trim()])?
    {
        return Err(STALE);
    }
    let identity = policy::identity(conn, tag.id.0).map_err(|_| STALE)?;
    if !registration::is_id(&identity) {
        return Err(STALE);
    }
    Ok((identity, normalized))
}

impl Choice {
    /// 候选凭据预算估算。库信息在同页共享，单条按独立持有从宽估算。
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + std::mem::size_of::<Library>()
            + self.library.uid.capacity()
            + self.tag.name.capacity()
            + self.identity.capacity()
    }

    /// 从同一页凭据中精确选择一个真实条目。作品数不作为身份。
    pub fn matches(&self, id: TagId, namespace: TagNamespace, name: &str) -> bool {
        self.tag.id == id && self.tag.namespace == namespace && self.tag.name == name
    }

    pub(super) fn current(&self, conn: &Connection) -> Result<Tag, DbError> {
        self.library.check(conn)?;
        let tag = super::get(conn, self.tag.id).map_err(|e| match e {
            DbError::NotFound => STALE,
            _ => e,
        })?;
        if !self.matches(tag.id, tag.namespace, &tag.name)
            || identity(conn, &tag)?.0 != self.identity
        {
            return Err(STALE);
        }
        Ok(tag)
    }

    pub(in crate::db::repo) fn verify(
        &self,
        conn: &Connection,
        dict: &Dictionary,
    ) -> Result<Tag, DbError> {
        let tag = self.current(conn)?;
        let originals = mapping::search_names(conn, dict)?
            .into_iter()
            .filter(|(target, _, _)| target.id == tag.id)
            .map(|(_, raw, translation)| (raw, translation))
            .collect();
        if alias_revision(conn)? != self.aliases || original_revision(&originals)? != self.originals
        {
            return Err(STALE);
        }
        Ok(tag)
    }

    pub(super) fn has_originals(&self) -> bool {
        self.originals.is_some()
    }

    pub(super) fn reading_identity(&self) -> &str {
        &self.identity
    }
}

/// 只在宿主凭据中保存。排序依据或查找条件变化后不能继续旧偏移。
#[derive(Clone, Debug)]
pub struct Cursor {
    library: Library,
    namespace: Option<TagNamespace>,
    query: Option<String>,
    offset: i64,
    revision: u128,
}

impl Cursor {
    /// 与选择同页保留的游标及查询字符串预算。
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.library.uid.capacity()
            + self.query.as_ref().map_or(0, String::capacity)
    }
}

/// 一行正式标签及已核实的原词。命中说明可以同时包含多种写法。
#[derive(Debug)]
pub struct Candidate {
    pub usage: TagUsage,
    pub raw_tags: Vec<String>,
    pub matched_name: bool,
    /// 与正式创建时相同的规范名。保留内部空白、平假名和片假名的差别。
    pub matched_exact_name: bool,
    pub matched_aliases: Vec<String>,
    pub matched_raw_tags: Vec<String>,
    /// 仅命中的译名去重，不与原词数组构成按位配对。
    pub matched_translations: Vec<String>,
    pub choice: Choice,
}

/// 与标签使用量相同的上限、作品数排序和分页规则。
#[derive(Debug)]
pub struct Page {
    pub items: Vec<Candidate>,
    pub next: Option<Cursor>,
}

type RawNames = BTreeMap<TagId, Originals>;

fn original_matches(item: &(String, Option<String>), query: &str) -> bool {
    !query.is_empty()
        && (search_fold(&item.0).contains(query)
            || item
                .1
                .as_ref()
                .is_some_and(|word| search_fold(word).contains(query)))
}

// 仅多页时核对全序列。普通连接的 PRAGMA data_version 不可跨读取连接直接比较。
fn revision(conn: &Connection, aliases: u128, raw: &RawNames) -> Result<u128, DbError> {
    let mut hash = XxHash3_128::new();
    hash.write(&aliases.to_le_bytes());
    // 正式标签增删改名都有原触发器修订。仅再读关联计数索引，不逐条加载全库名字和身份。
    hash.write(&policy::revision(conn)?.to_le_bytes());
    let mut stmt = conn
        .prepare_cached("SELECT tag_id,count(*) FROM work_tags GROUP BY tag_id ORDER BY tag_id")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        hash.write(&row.get::<_, i64>(0)?.to_le_bytes());
        hash.write(&row.get::<_, i64>(1)?.to_le_bytes());
    }
    for (id, names) in raw {
        hash.write(&id.0.to_le_bytes());
        hash.write(&serde_json::to_vec(names).map_err(|_| STALE)?);
    }
    Ok(hash.finish_128())
}

/// 按字面量搜索正式显示名、既有名字组与原词。多个可靠目标逐项列出，绝不猜选。
pub fn candidates(
    conn: &Connection,
    library: Library,
    dict: &Dictionary,
    namespace: Option<TagNamespace>,
    query: Option<String>,
    cursor: Option<Cursor>,
    limit: u32,
) -> Result<Page, DbError> {
    if limit == 0 {
        return Err(DbError::InvalidArgument("标签分页参数无效"));
    }
    if cursor.as_ref().is_some_and(|previous| {
        previous.library != library || previous.namespace != namespace || previous.query != query
    }) {
        return Err(STALE);
    }
    let view = conn.unchecked_transaction()?;
    library.check(&view)?;
    let aliases = alias_revision(&view)?;
    let mut raw = RawNames::new();
    for (tag, word, translation) in mapping::search_names(&view, dict)? {
        raw.entry(tag.id).or_default().push((word, translation));
    }
    let needle = query.as_deref().map(search_fold).unwrap_or_default();
    let extra = raw
        .iter()
        .filter(|(_, names)| names.iter().any(|name| original_matches(name, &needle)))
        .map(|(id, _)| id.0);
    // 精确同名的正式条目跨分类置顶，避免零关联目标被数百条高频子串遮住。
    let normalized = query.as_deref().map(normalize);
    let exact = normalized
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let page = super::usage_in(
        &view,
        namespace,
        query.as_deref(),
        cursor.as_ref().map(|p| p.offset),
        limit,
        extra,
        exact,
    )?;
    let next = if cursor.is_some() || page.next.is_some() {
        let revision = revision(&view, aliases, &raw)?;
        if cursor.is_some_and(|previous| previous.revision != revision) {
            return Err(STALE);
        }
        page.next.map(|offset| Cursor {
            library: library.clone(),
            namespace,
            query,
            offset,
            revision,
        })
    } else {
        None
    };
    let library = Arc::new(library);
    let mut items = Vec::with_capacity(page.items.len());
    for usage in page.items {
        let tag = &usage.tag;
        let (identity, name_norm) = identity(&view, tag)?;
        let originals = raw.remove(&tag.id).unwrap_or_default();
        let matched_aliases = usage
            .other_names
            .iter()
            .filter(|name| !needle.is_empty() && search_fold(name).contains(&needle))
            .cloned()
            .collect();
        let matched_raw_tags = originals
            .iter()
            .filter(|item| original_matches(item, &needle))
            .map(|(raw, _)| raw.clone())
            .collect();
        let matched_translations = originals
            .iter()
            .filter_map(|(_, word)| word.as_ref())
            .filter(|word| !needle.is_empty() && search_fold(word).contains(&needle))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        items.push(Candidate {
            matched_name: !needle.is_empty() && search_fold(&tag.name).contains(&needle),
            matched_exact_name: exact == Some(name_norm.trim()),
            raw_tags: originals.iter().map(|(raw, _)| raw.clone()).collect(),
            matched_aliases,
            matched_raw_tags,
            matched_translations,
            choice: Choice {
                library: library.clone(),
                tag: tag.clone(),
                identity,
                aliases,
                originals: original_revision(&originals)?,
            },
            usage,
        });
    }
    Ok(Page { items, next })
}
