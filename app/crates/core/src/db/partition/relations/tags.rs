//! 作品关系、广告签名、智能合集和个人对照都是标签的持有方。
//! 无持有方的自建标签留在原库。新库不继承原库的整库对照或忽略规则。
use super::*;
use crate::db::repo::{self, tags::TagNamespace};
use crate::local_metadata::mapping;

const BAD_RENAME: DbError = DbError::Conflict("统一改名记录引用的标签无效，请先核对原库");

fn personal(db: &Connection) -> Result<Ids, DbError> {
    let mut ids = Ids::new();
    let mut renamed = db.prepare(
        "SELECT substr(s.key,15),s.value,t.id FROM settings s LEFT JOIN tags t
         ON t.id=CAST(s.value AS INTEGER) WHERE s.key GLOB 'local.renamed.*'",
    )?;
    let mut rows = renamed.query([])?;
    while let Some(row) = rows.next()? {
        let _: (TagNamespace, String) =
            serde_json::from_str(&row.get::<_, String>(0)?).map_err(|_| BAD_RENAME)?;
        let id: i64 = row.get::<_, Option<i64>>(2)?.ok_or(BAD_RENAME)?;
        if row.get::<_, String>(1)? != id.to_string() {
            return Err(BAD_RENAME);
        }
        ids.insert(id);
    }
    // 目标名可以在尚未建标签时提前设置，存在同名目标时才保留其 ID。
    let mut lookup = db.prepare("SELECT id FROM tags WHERE namespace=? AND name_norm=?")?;
    let mut keep = |ns: TagNamespace, name: &str| -> Result<(), DbError> {
        let norm = repo::normalize(name);
        if let Some(row) = lookup.query((ns, norm.trim()))?.next()? {
            ids.insert(row.get(0)?);
        }
        Ok(())
    };
    for alias in repo::tag_aliases::list(db)? {
        if let Some((ns, name)) = alias.target {
            keep(ns, &name)?;
        }
    }
    for rule in mapping::load(db, None)?.into_values() {
        if let (Some(ns), Some(name)) = (rule.namespace, rule.name) {
            keep(ns, &name)?;
        }
    }
    // 即使唯一持有该标签的作品迁出，原库的常用、提示决定与屏蔽仍属原库。
    let mut stmt = db.prepare(
        "SELECT tag_id FROM reading_targets WHERE favorite OR silenced OR next_prompt<>0
      UNION SELECT tag_id FROM reading_blocks WHERE tag_id IS NOT NULL",
    )?;
    for id in stmt.query_map([], |r| r.get::<_, i64>(0))? {
        ids.insert(id?);
    }
    Ok(ids)
}

pub(super) fn preview(
    db: &Connection,
    split: &Split,
    out: &mut PreviewData,
) -> Result<(), DbError> {
    let count: u64 = db.query_row("SELECT count(*) FROM tag_aliases", [], |r| r.get(0))?;
    impact(
        out,
        Some(Side::Retained),
        "个人别名和忽略规则只留原库",
        count,
    );
    impact(
        out,
        Some(Side::Retained),
        "个人对照、统一改名及阅读偏好引用的标签只在原库保留其规则",
        personal(db)?.len() as u64,
    );
    for (label, sql) in [
        (
            "阅读常用与提示偏好仅保留在原库",
            "SELECT count(*) FROM reading_targets WHERE favorite OR silenced OR next_prompt<>0",
        ),
        (
            "阅读屏蔽仅保留在原库",
            "SELECT count(*) FROM reading_blocks",
        ),
        (
            "阅读自动授权仅保留在原库",
            "SELECT count(*) FROM reading_policy WHERE authorized<>'[]'",
        ),
    ] {
        impact(
            out,
            Some(Side::Retained),
            label,
            db.query_row(sql, [], |r| r.get(0))?,
        );
    }
    let choices = db.query_row(
        "SELECT count(*) FROM reading_choices WHERE active=1 AND work_id IN (SELECT value FROM json_each(?1))",
        [json(split.works(Side::Moved))?], |r|r.get(0))?;
    impact(
        out,
        Some(Side::Moved),
        "迁出作品的主动选择不转入新库学习",
        choices,
    );
    let shared = json(&split.shared_works)?;
    for side in SIDES {
        let rules = db.query_row(
            "SELECT count(*) FROM folder_rules WHERE root_id IN (SELECT value FROM json_each(?))",
            [json(split.roots(side))?],
            |r| r.get(0),
        )?;
        impact(out, Some(side), "随根保留的文件夹规则", rules);
        let ids = json(split.works(side))?;
        for (label, table, key, condition) in [
            ("随单侧作品保留的评分", "works", "id", "rating IS NOT NULL"),
            ("随单侧作品保留的笔记", "works", "id", "notes IS NOT NULL"),
            ("随单侧作品保留的标签关联", "work_tags", "work_id", "1"),
            ("随单侧作品保留的否决", "tag_vetoes", "work_id", "1"),
            (
                "随单侧作品保留的原词否决",
                "reading_denials",
                "work_id",
                "1",
            ),
        ] {
            let count = db.query_row(
                &format!(
                    "SELECT count(*) FROM {table} WHERE {condition}
                    AND {key} IN (SELECT value FROM json_each(?1))
                    AND {key} NOT IN (SELECT value FROM json_each(?2))"
                ),
                (&ids, &shared),
                |r| r.get(0),
            )?;
            impact(out, Some(side), label, count);
        }
    }
    Ok(())
}

pub(super) fn select(
    db: &Connection,
    split: &Split,
    side: Side,
    excluded: &Ids,
    catalog: &collections::Catalog,
    selected: &[collections::Saved],
) -> Result<Ids, DbError> {
    let (mut used, mut keep) = catalog.tag_ids(selected);
    let mut stmt = db.prepare(
        "SELECT work_id,tag_id FROM work_tags UNION ALL SELECT work_id,tag_id FROM tag_vetoes
         UNION ALL SELECT work_id,tag_id FROM reading_denials WHERE tag_id IS NOT NULL",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let work = row.get(0)?;
        let tag = row.get(1)?;
        used.insert(tag);
        if split.works(side).contains(&work) && !excluded.contains(&work) {
            keep.insert(tag);
        }
    }
    let mut stmt =
        db.prepare("SELECT id,group_tag_id FROM ad_signatures WHERE group_tag_id IS NOT NULL")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let tag = row.get(1)?;
        used.insert(tag);
        if split.signatures(side).contains(&row.get(0)?) {
            keep.insert(tag);
        }
    }
    if side == Side::Retained {
        keep.extend(catalog.all_tags.difference(&used));
        keep.extend(personal(db)?);
    }
    if !keep.is_subset(&catalog.all_tags) {
        return Err(INVALID);
    }
    Ok(keep)
}
