//! 仅比较主库和封面缓存，不打开资料库文件。
use super::{
    editions::{self, EditionFormat},
    settings, text_enum, EditionId, WorkId,
};
use crate::{
    db::{LibraryDb, ThumbsDb},
    error::DbError,
    query::search_fold,
    thumbs::cover_rev,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
};
use unicode_normalization::UnicodeNormalization;

text_enum! {
    /// 查重类别，按可信度从高到低处理。
    Kind { Exact=>"exact", Versions=>"versions", Suspected=>"suspected" }
}

#[derive(Debug, Clone)]
pub struct Member {
    pub id: EditionId,
    pub work: WorkId,
    pub title: String,
    pub format: EditionFormat,
    pub pages: u32,
    pub size: i64,
    pub languages: Vec<String>,
    pub attributes: Vec<String>,
    pub root: String,
    pub path: String,
    pub added: i64,
    pub rating: Option<i64>,
    pub rev: String,
    fp: Option<editions::Fingerprint>,
    hash: Option<i64>,
    normalized: String,
}
#[derive(Debug)]
pub struct Group {
    pub kind: Kind,
    pub key: String,
    /// 完整成员快照，用于识别未进入前 20 名的新版本。
    pub member_ids: Vec<i64>,
    pub ignored: bool,
    pub suggested: EditionId,
    pub members: Vec<Member>,
}

#[derive(serde::Deserialize)]
struct Dictionary {
    suffixes: Vec<String>,
}

fn normalize(title: &str, suffixes: &[String]) -> String {
    let text = title.nfkc().collect::<String>().to_lowercase();
    let mut s = text.trim();
    while let Some((_, tail)) = s.strip_prefix('[').and_then(|s| s.split_once(']')) {
        s = tail.trim_start();
    }
    loop {
        if let Some(prefix) = suffixes
            .iter()
            .find_map(|suffix| s.strip_suffix(suffix.as_str()))
        {
            s = prefix.trim_end();
        } else if let Some((prefix, _)) = s
            .strip_suffix(')')
            .and_then(|s| s.rsplit_once('('))
            .filter(|(_, inner)| !volume_number(inner))
        {
            s = prefix.trim_end();
        } else {
            break;
        }
    }
    let folded = search_fold(s);
    // 「第1话」「Vol.2」「上」这类章节名在不同系列里经常重名，不能单凭标题判为疑似。
    if distinctive(&folded) {
        folded
    } else {
        String::new()
    }
}

/// 末尾的「(7)」「(上)」「(vol.2)」是卷号，不是原作名，不能去掉。
fn volume_number(inner: &str) -> bool {
    let mut rest = inner.trim().to_owned();
    for word in ["vol.", "vol", "第", "卷", "巻", "话", "話", "#"] {
        rest = rest.replace(word, "");
    }
    let rest = rest.trim();
    !rest.is_empty()
        && (rest
            .chars()
            .all(|c| c.is_numeric() || c == '.' || c == '-' || c == ' ')
            || ["上", "中", "下", "前編", "後編", "前篇", "后篇", "後篇"].contains(&rest))
}

fn distinctive(title: &str) -> bool {
    const CHAPTER_WORDS: [&str; 27] = [
        "chapter", "part", "vol", "ep", "第", "话", "話", "章", "回", "卷", "巻", "上", "中", "下",
        "前编", "前編", "后编", "後編", "前篇", "后篇", "後篇", "番外", "编", "編", "篇", "总集",
        "集",
    ];
    let mut rest = title.to_owned();
    for word in CHAPTER_WORDS {
        rest = rest.replace(word, "");
    }
    rest.chars()
        .filter(|c| c.is_alphanumeric() && !c.is_numeric())
        .count()
        >= 2
}

type Ignores = HashMap<(String, String), Vec<i64>>;
fn snapshot(conn: &Connection) -> Result<(Vec<Member>, Ignores), DbError> {
    let view = conn.unchecked_transaction()?;
    let opts = settings::get(&view)?;
    let dict: Dictionary = serde_json::from_str(include_str!(
        "../../../../../dictionaries/title-suffixes.json"
    ))
    .map_err(|_| DbError::InvalidArgument("标题后缀词典无效"))?;
    let suffixes = dict
        .suffixes
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase())
        .collect::<Vec<_>>();
    let mut tags = HashMap::<WorkId, (Vec<String>, Vec<String>)>::new();
    let mut stmt = view.prepare(
        "SELECT wt.work_id,t.namespace,t.name FROM work_tags wt
         JOIN tags t ON t.id=wt.tag_id
         WHERE t.namespace IN ('language','attribute') ORDER BY t.name",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let (languages, attributes) = tags.entry(row.get(0)?).or_default();
        if row.get::<_, String>(1)? == "language" {
            languages.push(row.get(2)?)
        } else {
            attributes.push(row.get(2)?)
        }
    }
    let mut stmt = view.prepare(
        "SELECT e.id,e.work_id,w.title,e.format,e.page_count,e.size_bytes,r.display_name,
                e.rel_path,e.added_at,w.rating,e.fp,e.fp_algo,e.mtime_ns,EXISTS(SELECT 1 FROM page_marks m WHERE m.edition_id=e.id AND page_index=0 AND kind='ad')
         FROM editions e JOIN works w ON e.work_id=w.id JOIN roots r ON e.root_id=r.id
         WHERE e.status='ok' ORDER BY e.id",
    )?;
    let books = stmt
        .query_map([], |row| {
            let work = row.get(1)?;
            let (languages, attributes) = tags.get(&work).cloned().unwrap_or_default();
            let fp = editions::fingerprint(row, 10, 11)?;
            let size = row.get(5)?;
            let title: String = row.get(2)?;
            Ok(Member {
                id: row.get(0)?,
                work,
                normalized: normalize(&title, &suffixes),
                title,
                format: row.get(3)?,
                pages: row.get(4)?,
                size,
                languages,
                attributes,
                root: row.get(6)?,
                path: row.get(7)?,
                added: row.get(8)?,
                rating: row.get(9)?,
                rev: crate::thumbs::page_cover_rev(
                    cover_rev(
                        fp,
                        size,
                        row.get(12)?,
                        opts.thumb_size,
                        opts.thumb_quality as u8,
                    ),
                    if row.get::<_, bool>(13)? {
                        crate::thumbs::cover_page(&view, row.get(0)?, row.get(4)?)?
                    } else {
                        0
                    },
                ),
                fp,
                hash: None,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut ignores = Ignores::new();
    let mut stmt = view.prepare("SELECT kind,key,members FROM duplicate_ignores")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if let Ok(ids) = serde_json::from_str(&row.get::<_, String>(2)?) {
            ignores.insert((row.get(0)?, row.get(1)?), ids);
        }
    }
    Ok((books, ignores))
}

/// 先分组再过滤，避免已忽略的版本落入低可信度组。
pub fn list(
    db: &LibraryDb,
    thumbs: &ThumbsDb,
    kind: Option<Kind>,
    include_ignored: bool,
) -> Result<Vec<Group>, DbError> {
    let (mut books, ignores) = db.read(snapshot)?;
    if kind.is_none_or(|k| k == Kind::Suspected) {
        let hashes = thumbs.read(|conn| {
            let mut stmt =
                conn.prepare("SELECT edition_id,rev,dhash FROM covers WHERE dhash IS NOT NULL")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, EditionId>(0)?,
                    (r.get::<_, String>(1)?, r.get::<_, i64>(2)?),
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
        })?;
        for b in &mut books {
            b.hash = hashes
                .get(&b.id)
                .filter(|(rev, _)| rev == &b.rev)
                .map(|(_, h)| *h);
        }
    }
    let mut groups = Vec::new();
    let mut used = vec![false; books.len()];
    for category in [Kind::Exact, Kind::Versions, Kind::Suspected] {
        let mut buckets = BTreeMap::<String, Vec<usize>>::new();
        if category == Kind::Suspected {
            buckets = suspected(&books, &used);
        } else {
            for (i, b) in books.iter().enumerate() {
                if used[i] {
                    continue;
                }
                let key = if category == Kind::Exact {
                    let Some(fp) = b.fp else { continue };
                    format!(
                        "{}:{}:{:032x}",
                        b.format.as_str(),
                        fp.algorithm,
                        u128::from_be_bytes(fp.bytes)
                    )
                } else {
                    b.work.0.to_string()
                };
                buckets.entry(key).or_default().push(i);
            }
        }
        for (mut key, mut indices) in buckets.into_iter().filter(|(_, v)| v.len() > 1) {
            for &i in &indices {
                used[i] = true;
            }
            if kind.is_some_and(|k| k != category) {
                continue;
            }
            let mut member_ids = indices.iter().map(|&i| books[i].id.0).collect::<Vec<_>>();
            member_ids.sort_unstable();
            let subset = |ids: &Vec<i64>| member_ids.iter().all(|id| ids.binary_search(id).is_ok());
            // 疑似组以最小版本 ID 为键。该版本失效时仍允许从剩余成员找到原忽略记录。
            let mut ignored = ignores
                .get(&(category.as_str().to_owned(), key.clone()))
                .is_some_and(subset);
            if !ignored && category == Kind::Suspected {
                if let Some(((_, old_key), _)) = ignores
                    .iter()
                    .filter(|((k, _), ids)| k == category.as_str() && subset(ids))
                    .min_by_key(|(_, ids)| ids.len())
                {
                    key = old_key.clone();
                    ignored = true;
                }
            }
            if ignored && !include_ignored {
                continue;
            }
            if category == Kind::Suspected {
                indices.truncate(20);
                indices.sort_unstable();
            }
            let members = indices
                .into_iter()
                .map(|i| books[i].clone())
                .collect::<Vec<_>>();
            if let Some(best) = members.iter().max_by_key(|b| {
                (
                    b.pages,
                    b.languages.iter().any(|s| s == "中文"),
                    b.size,
                    Reverse(b.added),
                    Reverse(b.id),
                )
            }) {
                groups.push(Group {
                    member_ids,
                    kind: category,
                    key,
                    ignored,
                    suggested: best.id,
                    members,
                });
            }
        }
        if kind == Some(category) {
            break;
        }
    }
    Ok(groups)
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn suspected(books: &[Member], used: &[bool]) -> BTreeMap<String, Vec<usize>> {
    let mut parent = (0..books.len()).collect::<Vec<_>>();
    let mut scores = vec![(0u32, 0u64); books.len()];
    let mut candidates = (0..books.len()).filter(|&i| !used[i]).collect::<Vec<_>>();
    candidates.sort_by_key(|&i| books[i].pages);
    for (pos, &i) in candidates.iter().enumerate() {
        let a = &books[i];
        for &j in &candidates[pos + 1..] {
            let b = &books[j];
            let delta = b.pages - a.pages;
            if delta > 2 {
                break;
            }
            if a.work == b.work {
                continue;
            }
            let title = !a.normalized.is_empty() && a.normalized == b.normalized;
            let distance = a.hash.zip(b.hash).map_or(65, |(x, y)| (x ^ y).count_ones());
            if !title && distance > 6 {
                continue;
            }
            let x = root(&mut parent, i);
            let y = root(&mut parent, j);
            parent[x.max(y)] = x.min(y);
            // 先比较直接相似的邻居数量，再比较标题、封面距离和页差。
            for k in [i, j] {
                scores[k].0 += 1;
                scores[k].1 += u64::from(u32::from(!title) * 200 + distance * 3 + delta);
            }
        }
    }
    let mut groups = BTreeMap::<String, Vec<usize>>::new();
    for i in candidates {
        if scores[i].0 > 0 {
            let first = root(&mut parent, i);
            groups
                .entry(books[first].id.0.to_string())
                .or_default()
                .push(i);
        }
    }
    for indices in groups.values_mut() {
        indices.sort_by_key(|&i| (Reverse(scores[i].0), scores[i].1, books[i].id));
    }
    groups
}

/// 持久化用户确认过的成员快照。
pub fn ignore(
    tx: &Transaction<'_>,
    kind: Kind,
    key: &str,
    mut members: Vec<i64>,
    now: i64,
) -> Result<(), DbError> {
    members.sort_unstable();
    members.dedup();
    if members.len() < 2 || key.is_empty() {
        return Err(DbError::InvalidArgument("重复组无效"));
    }
    let json =
        serde_json::to_string(&members).map_err(|_| DbError::InvalidArgument("版本列表无效"))?;
    tx.execute(
        "INSERT INTO duplicate_ignores(kind,key,members,created_at) VALUES(?1,?2,?3,?4)
        ON CONFLICT(kind,key) DO UPDATE SET members=excluded.members,created_at=excluded.created_at",
        params![kind.as_str(), key, json, now],
    )?;
    Ok(())
}

/// 撤销一张卡片的忽略：从记录里去掉这张卡片的成员，剩下不足两个时删除记录。
/// 疑似组拆开后多张卡片共用一条记录，这样撤销其中一张不会恢复其他卡片。
pub fn unignore(
    tx: &Transaction<'_>,
    kind: Kind,
    key: &str,
    members: &[i64],
) -> Result<(), DbError> {
    let saved: Option<String> = tx
        .query_row(
            "SELECT members FROM duplicate_ignores WHERE kind=?1 AND key=?2",
            params![kind.as_str(), key],
            |row| row.get(0),
        )
        .optional()?;
    let Some(saved) = saved else { return Ok(()) };
    let remaining = serde_json::from_str::<Vec<i64>>(&saved)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| !members.contains(id))
        .collect::<Vec<_>>();
    if members.is_empty() || remaining.len() < 2 {
        tx.execute(
            "DELETE FROM duplicate_ignores WHERE kind=?1 AND key=?2",
            params![kind.as_str(), key],
        )?;
    } else {
        let json = serde_json::to_string(&remaining)
            .map_err(|_| DbError::InvalidArgument("版本列表无效"))?;
        tx.execute(
            "UPDATE duplicate_ignores SET members=?3 WHERE kind=?1 AND key=?2",
            params![kind.as_str(), key, json],
        )?;
    }
    Ok(())
}
