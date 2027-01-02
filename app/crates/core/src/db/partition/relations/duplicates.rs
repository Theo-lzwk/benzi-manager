//! versions 的 key 是作品 ID，suspected 是版本 ID，exact 是格式、算法和指纹。
//! members 是已确认的完整版本集合，不按数量或当前查重结果猜测旧关系。
use super::*;
use crate::db::repo::duplicates::Kind;
use rusqlite::params;

const INVALID_GROUP: DbError =
    DbError::Conflict("重复忽略记录的类型、键或成员无法核对，请先处理原库记录");
const COLLISION: DbError =
    DbError::Conflict("拆分后疑似重复组的键发生冲突，不能合并两份人工忽略记录");

pub(super) type Groups = BTreeMap<(String, String), (String, i64)>;

struct Record {
    kind: Kind,
    key: String,
    created: i64,
    members: [Vec<i64>; 2],
    route: Route,
}

fn id(value: &str) -> Result<i64, DbError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0 && n.to_string() == value)
        .ok_or(INVALID_GROUP)
}

fn exact_key(key: &str) -> Result<(), DbError> {
    use crate::db::repo::editions::EditionFormat;
    let mut fields = key.split(':');
    let format = fields.next().ok_or(INVALID_GROUP)?;
    EditionFormat::parse(format).ok_or(INVALID_GROUP)?;
    id(fields.next().ok_or(INVALID_GROUP)?)?;
    let hash = fields.next().ok_or(INVALID_GROUP)?;
    if fields.next().is_some()
        || hash.len() != 32
        || !hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(INVALID_GROUP);
    }
    Ok(())
}

// 旧版清理失联、回收和重扫都不会改忽略快照。AUTOINCREMENT 不复用旧 ID，
// 高水位内才可能是合法历史。绝不凭目录、名称或新指纹扩大原确认集合。
struct History {
    kind: Kind,
    key: String,
    created: i64,
    live: Vec<i64>,
    deleted: usize,
    changed: usize,
    stale_key: bool,
}

fn history(db: &Connection) -> Result<Vec<History>, DbError> {
    let (works, editions): (i64, i64) = db.query_row(
        "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='works'),0),
                coalesce((SELECT seq FROM sqlite_sequence WHERE name='editions'),0)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut stmt =
        db.prepare("SELECT kind,key,members,created_at FROM duplicate_ignores ORDER BY kind,key")?;
    let mut lookup = db.prepare(
        "SELECT work_id,CASE WHEN fp IS NOT NULL THEN
             format||':'||fp_algo||':'||lower(hex(fp)) END FROM editions WHERE id=?",
    )?;
    let mut records = Vec::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let kind = Kind::parse(&row.get::<_, String>(0)?).ok_or(INVALID_GROUP)?;
        let key: String = row.get(1)?;
        match kind {
            Kind::Exact => exact_key(&key)?,
            Kind::Versions if id(&key)? > works => return Err(INVALID_GROUP),
            Kind::Suspected if id(&key)? > editions => return Err(INVALID_GROUP),
            _ => {}
        }
        let saved: Vec<i64> =
            serde_json::from_str(&row.get::<_, String>(2)?).map_err(|_| INVALID_GROUP)?;
        if saved.len() < 2
            || saved.windows(2).any(|pair| pair[0] >= pair[1])
            || saved.iter().any(|&item| item <= 0 || item > editions)
        {
            return Err(INVALID_GROUP);
        }
        let (mut live, mut deleted, mut changed) = (Vec::new(), 0, 0);
        for item in saved {
            let mut matches = lookup.query([item])?;
            let Some(current) = matches.next()? else {
                deleted += 1;
                continue;
            };
            // missing/unreadable 仍占原 ID。只要实际键匹配，返盘后仍应按旧快照查重。
            let same = match kind {
                Kind::Exact => current.get::<_, Option<String>>(1)?.as_ref() == Some(&key),
                Kind::Versions => current.get::<_, i64>(0)? == id(&key)?,
                Kind::Suspected => true,
            };
            if same {
                live.push(item);
            } else {
                changed += 1;
            }
        }
        // 撤销一张疑似卡片可以合法移除原键成员，旧版仍按子集匹配。
        let stale_key = kind == Kind::Suspected && live.binary_search(&id(&key)?).is_err();
        records.push(History {
            kind,
            key,
            created: row.get(3)?,
            live,
            deleted,
            changed,
            stale_key,
        });
    }
    Ok(records)
}

/// 整库另存保留原 ID、高水位及历史集合，失效项不能指向后来的新版本。
pub(super) fn copy_impacts(db: &Connection) -> Result<Vec<Impact>, DbError> {
    let mut out = PreviewData::default();
    let mut totals = [0; 4];
    for record in history(db)? {
        totals[0] += record.deleted as u64;
        totals[1] += record.changed as u64;
        totals[2] += u64::from(record.stale_key);
        totals[3] += u64::from(record.live.len() < 2);
    }
    for (count, label) in totals.into_iter().zip([
        "整库另存保留重复忽略历史，已删除的版本编号不会被重新使用",
        "原作品、格式或指纹已变化的成员仅保留旧快照，不对新组生效",
        "疑似重复组的原键已不在成员中，沿用旧版按确认子集查找",
        "不足两个匹配版本的忽略组按历史保留，不新增忽略范围",
    ]) {
        impact(&mut out, Some(Side::Moved), label, count);
    }
    Ok(out.impacts)
}

fn read(db: &Connection, split: &Split) -> Result<Vec<Record>, DbError> {
    let mut checked = Vec::new();
    for (index, old) in history(db)?.into_iter().enumerate() {
        let History {
            kind,
            key,
            created,
            live,
            deleted,
            changed,
            stale_key,
        } = old;
        let mut members = [Vec::new(), Vec::new()];
        for item in live {
            let side = one_side(
                split.editions(Side::Retained).contains(&item),
                split.editions(Side::Moved).contains(&item),
            )
            .map_err(|_| INVALID_GROUP)?;
            members[usize::from(side == Side::Moved)].push(item);
        }
        let (left, right) = (members[0].len(), members[1].len());
        let route = if deleted == 0 && changed == 0 && !stale_key && (left == 0 || right == 0) {
            Route::Fixed(single(one_side(left > 0, right > 0)?))
        } else {
            let (allowed, effect) = match (left >= 2, right >= 2) {
                (true, true) => (ALL.to_vec(), "未选侧不保留忽略记录"),
                (true, false) => (
                    vec![Choice::Retained],
                    "仅原库保留有效子集，新库不足两个版本",
                ),
                (false, true) => (vec![Choice::Moved], "仅新库保留有效子集，原库不足两个版本"),
                (false, false) => (
                    vec![Choice::AcknowledgeLoss],
                    "两库均不足两个版本，确认两侧忽略记录都失效，仅旧快照可查",
                ),
            };
            let label = match kind {
                Kind::Exact => "完全重复",
                Kind::Versions => "同作多版本",
                Kind::Suspected => "疑似重复",
            };
            let mut reason = String::new();
            if deleted > 0 {
                reason.push_str(&format!("已删除 {deleted} 版。"));
            }
            if changed > 0 {
                let cause = if kind == Kind::Versions {
                    "作品归属"
                } else {
                    "格式或指纹"
                };
                reason.push_str(&format!("{cause}变化 {changed} 版。"));
            }
            if deleted + changed > 0 && (left >= 2 || right >= 2) {
                reason.push_str("失效项仅旧快照可查。");
            }
            if stale_key {
                reason.push_str("疑似组原键已不在成员中。");
            }
            let n = index + 1;
            Route::Ask(Conflict {
                // 不把指纹或文件路径塞进展示或决定键。
                key: format!("duplicates:{}:{n}", kind.as_str()),
                label: format!(
                    "{label}忽略组 #{n} 原库匹配 {left} 版，新库匹配 {right} 版。{reason}{effect}"
                ),
                count: (left + right + deleted + changed) as u64,
                allowed,
            })
        };
        checked.push(Record {
            kind,
            key,
            created,
            members,
            route,
        });
    }
    Ok(checked)
}

pub(super) fn preview(
    db: &Connection,
    split: &Split,
    out: &mut PreviewData,
) -> Result<(), DbError> {
    let mut fixed = [0; 2];
    let mut rekey = [0; 2];
    for record in read(db, split)? {
        for (i, side) in SIDES.into_iter().enumerate() {
            if matches!(record.route, Route::Fixed(c) if c.includes(side)) {
                fixed[i] += 1;
            }
            if record.kind == Kind::Suspected
                && record.members[i].len() >= 2
                && record.members[i].binary_search(&id(&record.key)?).is_err()
            {
                rekey[i] += 1;
            }
        }
        record.route.preview(out);
    }
    for (i, side) in SIDES.into_iter().enumerate() {
        impact(
            out,
            Some(side),
            "随本侧完整版本组保留的重复忽略记录",
            fixed[i],
        );
        impact(
            out,
            Some(side),
            "如保留该疑似重复组，将用本侧最小版本号重建组键",
            rekey[i],
        );
    }
    Ok(())
}

pub(super) fn select(
    db: &Connection,
    split: &Split,
    side: Side,
    choices: &Choices,
) -> Result<Groups, DbError> {
    let mut selected = Groups::new();
    for record in read(db, split)? {
        let members = &record.members[usize::from(side == Side::Moved)];
        if !record.route.includes(side, choices)? || members.len() < 2 {
            continue;
        }
        // 撤销一张卡片可能已从旧组删掉键所指版本。保留有效本地键，
        // 否则改用最小本地成员，碰撞时既不覆盖也不合并。
        let key = if record.kind == Kind::Suspected
            && members.binary_search(&id(&record.key)?).is_err()
        {
            members[0].to_string()
        } else {
            record.key
        };
        let value = serde_json::to_string(members).map_err(|_| INVALID_GROUP)?;
        if selected
            .insert((record.kind.as_str().into(), key), (value, record.created))
            .is_some()
        {
            return Err(COLLISION);
        }
    }
    Ok(selected)
}

pub(super) fn write(db: &Connection, selected: &Groups) -> Result<(), DbError> {
    db.execute("DELETE FROM duplicate_ignores", [])?;
    let mut insert =
        db.prepare("INSERT INTO duplicate_ignores(kind,key,members,created_at) VALUES(?,?,?,?)")?;
    for ((kind, key), (members, stamp)) in selected {
        insert.execute(params![kind, key, members, stamp])?;
    }
    Ok(())
}

pub(super) fn actual(db: &Connection) -> Result<Groups, DbError> {
    let mut stmt = db.prepare("SELECT kind,key,members,created_at FROM duplicate_ignores")?;
    let rows = stmt.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), (r.get(2)?, r.get(3)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
