//! 保留库内整数 ID。先从完整关系求每一侧的投影，再在暂存事务里裁剪。
//! 外键关闭时也显式处理关联，最终从只读源逐行复算，不用总数代替内容对账。
use super::{Choice, Choices, Conflict, Impact, PreviewData, Side, Split};
use crate::error::DbError;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

mod collections;
mod duplicates;
mod tags;
mod verify;

type Ids = BTreeSet<i64>;
const SIDES: [Side; 2] = [Side::Retained, Side::Moved];
const ALL: [Choice; 3] = [Choice::Retained, Choice::Moved, Choice::Both];
const INCOMPATIBLE: DbError = DbError::Conflict("拆分选择不完整，或项目与所引用的对象不在同一库");
const INVALID: DbError = DbError::Conflict("拆分发现无效的作品或版本引用，请先核对原库");

fn json(ids: &Ids) -> Result<String, DbError> {
    serde_json::to_string(ids).map_err(|_| INVALID)
}

fn impact(out: &mut PreviewData, side: Option<Side>, label: &str, count: u64) {
    if count != 0 {
        out.impacts.push(Impact {
            label: label.into(),
            side,
            count,
        });
    }
}

fn decision(choices: &Choices, key: &str, allowed: &[Choice]) -> Result<Choice, DbError> {
    choices
        .get(key)
        .copied()
        .filter(|c| allowed.contains(c))
        .ok_or(INCOMPATIBLE)
}

fn one_side(retained: bool, moved: bool) -> Result<Side, DbError> {
    match (retained, moved) {
        (true, false) => Ok(Side::Retained),
        (false, true) => Ok(Side::Moved),
        _ => Err(INVALID),
    }
}

fn single(side: Side) -> Choice {
    match side {
        Side::Retained => Choice::Retained,
        Side::Moved => Choice::Moved,
    }
}

enum Route {
    Fixed(Choice),
    Ask(Conflict),
}

impl Route {
    fn includes(&self, side: Side, choices: &Choices) -> Result<bool, DbError> {
        Ok(match self {
            Self::Fixed(c) => *c,
            Self::Ask(c) => decision(choices, &c.key, &c.allowed)?,
        }
        .includes(side))
    }

    fn preview(self, out: &mut PreviewData) {
        if let Self::Ask(c) = self {
            out.conflicts.push(c);
        }
    }
}

/// 评分与来源、笔记与修改时间分别成组。标签、否决和建议共用决定，
/// 以免把同一作品的人工保护与采纳结果拆散。建议实际分流由 history 执行。
pub(super) fn preview(
    src: &Connection,
    split: &Split,
    out: &mut PreviewData,
) -> Result<(), DbError> {
    let mut stmt = src.prepare(
        "SELECT id, rating IS NOT NULL OR rating_source IS NOT NULL,
         notes IS NOT NULL OR notes_updated_at IS NOT NULL, acquired_at IS NOT NULL,
         (SELECT count(*) FROM work_tags WHERE work_id=w.id),
         (SELECT count(*) FROM tag_vetoes WHERE work_id=w.id) +
         (SELECT count(*) FROM reading_denials WHERE work_id=w.id),
         (SELECT count(*) FROM tag_suggestions WHERE work_id=w.id AND state='pending'),
         (SELECT count(*) FROM tag_suggestions WHERE work_id=w.id AND state='rejected')
         FROM works w WHERE id IN (SELECT value FROM json_each(?)) ORDER BY id",
    )?;
    let mut rows = stmt.query([json(&split.shared_works)?])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let (links, vetoes, pending, rejected): (u64, u64, u64, u64) =
            (r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?);
        let tags = format!("已关联标签 {links} 项、否决 {vetoes} 项、待选 {pending} 项、已拒绝 {rejected} 项一并保留在所选侧");
        for (field, label, count) in [
            ("rating", "评分与评分来源", r.get(1)?),
            ("notes", "笔记与修改时间", r.get(2)?),
            ("acquired", "入库时间", r.get(3)?),
            ("tags", tags.as_str(), links + vetoes + pending + rejected),
        ] {
            if count > 0 {
                out.conflicts.push(Conflict {
                    key: format!("work:{id}:{field}"),
                    label: format!("共享作品 #{id} 的{label}"),
                    count,
                    allowed: ALL.to_vec(),
                });
            }
        }
    }
    tags::preview(src, split, out)?;
    collections::Catalog::read(src, split)?.preview(out);
    duplicates::preview(src, split, out)
}

// 仅列出需要清除的共享字段，单侧作品不复制手工数据到另一边。
#[derive(Default)]
struct Fields {
    rating: Ids,
    notes: Ids,
    acquired: Ids,
    tags: Ids,
}

impl Fields {
    fn read(
        src: &Connection,
        split: &Split,
        side: Side,
        choices: &Choices,
    ) -> Result<Self, DbError> {
        let mut fields = Self::default();
        let mut stmt = src.prepare(
            "SELECT id,rating IS NOT NULL OR rating_source IS NOT NULL,
             notes IS NOT NULL OR notes_updated_at IS NOT NULL,acquired_at IS NOT NULL,
             EXISTS(SELECT 1 FROM work_tags WHERE work_id=w.id)
             OR EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=w.id)
             OR EXISTS(SELECT 1 FROM reading_denials WHERE work_id=w.id)
             FROM works w WHERE id IN (SELECT value FROM json_each(?))",
        )?;
        let mut rows = stmt.query([json(&split.shared_works)?])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            for (col, field, remove) in [
                (1, "rating", &mut fields.rating),
                (2, "notes", &mut fields.notes),
                (3, "acquired", &mut fields.acquired),
                (4, "tags", &mut fields.tags),
            ] {
                if r.get::<_, bool>(col)?
                    && !decision(choices, &format!("work:{id}:{field}"), &ALL)?.includes(side)
                {
                    remove.insert(id);
                }
            }
        }
        Ok(fields)
    }

    fn apply(&self, db: &Connection) -> Result<(), DbError> {
        for (assign, ids) in [
            ("rating=NULL,rating_source=NULL", &self.rating),
            ("notes=NULL,notes_updated_at=NULL", &self.notes),
            ("acquired_at=NULL", &self.acquired),
        ] {
            if !ids.is_empty() {
                db.execute(
                    &format!(
                        "UPDATE works SET {assign} WHERE id IN (SELECT value FROM json_each(?))"
                    ),
                    [json(ids)?],
                )?;
            }
        }
        Ok(())
    }
}

struct Plan {
    fields: Fields,
    series: BTreeMap<i64, Option<i64>>,
    collections: Vec<collections::Saved>,
    tags: Ids,
    ignores: duplicates::Groups,
}

impl Plan {
    fn read(
        src: &Connection,
        split: &Split,
        side: Side,
        choices: &Choices,
    ) -> Result<Self, DbError> {
        let fields = Fields::read(src, split, side, choices)?;
        let catalog = collections::Catalog::read(src, split)?;
        let (series, collections) = catalog.select(side, choices)?;
        let tags = tags::select(src, split, side, &fields.tags, &catalog, &collections)?;
        let ignores = duplicates::select(src, split, side, choices)?;
        Ok(Self {
            fields,
            series,
            collections,
            tags,
            ignores,
        })
    }
}

/// 另存整库前核对历史忽略组，说明已失效但原样保留的历史范围。
pub(super) fn copy_impacts(src: &Connection) -> Result<Vec<Impact>, DbError> {
    duplicates::copy_impacts(src)
}

/// 决定可能逐条合法但彼此冲突，在暂存前检查引用目标和两侧组合键。
pub(super) fn check(src: &Connection, split: &Split, choices: &Choices) -> Result<(), DbError> {
    let catalog = collections::Catalog::read(src, split)?;
    for side in SIDES {
        catalog.select(side, choices)?;
        duplicates::select(src, split, side, choices)?;
    }
    Ok(())
}

/// 在 history 处理旧变更和保护之后、主组清理作品和签名之前执行。
pub(super) fn apply(
    db: &Connection,
    split: &Split,
    side: Side,
    choices: &Choices,
) -> Result<(), DbError> {
    let plan = Plan::read(db, split, side, choices)?;
    plan.fields.apply(db)?;
    let works = json(split.works(side))?;
    let excluded = json(&plan.fields.tags)?;
    for table in [
        "reading_keys",
        "reading_choices",
        "reading_denials",
        "work_tags",
        "tag_vetoes",
    ] {
        db.execute(
            &format!(
                "DELETE FROM {table} WHERE work_id NOT IN (SELECT value FROM json_each(?1))
                      OR work_id IN (SELECT value FROM json_each(?2))"
            ),
            (&works, &excluded),
        )?;
    }
    let series = json(&plan.series.keys().copied().collect())?;
    db.execute(
        "DELETE FROM work_series WHERE work_id NOT IN (SELECT value FROM json_each(?1))
         OR series_id NOT IN (SELECT value FROM json_each(?2))",
        (&works, &series),
    )?;
    db.execute(
        "DELETE FROM series WHERE id NOT IN (SELECT value FROM json_each(?))",
        [&series],
    )?;
    db.execute(
        "UPDATE series SET cover_edition_id=NULL WHERE cover_edition_id IS NOT NULL
         AND cover_edition_id NOT IN (SELECT value FROM json_each(?))",
        [json(split.editions(side))?],
    )?;
    db.execute(
        "DELETE FROM folder_rules WHERE root_id NOT IN (SELECT value FROM json_each(?))",
        [json(split.roots(side))?],
    )?;
    if side == Side::Moved {
        db.execute("DELETE FROM tag_aliases", [])?;
    }
    // 避免 smart_collections_tag_deleted 触发器把对侧同号新标签的删除
    // 写进本侧旧快照。只恢复选定的原始查询，绝不重新插入已删的预设。
    db.execute("DELETE FROM smart_collections", [])?;
    db.execute(
        "DELETE FROM tags WHERE id NOT IN (SELECT value FROM json_each(?))",
        [json(&plan.tags)?],
    )?;
    super::reading::apply(db, side)?;
    collections::write(db, &plan.collections)?;
    duplicates::write(db, &plan.ignores)
}

/// 对照只读原库，逐项核验裁剪结果与隐含引用。
pub(super) fn verify(
    src: &Connection,
    db: &Connection,
    split: &Split,
    side: Side,
    choices: &Choices,
) -> Result<(), DbError> {
    let expected = Plan::read(src, split, side, choices)?;
    super::reading::verify(
        src,
        db,
        side,
        Some((
            json(split.works(side))?,
            json(&expected.fields.tags)?,
            json(&expected.tags)?,
        )),
    )?;
    verify::check(src, db, split, side, &expected)
}
