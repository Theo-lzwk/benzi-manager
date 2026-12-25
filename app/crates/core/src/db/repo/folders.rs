//! 目录快照和文件夹含义规则。

use super::{
    check_batch, check_dir, check_path, text_enum, DirId, FolderRuleId, RootId, ScanRunId,
};
use crate::error::DbError;
use rusqlite::{params, Connection, Row, Transaction};

text_enum! {
    /// 扫描识别的目录分类。
    DirKind { Book => "book", Category => "category", Multivolume => "multivolume", Other => "other" }
}

text_enum! {
    /// 文件夹对后代作品的含义。
    FolderMeaning {
        None => "none", Acquired => "acquired", Event => "event", Rating => "rating",
        Author => "author", Circle => "circle", Type => "type", PersonalTag => "personal_tag",
        Series => "series", Single => "single", AuthorContainer => "author_container",
        TopicContainer => "topic_container", Ignore => "ignore",
    }
}

text_enum! {
    /// 文件夹规则的来源。
    RuleSource { Manual => "manual", Suggested => "suggested" }
}

/// 扫描到的目录快照。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirSnapshot {
    pub root_id: RootId,
    pub parent_id: Option<DirId>,
    pub rel_path: String,
    pub mtime_ns: i64,
    pub kind: DirKind,
    pub image_count: i64,
    pub subdir_count: i64,
    pub seen_scan_id: ScanRunId,
}

/// 已入库的目录及其快照。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dir {
    pub id: DirId,
    pub snapshot: DirSnapshot,
}

/// 在写事务中按根和相对路径 upsert 至多 1,000 个目录，按输入顺序返回 ID。
/// 父目录须已入库。
pub fn upsert_dirs(tx: &Transaction<'_>, snapshots: &[DirSnapshot]) -> Result<Vec<DirId>, DbError> {
    check_batch(snapshots)?;
    let mut stmt = tx.prepare_cached(
        "INSERT INTO dirs(root_id,parent_id,rel_path,mtime_ns,kind,image_count,subdir_count,seen_scan_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(root_id,rel_path) DO UPDATE SET
         parent_id=excluded.parent_id,mtime_ns=excluded.mtime_ns,kind=excluded.kind,
         image_count=excluded.image_count,subdir_count=excluded.subdir_count,seen_scan_id=excluded.seen_scan_id
         RETURNING id",
    )?;
    snapshots
        .iter()
        .map(|dir| {
            check_path(&dir.rel_path)?;
            if let Some(parent) = dir.parent_id {
                check_dir(tx, dir.root_id, Some(parent))?;
                let parent_path: String =
                    tx.query_row("SELECT rel_path FROM dirs WHERE id=?1", [parent], |r| {
                        r.get(0)
                    })?;
                let expected = dir
                    .rel_path
                    .rsplit_once('/')
                    .map_or("", |(parent, _)| parent);
                if dir.rel_path.is_empty() || expected != parent_path {
                    return Err(DbError::InvalidArgument("父目录与相对路径不符"));
                }
            }
            Ok(stmt.query_row(
                params![
                    dir.root_id,
                    dir.parent_id,
                    dir.rel_path,
                    dir.mtime_ns,
                    dir.kind,
                    dir.image_count,
                    dir.subdir_count,
                    dir.seen_scan_id
                ],
                |r| r.get(0),
            )?)
        })
        .collect()
}

fn as_dir(r: &Row<'_>) -> rusqlite::Result<Dir> {
    Ok(Dir {
        id: r.get(0)?,
        snapshot: DirSnapshot {
            root_id: r.get(1)?,
            parent_id: r.get(2)?,
            rel_path: r.get(3)?,
            mtime_ns: r.get(4)?,
            kind: r.get(5)?,
            image_count: r.get(6)?,
            subdir_count: r.get(7)?,
            seen_scan_id: r.get(8)?,
        },
    })
}

/// 在读连接上按相对路径列出根的全部目录。
pub fn list_dirs(conn: &Connection, root: RootId) -> Result<Vec<Dir>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id,root_id,parent_id,rel_path,mtime_ns,kind,image_count,subdir_count,seen_scan_id
         FROM dirs WHERE root_id=?1 ORDER BY rel_path",
    )?;
    let rows = stmt.query_map([root], as_dir)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在读连接上列出子树，包含前缀自身；空前缀表示整个根。
pub fn list_subtree(conn: &Connection, root: RootId, prefix: &str) -> Result<Vec<Dir>, DbError> {
    check_path(prefix)?;
    // ASCII '/' 的下一字节是 '0'，因此范围只包含以 "prefix/" 开头的路径。
    let mut stmt = conn.prepare(
        "SELECT id,root_id,parent_id,rel_path,mtime_ns,kind,image_count,subdir_count,seen_scan_id
         FROM dirs WHERE root_id=?1 AND
         (?2='' OR rel_path=?2 OR (rel_path>=?2||'/' AND rel_path<?2||'0')) ORDER BY rel_path",
    )?;
    let rows = stmt.query_map(params![root, prefix], as_dir)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在写事务中删除目录子树；版本保留，外键清空其目录引用。
pub fn delete_subtree(tx: &Transaction<'_>, root: RootId, prefix: &str) -> Result<usize, DbError> {
    check_path(prefix)?;
    Ok(tx.execute(
        "DELETE FROM dirs WHERE root_id=?1 AND
         (?2='' OR rel_path=?2 OR (rel_path>=?2||'/' AND rel_path<?2||'0'))",
        params![root, prefix],
    )?)
}

/// 规则所覆盖的根、相对路径和来源。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderRuleInput {
    pub root_id: RootId,
    pub rel_path: String,
    pub meaning: FolderMeaning,
    pub value: Option<String>,
    pub source: RuleSource,
    pub updated_at: i64,
}

/// 已入库的文件夹规则。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderRule {
    pub id: FolderRuleId,
    pub rule: FolderRuleInput,
}

/// 在写事务中按根和相对路径新增或替换规则。
/// 建议规则无法覆盖已确认的手动规则。
pub fn upsert_rule(tx: &Transaction<'_>, rule: &FolderRuleInput) -> Result<FolderRuleId, DbError> {
    check_path(&rule.rel_path)?;
    if rule.meaning == FolderMeaning::Rating {
        crate::folders::validate_value(rule.meaning, rule.value.as_deref())?;
    }
    tx.execute(
        "INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(root_id,rel_path) DO UPDATE SET meaning=excluded.meaning,value=excluded.value,
         source=excluded.source,updated_at=excluded.updated_at
         WHERE folder_rules.source<>'manual' OR excluded.source='manual'",
        params![rule.root_id, rule.rel_path, rule.meaning, rule.value, rule.source, rule.updated_at],
    )?;
    Ok(tx.query_row(
        "SELECT id FROM folder_rules WHERE root_id=?1 AND rel_path=?2",
        params![rule.root_id, rule.rel_path],
        |r| r.get(0),
    )?)
}

/// 在读连接上按相对路径列出根的所有规则。
pub fn list_rules(conn: &Connection, root: RootId) -> Result<Vec<FolderRule>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id,root_id,rel_path,meaning,value,source,updated_at
         FROM folder_rules WHERE root_id=?1 ORDER BY rel_path",
    )?;
    let rows = stmt.query_map([root], |r| {
        Ok(FolderRule {
            id: r.get(0)?,
            rule: FolderRuleInput {
                root_id: r.get(1)?,
                rel_path: r.get(2)?,
                meaning: r.get(3)?,
                value: r.get(4)?,
                source: r.get(5)?,
                updated_at: r.get(6)?,
            },
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在写事务中按 ID 删除文件夹规则。
pub fn delete_rule(tx: &Transaction<'_>, id: FolderRuleId) -> Result<bool, DbError> {
    Ok(tx.execute("DELETE FROM folder_rules WHERE id=?1", [id])? != 0)
}

/// 文件夹设置页使用的目录、入库数量和扫描时间。
pub struct FolderChild {
    pub dir: Dir,
    pub has_children: bool,
    pub book_count: u64,
    pub direct_books: u64,
    pub scan_time: i64,
}

// 列表和展开预判共享候选条件。查询中 d 指候选目录，?1 指根 ID。
macro_rules! kind_or_rule {
    () => {
        "d.kind IN ('category','multivolume')
         OR EXISTS(SELECT 1 FROM folder_rules r WHERE r.root_id=?1 AND r.rel_path=d.rel_path)"
    };
}

macro_rules! archive_candidate {
    ($initial:literal) => {
        concat!(
            $initial,
            " IN ('[','［','﹇') AND EXISTS(
                SELECT 1 FROM editions e WHERE e.dir_id=d.id
                AND e.format IN ('zip','cbz') AND e.status<>'missing' LIMIT 1 OFFSET 1)"
        )
    };
}

/// 查询下一层分类目录、已有规则的目录和可能作为系列的压缩包容器。
pub fn list_children(
    conn: &Connection,
    root: RootId,
    parent: &str,
) -> Result<Vec<FolderChild>, DbError> {
    check_path(parent)?;
    let mut stmt = conn.prepare_cached(concat!(
        "WITH RECURSIVE levels AS (
            SELECT d.id,d.parent_id,d.kind,d.rel_path,1 AS depth,
                   substr(d.rel_path,length(p.rel_path)+iif(p.rel_path='',1,2),1) AS initial
            FROM dirs p JOIN dirs d ON d.parent_id=p.id
            WHERE p.root_id=?1 AND p.rel_path=?2
            UNION ALL
            SELECT d.id,d.parent_id,d.kind,d.rel_path,2,
                   substr(d.rel_path,length(l.rel_path)+2,1) FROM levels l
            JOIN dirs d ON d.parent_id=l.id WHERE l.depth=1
         ), visible AS (
            SELECT d.* FROM levels d WHERE ",
        kind_or_rule!(),
        " OR (",
        archive_candidate!("d.initial"),
        ")
         ), children AS (
            SELECT d.* FROM visible v JOIN dirs d ON d.id=v.id WHERE v.depth=1
         ), subtree(child,id) AS (
            SELECT id,id FROM children
            UNION ALL
            SELECT s.child,d.id FROM subtree s JOIN dirs d ON d.parent_id=s.id
         ), counts AS (
            SELECT s.child,count(e.id) AS books,
                   count(e.id) FILTER (WHERE (s.id=s.child AND e.format IN ('zip','cbz'))
                       OR (d.parent_id=s.child AND e.format='folder')) AS direct_books
            FROM subtree s JOIN dirs d ON d.id=s.id
            JOIN editions e ON e.dir_id=s.id AND e.status<>'missing' GROUP BY s.child
         )
         SELECT c.id,c.root_id,c.parent_id,c.rel_path,c.mtime_ns,c.kind,c.image_count,
                c.subdir_count,c.seen_scan_id,
                EXISTS(SELECT 1 FROM visible v WHERE v.parent_id=c.id AND v.depth=2),
                coalesce(counts.books,0),coalesce(counts.direct_books,0),coalesce(s.started_at,0)
         FROM children c LEFT JOIN counts ON counts.child=c.id
         LEFT JOIN scan_runs s ON s.id=c.seen_scan_id ORDER BY c.rel_path",
    ))?;
    let rows = stmt.query_map(params![root, parent], |r| {
        Ok(FolderChild {
            dir: as_dir(r)?,
            has_children: r.get(9)?,
            book_count: r.get(10)?,
            direct_books: r.get(11)?,
            scan_time: r.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 检查是否有仅凭目录类型或已有规则即可显示的直属子目录。
pub fn has_child_by_kind_or_rule(
    conn: &Connection,
    root: RootId,
    parent: &str,
) -> Result<bool, DbError> {
    check_path(parent)?;
    Ok(conn
        .prepare_cached(concat!(
            "SELECT EXISTS(SELECT 1 FROM dirs p JOIN dirs d ON d.parent_id=p.id
             WHERE p.root_id=?1 AND p.rel_path=?2 AND (",
            kind_or_rule!(),
            "))"
        ))?
        .query_row(params![root, parent], |r| r.get(0))?)
}

/// 按需读取压缩包候选的建议数据，命中 predicate 时停止读取。
pub fn any_archive_child(
    conn: &Connection,
    root: RootId,
    parent: &str,
    mut predicate: impl FnMut(DirKind, &str, u64, i64) -> bool,
) -> Result<bool, DbError> {
    check_path(parent)?;
    let mut stmt = conn.prepare_cached(concat!(
        "SELECT d.kind,d.rel_path,
                (SELECT count(*) FROM editions e WHERE e.dir_id=d.id
                 AND e.format IN ('zip','cbz') AND e.status<>'missing')
                + (SELECT count(*) FROM dirs c JOIN editions e ON e.dir_id=c.id
                   WHERE c.parent_id=d.id AND e.format='folder' AND e.status<>'missing'),
                coalesce(s.started_at,0)
         FROM dirs p JOIN dirs d ON d.parent_id=p.id
         LEFT JOIN scan_runs s ON s.id=d.seen_scan_id
         WHERE p.root_id=?1 AND p.rel_path=?2 AND ",
        archive_candidate!("substr(d.rel_path,length(p.rel_path)+iif(p.rel_path='',1,2),1)")
    ))?;
    let mut rows = stmt.query(params![root, parent])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(1)?;
        if predicate(row.get(0)?, &path, row.get(2)?, row.get(3)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 检查指定目录是否直接包含至少两个未缺失的入库压缩包。
pub fn has_archive_pair(conn: &Connection, root: RootId, path: &str) -> Result<bool, DbError> {
    check_path(path)?;
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM dirs d JOIN editions e ON e.dir_id=d.id
          WHERE d.root_id=?1 AND d.rel_path=?2 AND e.format IN ('zip','cbz')
            AND e.status<>'missing' LIMIT 1 OFFSET 1)",
        )?
        .query_row(params![root, path], |r| r.get(0))?)
}

/// 查找指定根下的目录，并校验相对路径。
pub fn dir_kind(conn: &Connection, root: RootId, path: &str) -> Result<Option<DirKind>, DbError> {
    use rusqlite::OptionalExtension;
    check_path(path)?;
    Ok(conn
        .query_row(
            "SELECT kind FROM dirs WHERE root_id=?1 AND rel_path=?2",
            params![root, path],
            |r| r.get(0),
        )
        .optional()?)
}

/// 查询目录快照的扫描时间，供缺少年份的规则使用。
pub fn scan_time(conn: &Connection, root: RootId, path: &str) -> Result<Option<i64>, DbError> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT s.started_at FROM dirs d JOIN scan_runs s ON s.id=d.seen_scan_id
         WHERE d.root_id=?1 AND d.rel_path=?2",
            params![root, path],
            |r| r.get(0),
        )
        .optional()?)
}

/// 查询同根同路径的规则。
pub fn get_rule(
    conn: &Connection,
    root: RootId,
    path: &str,
) -> Result<Option<(FolderMeaning, Option<String>, RuleSource)>, DbError> {
    use rusqlite::OptionalExtension;
    check_path(path)?;
    Ok(conn
        .query_row(
            "SELECT meaning,value,source FROM folder_rules WHERE root_id=?1 AND rel_path=?2",
            params![root, path],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
}
