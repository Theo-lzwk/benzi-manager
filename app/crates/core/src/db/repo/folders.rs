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
