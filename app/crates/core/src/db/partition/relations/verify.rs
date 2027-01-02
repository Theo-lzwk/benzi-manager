//! 大表按主键流式对照完整字段，避免将笔记和整库关系加载入内存。
use super::super::audit::digest;
use super::*;
use rusqlite::Params;

const DIFFERENT: DbError =
    DbError::Conflict("拆分后的作品、标签、系列、合集或忽略记录与确认内容不符");

fn unchanged(
    src: &Connection,
    db: &Connection,
    table: &str,
    order: &str,
    filter: &str,
    args: impl Params,
) -> Result<(), DbError> {
    let expected = digest(
        src,
        &format!("SELECT * FROM {table} WHERE {filter} ORDER BY {order}"),
        args,
    )?;
    if expected != digest(db, &format!("SELECT * FROM {table} ORDER BY {order}"), [])? {
        return Err(DIFFERENT);
    }
    Ok(())
}

pub(super) fn check(
    src: &Connection,
    db: &Connection,
    split: &Split,
    side: Side,
    plan: &Plan,
) -> Result<(), DbError> {
    let works = json(split.works(side))?;
    let fields = &plan.fields;
    let expected = digest(
        src,
        "SELECT id,
            CASE WHEN id NOT IN (SELECT value FROM json_each(?2)) THEN rating END,
            CASE WHEN id NOT IN (SELECT value FROM json_each(?2)) THEN rating_source END,
            CASE WHEN id NOT IN (SELECT value FROM json_each(?3)) THEN notes END,
            CASE WHEN id NOT IN (SELECT value FROM json_each(?3)) THEN notes_updated_at END,
            CASE WHEN id NOT IN (SELECT value FROM json_each(?4)) THEN acquired_at END
         FROM works WHERE id IN (SELECT value FROM json_each(?1)) ORDER BY id",
        (
            &works,
            json(&fields.rating)?,
            json(&fields.notes)?,
            json(&fields.acquired)?,
        ),
    )?;
    if expected != digest(db,
        "SELECT id,rating,rating_source,notes,notes_updated_at,acquired_at FROM works ORDER BY id", [])? {
        return Err(DIFFERENT);
    }
    for table in ["work_tags", "tag_vetoes"] {
        unchanged(src, db, table, "work_id,tag_id",
            "work_id IN (SELECT value FROM json_each(?1)) AND work_id NOT IN (SELECT value FROM json_each(?2))",
            (&works, json(&fields.tags)?))?;
    }
    unchanged(
        src,
        db,
        "tags",
        "id",
        "id IN (SELECT value FROM json_each(?))",
        [json(&plan.tags)?],
    )?;
    unchanged(src, db, "tag_aliases", "id", "?1", [side == Side::Retained])?;
    unchanged(
        src,
        db,
        "folder_rules",
        "id",
        "root_id IN (SELECT value FROM json_each(?))",
        [json(split.roots(side))?],
    )?;
    let series = json(&plan.series.keys().copied().collect())?;
    unchanged(src, db, "work_series", "work_id,series_id",
        "work_id IN (SELECT value FROM json_each(?1)) AND series_id IN (SELECT value FROM json_each(?2))",
        (&works, &series))?;
    let columns = "id,name,name_norm,source,created_at,search_key";
    let expected = digest(
        src,
        &format!(
            "SELECT {columns} FROM series WHERE id IN (SELECT value FROM json_each(?)) ORDER BY id"
        ),
        [&series],
    )?;
    let covers = db
        .prepare("SELECT id,cover_edition_id FROM series")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    if expected != digest(db, &format!("SELECT {columns} FROM series ORDER BY id"), [])?
        || covers != plan.series
        || collections::Saved::list(db)? != plan.collections
        || duplicates::actual(db)? != plan.ignores
    {
        return Err(DIFFERENT);
    }
    // 再走真实解码入口，防止本侧的已删标签被当成可用成员。
    crate::db::repo::collections::list(db)?;
    Ok(())
}
