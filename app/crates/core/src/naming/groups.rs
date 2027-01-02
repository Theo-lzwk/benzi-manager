//! 按命名空间连接内置写法、用户别名和已有原作。
use super::{dictionary::IP, ip_key, IpNames};
use crate::{
    db::repo::{
        normalize,
        tag_aliases::{self, TagAlias},
        tags::TagNamespace as Ns,
        TagId,
    },
    error::DbError,
    query::search_fold,
};
use rusqlite::Connection;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Clone)]
pub(crate) struct Group {
    pub namespace: Ns,
    pub names: Vec<(String, String)>,
    pub official: Option<IpNames>,
    pub tags: Vec<(TagId, String)>,
}
impl Group {
    /// 用已折叠的搜索词检查组内名字，按需允许子串匹配。
    pub fn matches(&self, n: &str, partial: bool) -> bool {
        self.names
            .iter()
            .any(|(_, key)| key == n || partial && key.contains(n))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Groups {
    index: HashMap<(Ns, String), usize>,
    pub groups: Vec<Group>,
}
fn key(ns: Ns, name: &str) -> (Ns, String) {
    (
        ns,
        if ns == Ns::Ip {
            ip_key(name)
        } else {
            normalize(name).trim().to_owned()
        },
    )
}

static BUILTIN: LazyLock<Groups> = LazyLock::new(|| {
    let mut data = Groups::default();
    for (official, aliases) in &IP.entries {
        let id = data.insert(Ns::Ip, &official.en);
        data.groups[id].official = Some(official.clone());
        for alias in aliases {
            data.link(Ns::Ip, &official.en, alias);
        }
    }
    data
});

impl Groups {
    fn insert(&mut self, ns: Ns, name: &str) -> usize {
        let id = *self.index.entry(key(ns, name)).or_insert_with(|| {
            self.groups.push(Group {
                namespace: ns,
                names: vec![],
                official: None,
                tags: vec![],
            });
            self.groups.len() - 1
        });
        let names = &mut self.groups[id].names;
        if !names.iter().any(|(x, _)| x == name) {
            names.push((name.into(), search_fold(name)));
        }
        id
    }
    // 合并时重定向整个连通分量，别名的读取顺序不影响结果。
    fn link(&mut self, ns: Ns, a: &str, b: &str) {
        let first = self.insert(ns, a);
        let second = self.insert(ns, b);
        if first == second {
            return;
        }
        let (keep, drop) = (first.min(second), first.max(second));
        let removed = &mut self.groups[drop];
        let official = removed.official.take();
        let names = std::mem::take(&mut removed.names);
        for (name, _) in &names {
            self.index.insert(key(ns, name), keep);
        }
        let group = &mut self.groups[keep];
        group.names.extend(names);
        group.official = group.official.take().or(official);
    }
    pub(crate) fn load(conn: &Connection) -> Result<Self, DbError> {
        Self::with_aliases(conn, &tag_aliases::list(conn)?)
    }
    fn from_aliases(aliases: &[TagAlias]) -> Self {
        let mut data = BUILTIN.clone();
        for alias in aliases {
            if let Some((ns, name)) = &alias.target {
                data.link(*ns, name, &alias.pattern);
            }
        }
        data
    }
    // 单作只在遇到原作或普通词时才查询原作分类。ip_key 会忽略标点，
    // 现有 name_norm 索引不足以区分，不能只查完全相同的字符串。
    pub(crate) fn for_reading(
        conn: &Connection,
        aliases: &[TagAlias],
        words: &[&str],
    ) -> Result<Self, DbError> {
        if words.is_empty() {
            return Ok(Self::default());
        }
        let mut data = Self::from_aliases(aliases);
        let wanted = words
            .iter()
            .map(|name| data.insert(Ns::Ip, name))
            .collect::<std::collections::HashSet<_>>();
        let mut stmt = conn.prepare_cached("SELECT id,name FROM tags WHERE namespace='ip'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            if let Some(&id) = data
                .index
                .get(&key(Ns::Ip, &name))
                .filter(|id| wanted.contains(id))
            {
                data.groups[id].tags.push((row.get(0)?, name));
            }
        }
        Ok(data)
    }

    pub(crate) fn with_aliases(conn: &Connection, aliases: &[TagAlias]) -> Result<Self, DbError> {
        let mut data = Self::from_aliases(aliases);
        // 非原作单独成组时原词匹配已经覆盖，只查有别名的身份键。
        let keys: Vec<_> = data.index.keys().filter(|(ns, _)| *ns != Ns::Ip).collect();
        let mut stmt = conn.prepare_cached(
            "SELECT id,namespace,name FROM tags WHERE namespace='ip'
            UNION ALL SELECT t.id,t.namespace,t.name FROM json_each(?1) j JOIN tags t
            ON t.namespace=j.value->>0 AND t.name_norm=j.value->>1 ORDER BY 1",
        )?;
        let mut rows = stmt.query([serde_json::json!(keys).to_string()])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(2)?;
            let id = data.insert(row.get(1)?, &name);
            data.groups[id].tags.push((row.get(0)?, name));
        }
        Ok(data)
    }
    pub(crate) fn get(&self, ns: Ns, name: &str) -> Option<&Group> {
        self.index.get(&key(ns, name)).map(|i| &self.groups[*i])
    }
}
