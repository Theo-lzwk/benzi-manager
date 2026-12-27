//! 用户别名及其重建修订号。

use super::{
    jobs, normalize,
    tags::{Tag, TagNamespace},
};
use crate::{error::DbError, naming};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use std::collections::HashMap;

/// 用户保存的别名。没有目标表示忽略整个字段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagAlias {
    pub id: i64,
    pub pattern: String,
    pub target: Option<(TagNamespace, String)>,
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<TagAlias> {
    let namespace: Option<TagNamespace> = row.get(2)?;
    Ok(TagAlias {
        id: row.get(0)?,
        pattern: row.get(1)?,
        target: namespace
            .map(|ns| Ok::<_, rusqlite::Error>((ns, row.get(3)?)))
            .transpose()?,
    })
}

/// 列出用户保存的别名。
pub fn list(conn: &Connection) -> Result<Vec<TagAlias>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id,pattern,namespace,name FROM tag_aliases ORDER BY pattern_norm,id",
    )?;
    let rows = stmt.query_map([], from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 返回同名标签或已有别名的目标，用于显示具体的冲突提示。
pub fn conflict_owner(
    conn: &Connection,
    id: Option<i64>,
    pattern: &str,
    ns: TagNamespace,
    name: &str,
) -> Result<Option<String>, DbError> {
    let norm = normalize(pattern);
    let owner = conn.query_row(
        "SELECT name FROM tag_aliases WHERE pattern_norm=?1 AND id IS NOT ?2 AND name IS NOT NULL
         UNION ALL SELECT name FROM tags WHERE namespace=?3 AND name_norm=?1 AND name_norm<>?4 LIMIT 1",
        params![norm.trim(), id, ns, normalize(name).trim()],
        |row| row.get(0),
    ).optional()?;
    if owner.is_some() || ns != TagNamespace::Ip {
        return Ok(owner);
    }
    let mut entries = list(conn)?;
    entries.retain(|a| Some(a.id) != id);
    let groups = naming::groups::Groups::with_aliases(conn, &entries)?;
    Ok(groups.get(ns, pattern).and_then(|g| {
        g.tags
            .iter()
            .find(|(_, other)| normalize(other) != normalize(name))
            .map(|(_, other)| other.clone())
    }))
}

/// 新增或编辑一条别名，并在同一事务中登记全库重建。
pub fn upsert(
    tx: &Transaction<'_>,
    id: Option<i64>,
    pattern: &str,
    target: Option<(TagNamespace, &str)>,
    now: i64,
) -> Result<TagAlias, DbError> {
    let normalized = normalize(pattern);
    let pattern_norm = normalized.trim();
    if pattern_norm.is_empty() || target.is_some_and(|(_, name)| normalize(name).trim().is_empty())
    {
        return Err(DbError::InvalidArgument("别名写法及目标名不能为空"));
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tag_aliases WHERE pattern_norm=?1 AND id IS NOT ?2)",
        params![pattern_norm, id],
        |row| row.get::<_, bool>(0),
    )? {
        return Err(DbError::Conflict("已有相同写法的别名"));
    }
    if let Some((ns, name)) = target {
        if conflict_owner(tx, id, pattern, ns, name)?.is_some() {
            return Err(DbError::Conflict("该名字已被其他标签使用"));
        }
    }
    let (namespace, name) = target.unzip();
    let alias =
        if let Some(id) = id {
            tx.query_row(
            "UPDATE tag_aliases SET pattern=?1,pattern_norm=?2,namespace=?3,name=?4,updated_at=?5
             WHERE id=?6 RETURNING id,pattern,namespace,name",
            params![pattern, pattern_norm, namespace, name, now, id],
            from_row,
        ).optional()?.ok_or(DbError::NotFound)?
        } else {
            tx.query_row(
                "INSERT INTO tag_aliases(pattern,pattern_norm,namespace,name,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,?5) RETURNING id,pattern,namespace,name",
                params![pattern, pattern_norm, namespace, name, now],
                from_row,
            )?
        };
    changed(tx, now)?;
    Ok(alias)
}

/// 删除一条用户别名，实际删除时登记全库重建。
pub fn delete(tx: &Transaction<'_>, id: i64, now: i64) -> Result<(), DbError> {
    if tx.execute("DELETE FROM tag_aliases WHERE id=?1", [id])? != 0 {
        changed(tx, now)?;
    }
    Ok(())
}

pub(crate) fn remember_old_name(
    tx: &Transaction<'_>,
    from: &Tag,
    namespace: TagNamespace,
    name: &str,
    now: i64,
) -> Result<(), DbError> {
    let pattern_norm = normalize(&from.name);
    // 只有同一命名空间里归一化后同名（例如只改大小写）才不用记旧名；
    // 跨命名空间合并时，旧写法要指向新的命名空间（S003 D3.1 §7.4.3）。
    let same_key = from.namespace == namespace && pattern_norm.trim() == normalize(name).trim();
    // 仅同步显示大小写不改变匹配规则，删除冗余别名仍须更新修订号。
    let mut rules_changed = !same_key;
    // 已经指向旧标签的别名也跟随标签，连续改名后仍只需匹配一次。
    let mut stmt = tx.prepare("SELECT id,name FROM tag_aliases WHERE namespace=?1")?;
    let aliases = stmt
        .query_map([from.namespace], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, target) in aliases {
        if normalize(&target).trim() == pattern_norm.trim() && (!same_key || target != name) {
            tx.execute(
                "UPDATE tag_aliases SET namespace=?2,name=?3,updated_at=?4 WHERE id=?1",
                params![id, namespace, name, now],
            )?;
        }
    }
    if !same_key {
        tx.execute(
            "INSERT INTO tag_aliases(pattern,pattern_norm,namespace,name,created_at,updated_at)
         VALUES (?1,?2,?3,?4,?5,?5)
         ON CONFLICT(pattern_norm) DO UPDATE SET pattern=excluded.pattern,
         namespace=excluded.namespace,name=excluded.name,updated_at=excluded.updated_at
         WHERE tag_aliases.namespace IS NULL",
            params![from.name, pattern_norm.trim(), namespace, name, now],
        )?;
    }
    // 跨命名空间的同名映射仍负责把旧结构字段转入目标命名空间。
    if from.namespace == namespace {
        rules_changed |= tx.execute(
            "DELETE FROM tag_aliases WHERE namespace=?1 AND name=?2 AND pattern_norm=?3",
            params![namespace, name, normalize(name).trim()],
        )? != 0;
    }
    if rules_changed {
        changed(tx, now)?;
    }
    Ok(())
}

fn changed(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO meta(key,value) VALUES ('suggest.alias_rev','1')
         ON CONFLICT(key) DO UPDATE SET value=CAST(value AS INTEGER)+1",
        [],
    )?;
    jobs::enqueue_suggestions(tx, &[], now)?;
    Ok(())
}

pub(crate) fn revision(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.prepare_cached(
        "SELECT coalesce((SELECT CAST(value AS INTEGER) FROM meta WHERE key='suggest.alias_rev'),0)",
    )?.query_row([], |row| row.get(0))?)
}

#[derive(Default)]
pub(crate) struct Aliases {
    direct: HashMap<String, Option<(TagNamespace, String)>>,
    inferred_ip: HashMap<String, String>,
}

impl Aliases {
    pub(crate) fn from_list(rows: &[TagAlias]) -> Self {
        let aliases: HashMap<_, _> = rows
            .iter()
            .map(|row| {
                (
                    normalize(&row.pattern).trim().to_owned(),
                    row.target.clone(),
                )
            })
            .collect();
        // 从非英文内置写法改名后，解析器产出的英文规范名也应转到显示名。
        let mut resolved = Vec::new();
        for (pattern, target) in &aliases {
            if let Some((TagNamespace::Ip, name)) = target {
                if let Some(canonical) = naming::canonical_ip(pattern) {
                    resolved.push((normalize(canonical), name.clone()));
                }
            }
        }
        resolved.sort();
        let mut inferred_ip = HashMap::new();
        for (key, name) in resolved {
            inferred_ip.entry(key).or_insert(name);
        }
        Self {
            direct: aliases,
            inferred_ip,
        }
    }

    pub(crate) fn load(conn: &Connection) -> Result<Self, DbError> {
        Ok(Self::from_list(&list(conn)?))
    }

    pub(crate) fn has_ignored(&self) -> bool {
        self.direct.values().any(Option::is_none)
    }

    /// 文件名解析用的别名查找。`ip` 为 false 时不用原作推导映射，
    /// 避免同名作者或社团被转成原作。
    pub(crate) fn get(&self, pattern: &str, ip: bool) -> Option<Option<(TagNamespace, &str)>> {
        self.lookup(pattern, ip)
    }

    fn lookup(&self, pattern: &str, ip: bool) -> Option<Option<(TagNamespace, &str)>> {
        if self.direct.is_empty() {
            return None;
        }
        let norm = normalize(pattern);
        self.direct
            .get(norm.trim())
            .map(|target| target.as_ref().map(|(ns, name)| (*ns, name.as_str())))
            .or_else(|| {
                if !ip {
                    return None;
                }
                self.inferred_ip
                    .get(norm.trim())
                    .map(|name| Some((TagNamespace::Ip, name.as_str())))
            })
    }

    pub(crate) fn resolve_tag<'a>(
        &'a self,
        namespace: TagNamespace,
        name: &'a str,
    ) -> Option<(TagNamespace, &'a str)> {
        self.lookup(name, namespace == TagNamespace::Ip)
            .unwrap_or_else(|| {
                naming::canonical_tag(namespace, name).and_then(|canonical| {
                    if canonical == name {
                        return None;
                    }
                    self.lookup(canonical, namespace == TagNamespace::Ip)
                        .unwrap_or(Some((namespace, canonical)))
                })
            })
    }

    pub(crate) fn is_target(&self, namespace: TagNamespace, name: &str) -> bool {
        self.direct
            .values()
            .flatten()
            .any(|(ns, target)| *ns == namespace && target == name)
    }
}
