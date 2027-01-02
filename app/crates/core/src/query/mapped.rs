//! 对照表中的名字只扩展到目标 ID，不用于连接其他标签或扩展标题、系列。
use crate::{
    db::repo::{
        tags::{Tag, TagNamespace as Ns},
        TagId,
    },
    error::DbError,
    local_metadata::mapping,
    naming::groups::Groups,
    online::Dictionary,
    query::search_fold,
};
use rusqlite::Connection;
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub(super) struct Name {
    pub id: TagId,
    pub namespace: Ns,
    pub display: String,
    pub alias: String,
    pub key: String,
    qualified: bool,
    unique: bool,
}

impl Name {
    pub fn matches(&self, needle: &str, scope: &str) -> bool {
        if needle.is_empty() {
            return false;
        }
        if self.qualified && !needle.contains(':') {
            // group、language 等同时也是书架分类前缀。保留原分类语义，额外认完整来源词。
            return self.key.split_once(':') == Some((scope, needle));
        }
        let scoped = if matches!(scope, "any" | "tag") {
            self.unique
        } else {
            scope == self.namespace.as_str()
        };
        scoped
            && (self.key == needle || needle.chars().nth(1).is_some() && self.key.contains(needle))
    }
}

fn build(c: &Connection, dict: &Dictionary, groups: &Groups) -> Result<Arc<Vec<Name>>, DbError> {
    let mut names = Vec::new();
    let mut owners = HashMap::new();
    let mut record = |key: String, ns: Ns, id: TagId| {
        for scope in [None, Some(ns)] {
            owners
                .entry((scope, key.clone()))
                .and_modify(|owner| {
                    if *owner != Some(id) {
                        *owner = None;
                    }
                })
                .or_insert(Some(id));
        }
    };
    let terms = mapping::search_names(c, dict)?;
    if terms.is_empty() {
        return Ok(Arc::default());
    }
    // 对照表之外，旧名、手动别名及内置原作也可能占用同一个搜索键。
    for group in &groups.groups {
        for (id, _) in &group.tags {
            for (_, key) in &group.names {
                record(key.clone(), group.namespace, *id);
            }
        }
    }
    // 显示名与另一个来源的原词或译名重合时，普通搜索只保留直接命中。
    let mut stmt = c.prepare_cached("SELECT id,namespace,name FROM tags")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        record(
            search_fold(&row.get::<_, String>(2)?),
            row.get(1)?,
            row.get(0)?,
        );
    }
    for (
        Tag {
            id,
            namespace,
            name,
            ..
        },
        raw,
        translation,
    ) in terms
    {
        let plain = raw.split_once(':').map(|(_, v)| v.trim().to_owned());
        for (alias, qualified) in [
            (Some(raw), plain.is_some()),
            (plain, false),
            (translation, false),
        ] {
            let Some(alias) = alias else { continue };
            let key = search_fold(&alias);
            if key.is_empty() || key == search_fold(&name) {
                continue;
            }
            record(key.clone(), namespace, id);
            names.push(Name {
                id,
                namespace,
                display: name.clone(),
                alias,
                key,
                qualified,
                unique: false,
            });
        }
    }
    names.retain_mut(|n| {
        n.unique = owners[&(None, n.key.clone())].is_some();
        owners[&(Some(n.namespace), n.key.clone())].is_some()
    });
    Ok(Arc::new(names))
}

// data_version 只能在同一连接上比较。缓存随连接借还，读事务中首次搜索才构建。
// 现有只读入口都接受 &Connection，作用域只绑定当前借出的连接，嵌套借用后恢复原值。
pub(crate) struct Cache {
    dictionary: Arc<Dictionary>,
    version: i64,
    names: Arc<Vec<Name>>,
    desktop_epoch: Option<(i64, Arc<()>)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<(usize,Cache)>> = const { RefCell::new(None) };
}

pub(crate) fn with_cache<R>(
    c: &Connection,
    cache: &mut Option<Cache>,
    dictionary: Arc<Dictionary>,
    f: impl FnOnce(&Connection) -> R,
) -> R {
    let cache_entry = cache
        .take()
        .filter(|v| Arc::ptr_eq(&v.dictionary, &dictionary))
        .unwrap_or_else(|| Cache {
            dictionary,
            version: -1,
            names: Arc::default(),
            desktop_epoch: None,
        });
    let previous = ACTIVE.replace(Some((std::ptr::from_ref(c) as usize, cache_entry)));
    struct Restore<'a>(&'a mut Option<Cache>, Option<(usize, Cache)>);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            *self.0 = ACTIVE.replace(self.1.take()).map(|(_, cache)| cache);
        }
    }
    let _guard = Restore(cache, previous);
    f(c)
}

// data_version 不是跨连接的修订号。按本次读事务所在连接签发短期标记，
// 写入或词典切换后旧标记不再可用。连接池不持有桌面索引和任何作品笔记。
pub(super) fn desktop_epoch(c: &Connection) -> Result<(Arc<()>, Arc<Dictionary>), DbError> {
    ACTIVE.with_borrow_mut(|current| {
        let Some((_, cache)) = current
            .as_mut()
            .filter(|(id, _)| *id == std::ptr::from_ref(c) as usize)
        else {
            return Err(DbError::Closed);
        };
        let version = c.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))?;
        let (last, epoch) = cache
            .desktop_epoch
            .get_or_insert_with(|| (version, Arc::new(())));
        if *last != version {
            *last = version;
            *epoch = Arc::new(());
        }
        Ok((epoch.clone(), cache.dictionary.clone()))
    })
}

pub(super) fn load(c: &Connection, groups: &Groups) -> Result<Arc<Vec<Name>>, DbError> {
    ACTIVE.with_borrow_mut(|current| {
        let Some((_, cache)) = current
            .as_mut()
            .filter(|(id, _)| *id == std::ptr::from_ref(c) as usize)
        else {
            return build(c, &Dictionary::default(), groups);
        };
        let version = c.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if version != cache.version {
            cache.names = build(c, &cache.dictionary, groups)?;
            cache.version = version;
        }
        Ok(cache.names.clone())
    })
}
