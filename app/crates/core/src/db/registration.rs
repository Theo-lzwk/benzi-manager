//! 只在宿主取得数据锁后登记旧库。内部回滚快照保留原始状态，不用于导出。
use super::{
    migrate::{self, Kind},
    open_sqlite,
};
use crate::error::DbError;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

/// 登记日志的迁移前凭据。旧 schema 只存在 db_uuid，不能充当备份包已签发的 UID。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Inspection {
    pub version: i32,
    pub normalized_uuid: String,
    pub uid: Option<String>,
    pub counts: BTreeMap<String, u64>,
    pub snapshot_id: Option<String>,
}

pub(super) fn is_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn normalized_uuid(conn: &Connection) -> Result<String, DbError> {
    let uuid: String = conn.query_row("SELECT value FROM meta WHERE key='db_uuid'", [], |r| {
        r.get(0)
    })?;
    if uuid.len() != 36 || [8, 13, 18, 23].iter().any(|&i| uuid.as_bytes()[i] != b'-') {
        return Err(DbError::MigrationHistory);
    }
    let normalized = uuid.replace('-', "").to_ascii_lowercase();
    if !is_id(&normalized) {
        return Err(DbError::MigrationHistory);
    }
    Ok(normalized)
}

/// 轻量检查当前库身份，不遍历业务表。已登记库启动时仍须与登记项比较。
pub fn identity(conn: &Connection) -> Result<String, DbError> {
    let uuid = normalized_uuid(conn)?;
    let valid: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_options WHERE singleton=1 AND uid=?1)",
        [&uuid],
        |r| r.get(0),
    )?;
    if !valid {
        return Err(DbError::MigrationHistory);
    }
    Ok(uuid)
}

pub(super) fn check_integrity(conn: &Connection) -> Result<(), DbError> {
    if conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok"
        || conn.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(DbError::MigrationHistory);
    }
    Ok(())
}

/// 校验旧库的迁移链、库身份、完整性和登记对账项。由调用方保持写入静止。
pub fn inspect(conn: &Connection) -> Result<Inspection, DbError> {
    let migrations = migrate::library_migrations();
    let version = migrate::inspect(conn, Kind::Library, migrations)?;
    if version == 0 {
        return Err(DbError::MigrationHistory);
    }
    migrate::validate_history(conn, &migrations[..version as usize])?;
    check_integrity(conn)?;
    let uid = (version >= 22).then(|| identity(conn)).transpose()?;
    let mut counts = BTreeMap::new();
    for (since, table) in [
        (1, "roots"),
        (1, "works"),
        (1, "editions"),
        (3, "reading_sessions"),
        (1, "progress"),
        (6, "page_favorites"),
        (11, "page_marks"),
        (1, "work_tags"),
        (1, "tag_vetoes"),
        (4, "tag_suggestions"),
        (5, "tag_aliases"),
        (1, "series"),
        (1, "work_series"),
        (12, "smart_collections"),
        (1, "folder_rules"),
        (22, "local_batches"),
        (22, "local_items"),
        (22, "local_changes"),
        (22, "local_evidence"),
        (22, "local_scopes"),
    ] {
        let count = if version < since {
            0
        } else {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?
        };
        counts.insert(table.into(), count);
    }
    if version >= 24 {
        for table in READING_TABLES {
            counts.insert(
                table.into(),
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?,
            );
        }
        if counts["reading_policy"] != 1
            || counts["reading_targets"]
                != conn.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, u64>(0))?
        {
            return Err(DbError::MigrationHistory);
        }
    }
    for (since, name, filter) in [
        (
            1,
            "manual_ratings",
            // schema 21 将旧零分归为未评分。
            "works WHERE rating_source='manual' AND rating>0",
        ),
        (16, "notes", "works WHERE notes IS NOT NULL"),
        (
            1,
            "manual_tags",
            "work_tags WHERE source='manual' OR confirmed=1",
        ),
        (4, "rejected", "tag_suggestions WHERE state='rejected'"),
        (
            12,
            "presets",
            "smart_collections WHERE name IN ('3星喜欢','4星喜欢','5星喜欢')",
        ),
    ] {
        let count = if version < since {
            0
        } else {
            conn.query_row(&format!("SELECT count(*) FROM {filter}"), [], |r| r.get(0))?
        };
        counts.insert(name.into(), count);
    }
    Ok(Inspection {
        version,
        normalized_uuid: normalized_uuid(conn)?,
        uid,
        counts,
        snapshot_id: None,
    })
}

const READING_TABLES: [&str; 8] = [
    "reading_policy",
    "reading_targets",
    "reading_choices",
    "reading_keys",
    "reading_denials",
    "reading_blocks",
    "reading_block_keys",
    "reading_receipts",
];

impl Inspection {
    /// 用于升级中断的重入检查。允许停在任意已知的后续版本。
    pub fn matches_upgrade(&self, after: &Self) -> bool {
        if self.version > after.version
            || self.normalized_uuid != after.normalized_uuid
            || (self.uid.is_some() && self.uid != after.uid)
        {
            return false;
        }
        let mut expected = self.counts.clone();
        if self.version < 24 && after.version >= 24 {
            // 策略及每个标签的身份是唯一应由迁移新增的记录。
            for table in READING_TABLES {
                let count = match table {
                    "reading_policy" => 1,
                    "reading_targets" => after.counts.get(table).copied().unwrap_or_default(),
                    _ => 0,
                };
                expected.insert(table.into(), count);
            }
        }
        if self.version >= 20 || after.version < 20 {
            return expected == after.counts;
        }
        // schema 20 保留已有同名合集，仅补足缺失的三个预设。
        let Some(existing) = expected.insert("presets".into(), 3) else {
            return false;
        };
        let Some(total) = expected.get_mut("smart_collections") else {
            return false;
        };
        let Some(adjusted) = total.checked_sub(existing).and_then(|n| n.checked_add(3)) else {
            return false;
        };
        *total = adjusted;
        expected == after.counts
    }
}

/// 迁移完成后核对同一库、迁移版本和业务计数，返回可登记的 UID。
pub fn verify(conn: &Connection, before: &Inspection) -> Result<String, DbError> {
    let after = inspect(conn)?;
    if after.version as usize != migrate::library_migrations().len()
        || !before.matches_upgrade(&after)
    {
        return Err(DbError::Conflict("登记前后库身份或计数不一致"));
    }
    after.uid.ok_or(DbError::MigrationHistory)
}

pub(super) fn check_dir(path: &Path) -> Result<(), DbError> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(DbError::InvalidArgument("登记快照目录禁止重解析点"));
        }
    }
    if !meta.is_dir() {
        return Err(DbError::InvalidArgument("登记快照目录无效"));
    }
    Ok(())
}

pub(super) fn snapshot_dir(data: &Path, id: &str, create: bool) -> Result<PathBuf, DbError> {
    if !is_id(id) {
        return Err(DbError::InvalidArgument("登记快照编号无效"));
    }
    check_dir(data)?;
    let base = data.join("registration-snapshots");
    if create {
        match fs::create_dir(&base) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            other => other?,
        }
    }
    check_dir(&base)?;
    let dir = base.join(id);
    if create {
        fs::create_dir(&dir)?;
    }
    check_dir(&dir)?;
    Ok(dir)
}

/// 日志重入时校验原快照，不允许以迁移后的数据库冒充原件。
pub fn verify_snapshot(data: &Path, before: &Inspection) -> Result<(), DbError> {
    let id = before
        .snapshot_id
        .as_deref()
        .ok_or(DbError::BackupIncomplete)?;
    let dir = snapshot_dir(data, id, false)?;
    let conn = open_sqlite(&dir.join("library.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut copy = inspect(&conn)?;
    copy.snapshot_id.clone_from(&before.snapshot_id);
    if copy != *before {
        return Err(DbError::BackupIncomplete);
    }
    Ok(())
}

pub(super) fn reserve(file: &File, bytes: u64) -> io::Result<()> {
    // Windows 普通文件扩展会申请磁盘空间。其他平台 set_len 可能只创建稀疏文件。
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file.metadata()?.file_attributes() & (0x200 | 0x800) == 0 {
            file.set_len(bytes)?;
            return file.sync_all();
        }
    }
    use std::io::Read;
    let mut target = file;
    io::copy(&mut io::repeat(0).take(bytes), &mut target)?;
    file.sync_all()
}

/// 在已核验、与内容根隔离的数据目录中制作一致性快照。包含已提交的 WAL 页。
pub fn snapshot(conn: &Connection, data: &Path) -> Result<Inspection, DbError> {
    snapshot_with(conn, data, reserve)
}

pub(super) fn required_space(conn: &Connection) -> Result<u64, DbError> {
    let bytes: u64 = conn.query_row(
        "SELECT page_count*page_size FROM pragma_page_count(),pragma_page_size()",
        [],
        |r| r.get(0),
    )?;
    // 快照、两份暂存索引、迁移自带的备份和事务空间。另留小库的 DDL 开销。
    bytes
        .checked_mul(5)
        .and_then(|n| n.checked_add(8 * 1024 * 1024))
        .ok_or(DbError::BackupIncomplete)
}

fn snapshot_with(
    conn: &Connection,
    data: &Path,
    allocate: impl FnOnce(&File, u64) -> io::Result<()>,
) -> Result<Inspection, DbError> {
    super::check_connection_files(conn)?;
    let tx = conn.unchecked_transaction()?;
    let mut before = inspect(&tx)?;
    let required = required_space(&tx)?;
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(DbError::Random)?;
    let id = format!("{:032x}", u128::from_be_bytes(random));
    let dir = snapshot_dir(data, &id, true)?;
    before.snapshot_id = Some(id);
    let pending = dir.join("pending.db");
    let file = File::create_new(&pending)?;
    let result = (|| {
        allocate(&file, required)?;
        super::check_database_files(&pending)?;
        file.set_len(0)?;
        drop(file);
        migrate::snapshot(&tx, &pending)?;
        tx.commit()?;
        let copy = open_sqlite(&pending, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        copy.execute_batch("PRAGMA journal_mode=DELETE")?;
        super::allow_close_checkpoint(&copy)?;
        copy.close().map_err(|(_, e)| DbError::from(e))?;
        super::check_database_files(&pending)?;
        File::options().write(true).open(&pending)?.sync_all()?;
        fs::rename(&pending, dir.join("library.db"))?;
        verify_snapshot(data, &before)?;
        Ok(before)
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
        let _ = fs::remove_dir(dir);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_space_prevents_any_upgrade_or_publication() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut conn = Connection::open(dir.join("library.db")).unwrap();
        migrate::apply_library(&mut conn, dir, &migrate::library_migrations()[..21]).unwrap();
        let original = inspect(&conn).unwrap();
        let bytes = fs::metadata(dir.join("library.db")).unwrap().len();
        let result = snapshot_with(&conn, dir, |_, required| {
            assert!(required >= 5 * bytes);
            Err(io::ErrorKind::StorageFull.into())
        });
        assert!(matches!(result,Err(DbError::Io(e)) if e.kind()==io::ErrorKind::StorageFull));
        assert_eq!(inspect(&conn).unwrap(), original);
        assert_eq!(
            fs::read_dir(dir.join("registration-snapshots"))
                .unwrap()
                .count(),
            0
        );
        assert!(!dir.join("backups").exists());
    }
}
