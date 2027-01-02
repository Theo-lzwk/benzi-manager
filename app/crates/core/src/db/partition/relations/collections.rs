//! 系列按作品分配，指定封面按版本分配。合集不通过“删除无效筛选”来适配新库。
use super::*;
use crate::db::repo;
use rusqlite::params;
use serde_json::{json, Value};

const BAD_QUERY: DbError = DbError::Conflict("智能合集的筛选或标签快照无效，请先核对原库");
const BAD_COVER: DbError = DbError::Conflict("系列指定的封面不是有效的成员版本，请先重新选择封面");
const BAD_ROOT: DbError =
    DbError::Conflict("智能合集限定的根目录已失效，请先在原库重新选择或移除该筛选");
const BAD_SERIES: DbError =
    DbError::Conflict("智能合集引用的系列已失效，请先在原库重新选择或移除该筛选");
const BAD_PAIR: DbError =
    DbError::Conflict("智能合集与所引用的系列必须保留在同一侧，请核对根筛选和系列归属");

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Saved {
    pub id: i64,
    name: String,
    query: String,
    position: i64,
    created: i64,
    updated: i64,
}

impl Saved {
    pub(super) fn list(db: &Connection) -> Result<Vec<Self>, DbError> {
        let mut stmt = db.prepare(
            "SELECT id,name,query,position,created_at,updated_at FROM smart_collections ORDER BY position,id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Self {
                id: r.get(0)?,
                name: r.get(1)?,
                query: r.get(2)?,
                position: r.get(3)?,
                created: r.get(4)?,
                updated: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // 20 的预设经 21 迁移后可能保留旧边界。新建或编辑的同名合集
    // 经 collections::encode 写入完整查询，不能仅凭名字当成系统预设。
    fn preset(&self, query: &Value) -> bool {
        let (lo, hi) = match self.name.as_str() {
            "3星喜欢" => (6, 7),
            "4星喜欢" => (8, 9),
            "5星喜欢" => (10, 10),
            _ => return false,
        };
        [hi, (hi + 1).min(10)]
            .into_iter()
            .any(|max| query == &json!({"version":2, "ratingMin":lo, "ratingMax":max}))
    }
}

pub(super) fn write(db: &Connection, selected: &[Saved]) -> Result<(), DbError> {
    let mut insert = db.prepare("INSERT INTO smart_collections(id,name,query,position,created_at,updated_at) VALUES(?,?,?,?,?,?)")?;
    for row in selected {
        insert.execute(params![
            row.id,
            row.name,
            row.query,
            row.position,
            row.created,
            row.updated
        ])?;
    }
    Ok(())
}

struct Series {
    route: Route,
    cover: Option<(Side, i64)>,
}

fn read_series(db: &Connection, split: &Split) -> Result<BTreeMap<i64, Series>, DbError> {
    let mut series = BTreeMap::new();
    let mut stmt = db.prepare(
        "SELECT s.id,s.cover_edition_id,
         EXISTS(SELECT 1 FROM editions e JOIN work_series ws ON ws.work_id=e.work_id
                 WHERE e.id=s.cover_edition_id AND e.status='ok' AND ws.series_id=s.id),
         ws.work_id FROM series s LEFT JOIN work_series ws ON ws.series_id=s.id
         ORDER BY s.id,ws.work_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut counts = BTreeMap::<i64, [u64; 3]>::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let cover = match row.get::<_, Option<i64>>(1)? {
            None => None,
            Some(edition) if row.get(2)? => Some((
                one_side(
                    split.editions(Side::Retained).contains(&edition),
                    split.editions(Side::Moved).contains(&edition),
                )?,
                edition,
            )),
            _ => return Err(BAD_COVER),
        };
        series.entry(id).or_insert(Series {
            route: Route::Fixed(Choice::Retained),
            cover,
        });
        let count = counts.entry(id).or_default();
        if let Some(work) = row.get::<_, Option<i64>>(3)? {
            let left = split.works(Side::Retained).contains(&work);
            let right = split.works(Side::Moved).contains(&work);
            if !(left || right) {
                return Err(INVALID);
            }
            count[0] += u64::from(left);
            count[1] += u64::from(right);
            count[2] += 1;
        }
    }
    for (id, [left, right, total]) in counts {
        let item = series.get_mut(&id).ok_or(INVALID)?;
        item.route = match (left, right) {
            // 没有成员的手工系列仍是原库的数据。
            (_, 0) => Route::Fixed(Choice::Retained),
            (0, _) => Route::Fixed(Choice::Moved),
            _ => {
                let cover = match item.cover {
                    Some((Side::Retained, _)) => "，指定封面在原库，新库改用自动封面",
                    Some((Side::Moved, _)) => "，指定封面在新库，原库改用自动封面",
                    None => "",
                };
                Route::Ask(Conflict {
                    key: format!("series:{id}"),
                    label: format!("系列 #{id} 原库可保留 {left} 部，新库可保留 {right} 部。未选侧移除系列归属{cover}"),
                    count: total,
                    allowed: ALL.to_vec(),
                })
            }
        };
    }
    Ok(series)
}

struct Collection {
    row: Saved,
    route: Route,
    series: Option<i64>,
    tags: Ids,
    missing: usize,
}

fn reference(query: &Value, key: &str) -> Result<Option<i64>, DbError> {
    if query[key].is_null() {
        Ok(None)
    } else {
        query[key].as_i64().map(Some).ok_or(BAD_QUERY)
    }
}

// json_set 使用 SQLite 路径，serde_json 解析重复键的结果可能不同。
// 明确拒绝歧义，不以其中一个解析器的结果覆盖另一个。
fn read_query(db: &Connection, raw: &str) -> Result<Value, DbError> {
    let value: Value = serde_json::from_str(raw).map_err(|_| BAD_QUERY)?;
    let object = value.as_object().ok_or(BAD_QUERY)?;
    if db
        .prepare_cached("SELECT 1 FROM json_tree(?) GROUP BY parent,key HAVING count(*)>1")?
        .exists([raw])?
        || !object.iter().all(|(key, value)| match key.as_str() {
            // 版本、评分、根、系列及标签由已有解码器和下方引用核验负责。
            "version" | "rootId" | "seriesId" | "ratingMin" | "ratingMax" | "includeTags"
            | "excludeTags" | "tagNames" | "deletedTags" => true,
            "text" => value.is_null() || value.is_string(),
            "unrated" | "expandAliases" | "descending" => value.is_boolean(),
            "randomSeed" => value.is_null() || value.is_u64(),
            "status" => matches!(value.as_str(), Some("all" | "ok" | "missing")),
            "sort" => matches!(
                value.as_str(),
                Some("added" | "title" | "rating" | "last_read" | "page_count" | "random")
            ),
            "formats" => value.as_array().is_some_and(|items| {
                items
                    .iter()
                    .all(|item| matches!(item.as_str(), Some("folder" | "zip" | "cbz")))
            }),
            _ => false,
        })
    {
        return Err(BAD_QUERY);
    }
    Ok(value)
}

fn tag_snapshot(query: &Value, all_tags: &Ids) -> Result<(Ids, usize), DbError> {
    let mut referenced = Ids::new();
    for key in ["includeTags", "excludeTags"] {
        if let Some(values) = query.get(key) {
            for v in values.as_array().ok_or(BAD_QUERY)? {
                referenced.insert(v.as_i64().ok_or(BAD_QUERY)?);
            }
        }
    }
    let mut deleted = Ids::new();
    for key in ["tagNames", "deletedTags"] {
        if let Some(values) = query.get(key) {
            for (name, value) in values.as_object().ok_or(BAD_QUERY)? {
                let id = name.parse::<i64>().map_err(|_| BAD_QUERY)?;
                if id.to_string() != *name || !referenced.contains(&id) {
                    return Err(BAD_QUERY);
                }
                if key == "tagNames" {
                    if !value.is_string() {
                        return Err(BAD_QUERY);
                    }
                } else if value == 1 {
                    deleted.insert(id);
                } else {
                    return Err(BAD_QUERY);
                }
            }
        }
    }
    for id in &referenced {
        // 已删标签可以与新标签同号，不能把后者当成旧快照的引用。
        if (!all_tags.contains(id) && !deleted.contains(id))
            || !query["tagNames"][id.to_string()].is_string()
        {
            return Err(BAD_QUERY);
        }
    }
    referenced.retain(|id| !deleted.contains(id));
    Ok((referenced, deleted.len()))
}

type Selected = (BTreeMap<i64, Option<i64>>, Vec<Saved>);

pub(super) struct Catalog {
    series: BTreeMap<i64, Series>,
    collections: Vec<Collection>,
    pub(super) all_tags: Ids,
}

impl Catalog {
    pub(super) fn read(db: &Connection, split: &Split) -> Result<Self, DbError> {
        let mut series = read_series(db, split)?;
        let all_tags = db
            .prepare("SELECT id FROM tags")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Ids>>()?;
        let mut collections = Vec::new();
        // 使用现有的解码器校验版本、评分和最终可用的筛选条件。
        repo::collections::list(db)?;
        for row in Saved::list(db)? {
            let query = read_query(db, &row.query)?;
            let series_id = reference(&query, "seriesId")?;
            let mut side = reference(&query, "rootId")?
                .map(|id| {
                    one_side(
                        split.roots(Side::Retained).contains(&id),
                        split.roots(Side::Moved).contains(&id),
                    )
                    .map_err(|_| BAD_ROOT)
                })
                .transpose()?;
            let (tags, missing) = tag_snapshot(&query, &all_tags)?;
            if let Some(id) = series_id {
                match &mut series.get_mut(&id).ok_or(BAD_SERIES)?.route {
                    Route::Fixed(c) => {
                        if side.is_some_and(|s| !c.includes(s)) {
                            return Err(BAD_PAIR);
                        }
                        side = SIDES.into_iter().find(|&s| c.includes(s));
                    }
                    Route::Ask(c) => {
                        if let Some(s) = side {
                            c.allowed.retain(|choice| choice.includes(s));
                            if c.allowed.is_empty() {
                                return Err(BAD_PAIR);
                            }
                        }
                    }
                }
            }
            // 全文搜索的别名扩展按目标库重新匹配，不能带走原库的个人对照。
            let aliases = side != Some(Side::Retained)
                && query["expandAliases"] != false
                && query["text"].as_str().is_some_and(|s| !s.trim().is_empty());
            let route = if row.preset(&query) {
                Route::Fixed(Choice::Both)
            } else if let Some(fixed) = side.filter(|_| tags.is_empty() && missing == 0 && !aliases)
            {
                Route::Fixed(single(fixed))
            } else {
                let linked = series_id
                    .map(|id| format!("，须与系列 #{id} 同侧"))
                    .unwrap_or_default();
                let text = if aliases {
                    "，文本匹配不带入原库个人别名，结果可能变化"
                } else {
                    ""
                };
                Route::Ask(Conflict {
                    key: format!("collection:{}", row.id),
                    label: format!(
                        "智能合集 #{} 连同完整筛选、{} 个标签定义和 {missing} 个已删快照{linked}{text}",
                        row.id,
                        tags.len()
                    ),
                    count: 1,
                    allowed: side.map_or_else(|| ALL.to_vec(), |s| vec![single(s)]),
                })
            };
            collections.push(Collection {
                row,
                route,
                tags,
                series: series_id,
                missing,
            });
        }
        Ok(Self {
            series,
            collections,
            all_tags,
        })
    }

    pub(super) fn preview(self, out: &mut PreviewData) {
        let mut fixed = [0; 2];
        let mut members = [0; 2];
        let mut missing = 0;
        let mut presets = 0;
        for s in self.series.into_values() {
            if let Route::Fixed(c) = s.route {
                for (i, side) in SIDES.into_iter().enumerate() {
                    members[i] += u64::from(c.includes(side));
                }
            }
            s.route.preview(out);
        }
        for item in self.collections {
            missing += item.missing as u64;
            if let Route::Fixed(c) = item.route {
                if c == Choice::Both {
                    presets += 1;
                } else {
                    for (i, side) in SIDES.into_iter().enumerate() {
                        fixed[i] += u64::from(c.includes(side));
                    }
                }
            }
            item.route.preview(out);
        }
        for (i, side) in SIDES.into_iter().enumerate() {
            impact(
                out,
                Some(side),
                "随作品归属或原库保留的单侧系列",
                members[i],
            );
            impact(out, Some(side), "随根或系列保留的智能合集", fixed[i]);
        }
        impact(
            out,
            None,
            "两侧保留现有评分预设，已删除的预设不重建",
            presets,
        );
        impact(out, None, "保留已删标签快照，不关联同号新标签", missing);
    }

    pub(super) fn tag_ids(&self, selected: &[Saved]) -> (Ids, Ids) {
        let ids: Ids = selected.iter().map(|item| item.id).collect();
        let mut all = Ids::new();
        let mut needed = Ids::new();
        for item in &self.collections {
            all.extend(&item.tags);
            if ids.contains(&item.row.id) {
                needed.extend(&item.tags);
            }
        }
        (all, needed)
    }

    pub(super) fn select(&self, side: Side, choices: &Choices) -> Result<Selected, DbError> {
        let mut series = BTreeMap::new();
        for (&id, item) in &self.series {
            if item.route.includes(side, choices)? {
                series.insert(id, item.cover.filter(|(s, _)| *s == side).map(|(_, id)| id));
            }
        }
        let mut rows = Vec::new();
        for item in &self.collections {
            if item.route.includes(side, choices)? {
                if item.series.is_some_and(|id| !series.contains_key(&id)) {
                    return Err(BAD_PAIR);
                }
                let mut row = item.row.clone();
                row.position = rows.len() as i64;
                rows.push(row);
            }
        }
        Ok((series, rows))
    }
}
