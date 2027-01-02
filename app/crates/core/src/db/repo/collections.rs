//! 智能合集按零基位置排序。查询沿用 IPC 字段名，版本和标签快照只保存在库内。
use super::{tags, TagId};
use crate::error::DbError;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

pub struct Collection {
    pub id: i64,
    pub name: String,
    pub query: Value,
    pub tags: Vec<tags::Tag>,
    pub missing_tags: Vec<String>,
    pub series_name: Option<String>,
}

const INVALID: DbError = DbError::InvalidArgument("合集查询无效");
const TAG_FIELDS: [&str; 2] = ["includeTags", "excludeTags"];

fn validate_ratings(query: &Value) -> Result<(), DbError> {
    let bound = |key: &str| match &query[key] {
        Value::Null => Ok(None),
        value => value
            .as_i64()
            .filter(|n| (1..=10).contains(n))
            .map(Some)
            .ok_or(INVALID),
    };
    let min = bound("ratingMin")?;
    let max = bound("ratingMax")?;
    if min.zip(max).is_some_and(|(low, high)| low > high)
        || (query["unrated"] == true && (min.is_some() || max.is_some()))
    {
        return Err(INVALID);
    }
    Ok(())
}

fn encode(conn: &Connection, mut query: Value) -> Result<String, DbError> {
    validate_ratings(&query)?;
    let fields = query.as_object_mut().ok_or(INVALID)?;
    fields.remove("randomSeed");
    fields.insert("version".into(), json!(2));
    let mut names = json!({});
    for key in TAG_FIELDS {
        for value in fields.get(key).and_then(Value::as_array).ok_or(INVALID)? {
            let id = value.as_i64().ok_or(INVALID)?;
            names[id.to_string()] = Value::String(tags::get(conn, TagId(id))?.name);
        }
    }
    fields.insert("tagNames".into(), names);
    Ok(query.to_string())
}

fn decode(conn: &Connection, id: i64, name: String, raw: String) -> Result<Collection, DbError> {
    let mut query: Value = serde_json::from_str(&raw).map_err(|_| INVALID)?;
    validate_ratings(&query)?;
    let fields = query.as_object_mut().ok_or(INVALID)?;
    if fields.remove("version") != Some(json!(2)) {
        return Err(INVALID);
    }
    let deleted = fields.remove("deletedTags").unwrap_or_default();
    let names = fields.remove("tagNames").unwrap_or_default();
    let defaults = json!({"expandAliases":true,"text":null,"rootId":null,"includeTags":[],"excludeTags":[],
        "ratingMin":null,"ratingMax":null,"unrated":false,"formats":[],"seriesId":null,
        "status":"all","sort":"added","descending":true});
    for (key, value) in defaults.as_object().ok_or(INVALID)? {
        fields.entry(key).or_insert_with(|| value.clone());
    }
    fields.insert("randomSeed".into(), Value::Null);
    let mut tags = Vec::new();
    let mut missing_tags = Vec::new();
    for key in TAG_FIELDS {
        let ids = fields
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .ok_or(INVALID)?;
        let mut valid = Vec::new();
        for value in ids.drain(..) {
            let tag = value.as_i64().ok_or(INVALID)?;
            let current = if deleted[tag.to_string()] == 1 {
                Err(DbError::NotFound)
            } else {
                tags::get(conn, TagId(tag))
            };
            match current {
                Ok(row) => {
                    tags.push(row);
                    valid.push(value);
                }
                Err(DbError::NotFound) => missing_tags.push(
                    names[tag.to_string()]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| tag.to_string()),
                ),
                Err(e) => return Err(e),
            }
        }
        *ids = valid;
    }
    let series_name = conn
        .query_row(
            "SELECT name FROM series WHERE id=?",
            [query["seriesId"].as_i64()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Collection {
        id,
        name,
        query,
        tags,
        missing_tags,
        series_name,
    })
}

/// 读取合集并过滤失效标签，保留原始快照供提示使用。
pub fn list(conn: &Connection) -> Result<Vec<Collection>, DbError> {
    let mut stmt =
        conn.prepare("SELECT id,name,query FROM smart_collections ORDER BY position,id")?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        result.push(decode(conn, row.get(0)?, row.get(1)?, row.get(2)?)?);
    }
    Ok(result)
}

fn check_name<'a>(
    tx: &Transaction<'_>,
    id: Option<i64>,
    name: &'a str,
) -> Result<&'a str, DbError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(DbError::InvalidArgument("合集名称不能为空"));
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM smart_collections WHERE name=? AND id IS NOT ?)",
        params![name, id],
        |r| r.get(0),
    )? {
        return Err(DbError::Conflict("合集名称已存在"));
    }
    Ok(name)
}

/// 将新合集追加至末尾。
pub fn create(tx: &Transaction<'_>, name: &str, query: Value, now: i64) -> Result<i64, DbError> {
    let name = check_name(tx, None, name)?;
    tx.execute(
        "INSERT INTO smart_collections(name,query,position,created_at,updated_at)
        SELECT ?1,?2,count(*),?3,?3 FROM smart_collections",
        params![name, encode(tx, query)?, now],
    )?;
    Ok(tx.last_insert_rowid())
}

/// 独立更新名称或查询，改名时不重建快照。
pub fn update(
    tx: &Transaction<'_>,
    id: i64,
    name: Option<&str>,
    query: Option<Value>,
    now: i64,
) -> Result<(), DbError> {
    let name = name.map(|n| check_name(tx, Some(id), n)).transpose()?;
    let query = query.map(|q| encode(tx, q)).transpose()?;
    let changed = tx.execute(
        "UPDATE smart_collections SET name=coalesce(?,name), query=coalesce(?,query),
         updated_at=? WHERE id=?",
        params![name, query, now, id],
    )?;
    if changed == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

fn position(tx: &Transaction<'_>, id: i64) -> Result<i64, DbError> {
    tx.query_row(
        "SELECT position FROM smart_collections WHERE id=?",
        [id],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

/// 删除合集并收拢后续位置。
pub fn delete(tx: &Transaction<'_>, id: i64) -> Result<(), DbError> {
    let old = position(tx, id)?;
    tx.execute("DELETE FROM smart_collections WHERE id=?", [id])?;
    tx.execute(
        "UPDATE smart_collections SET position=position-1 WHERE position>?",
        [old],
    )?;
    Ok(())
}

/// 移动到指定位置，区间内其余合集保持相对顺序。
pub fn move_to(tx: &Transaction<'_>, id: i64, target: u32, now: i64) -> Result<(), DbError> {
    let old = position(tx, id)?;
    let target = i64::from(target);
    if target
        >= tx.query_row("SELECT count(*) FROM smart_collections", [], |r| {
            r.get::<_, i64>(0)
        })?
    {
        return Err(DbError::InvalidArgument("合集位置越界"));
    }
    tx.execute(
        "UPDATE smart_collections SET position=CASE WHEN id=?1 THEN ?2 ELSE position+?3 END,
         updated_at=?4 WHERE position BETWEEN ?5 AND ?6",
        params![
            id,
            target,
            (old - target).signum(),
            now,
            old.min(target),
            old.max(target)
        ],
    )?;
    Ok(())
}

// 删除标签的判断不能走 decode，它会滤掉已删除、已失效的编号。
// 同时核对原始快照的键；即使没有生效的筛选，tagNames 也会触发合集 UPDATE。
pub(super) fn require_unused_tag(conn: &Connection, tag: TagId) -> Result<(), DbError> {
    if !tag_references(conn, tag)?.is_empty() {
        return Err(DbError::Conflict("智能合集的筛选或历史快照仍引用这个标签"));
    }
    Ok(())
}

pub(super) fn tag_references(conn: &Connection, tag: TagId) -> Result<Vec<String>, DbError> {
    use std::collections::BTreeSet;
    const UNKNOWN: DbError = DbError::Conflict("无法核实智能合集的筛选或标签快照，请先检查合集");
    let mut names = Vec::new();
    let mut stmt =
        conn.prepare_cached("SELECT query,name FROM smart_collections ORDER BY position,id")?;
    let mut rows = stmt.query([])?;
    'collections: while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        let query: Value = serde_json::from_str(&raw).map_err(|_| UNKNOWN)?;
        let fields = query.as_object().ok_or(UNKNOWN)?;
        if conn
            .prepare_cached("SELECT 1 FROM json_tree(?) GROUP BY parent,key HAVING count(*)>1")?
            .exists([&raw])?
            || query["version"] != 2
            || !fields.iter().all(|(key, val)| match key.as_str() {
                "version" | "ratingMin" | "ratingMax" | "includeTags" | "excludeTags"
                | "tagNames" | "deletedTags" => true,
                "rootId" | "seriesId" => val.is_null() || val.is_i64(),
                "text" => val.is_null() || val.is_string(),
                "unrated" | "expandAliases" | "descending" => val.is_boolean(),
                "randomSeed" => val.is_null() || val.is_u64(),
                "status" => matches!(val.as_str(), Some("all" | "ok" | "missing")),
                "sort" => matches!(
                    val.as_str(),
                    Some("added" | "title" | "rating" | "last_read" | "page_count" | "random")
                ),
                "formats" => val.as_array().is_some_and(|items| {
                    items
                        .iter()
                        .all(|item| matches!(item.as_str(), Some("folder" | "zip" | "cbz")))
                }),
                _ => false,
            })
        {
            return Err(UNKNOWN);
        }
        validate_ratings(&query).map_err(|_| UNKNOWN)?;
        let mut refs = BTreeSet::new();
        for key in TAG_FIELDS {
            if let Some(ids) = fields.get(key) {
                for value in ids.as_array().ok_or(UNKNOWN)? {
                    let id = value.as_i64().filter(|n| *n > 0).ok_or(UNKNOWN)?;
                    if id == tag.0 {
                        names.push(row.get(1)?);
                        continue 'collections;
                    }
                    refs.insert(id);
                }
            }
        }
        for key in ["tagNames", "deletedTags"] {
            if let Some(snapshot) = fields.get(key) {
                for (label, value) in snapshot.as_object().ok_or(UNKNOWN)? {
                    let id = label.parse::<i64>().map_err(|_| UNKNOWN)?;
                    if id == tag.0 {
                        names.push(row.get(1)?);
                        continue 'collections;
                    }
                    if id.to_string() != *label
                        || !refs.contains(&id)
                        || (key == "tagNames" && !value.is_string())
                        || (key == "deletedTags" && value != 1)
                    {
                        return Err(UNKNOWN);
                    }
                }
            }
        }
        for id in refs {
            let key = id.to_string();
            if !query["tagNames"][&key].is_string()
                || (query["deletedTags"][&key] != 1
                    && !conn
                        .prepare_cached("SELECT 1 FROM tags WHERE id=?")?
                        .exists([id])?)
            {
                return Err(UNKNOWN);
            }
        }
    }
    Ok(names)
}
