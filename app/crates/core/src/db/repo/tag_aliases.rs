//! 用户别名及其重建修订号。

use super::{jobs, normalize, tags::TagNamespace};
use crate::error::DbError;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use std::collections::HashMap;

/// 用户保存的别名。没有目标表示忽略整个字段。
#[derive(Debug, PartialEq, Eq)]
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
pub(crate) struct Aliases(HashMap<String, Option<(TagNamespace, String)>>);

impl Aliases {
    pub(crate) fn load(conn: &Connection) -> Result<Self, DbError> {
        let mut stmt =
            conn.prepare_cached("SELECT pattern_norm,namespace,name FROM tag_aliases")?;
        let rows = stmt.query_map([], |row| {
            let namespace: Option<TagNamespace> = row.get(1)?;
            Ok((
                row.get(0)?,
                namespace
                    .map(|ns| Ok::<_, rusqlite::Error>((ns, row.get(2)?)))
                    .transpose()?,
            ))
        })?;
        Ok(Self(rows.collect::<rusqlite::Result<_>>()?))
    }

    pub(crate) fn get(&self, pattern: &str) -> Option<Option<(TagNamespace, &str)>> {
        if self.0.is_empty() {
            return None;
        }
        self.0
            .get(normalize(pattern).trim())
            .map(|target| target.as_ref().map(|(ns, name)| (*ns, name.as_str())))
    }

    pub(crate) fn is_target(&self, namespace: TagNamespace, name: &str) -> bool {
        self.0
            .values()
            .flatten()
            .any(|(ns, target)| *ns == namespace && target == name)
    }
}
