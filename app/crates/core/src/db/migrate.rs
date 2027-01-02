//! SQLite 迁移、校验与在线备份。

use crate::error::DbError;
use rusqlite::{
    backup::{Backup, StepResult},
    params, Connection, OpenFlags, TransactionBehavior,
};
use std::{fs, path::Path, time::Duration};
use time::OffsetDateTime;
use twox_hash::xxhash3_64;

const LIBRARY_MIGRATIONS: &[Migration<'static>] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../../migrations/library/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "search",
        sql: include_str!("../../migrations/library/0002_search.sql"),
    },
    Migration {
        version: 3,
        name: "reading_sessions",
        sql: include_str!("../../migrations/library/0003_reading_sessions.sql"),
    },
    Migration {
        version: 4,
        name: "tag_suggestions",
        sql: include_str!("../../migrations/library/0004_tag_suggestions.sql"),
    },
    Migration {
        version: 5,
        name: "tag_aliases",
        sql: include_str!("../../migrations/library/0005_tag_aliases.sql"),
    },
    Migration {
        version: 6,
        name: "page_favorites",
        sql: include_str!("../../migrations/library/0006_page_favorites.sql"),
    },
    Migration {
        version: 7,
        name: "duplicate_ignores",
        sql: include_str!("../../migrations/library/0007_duplicate_ignores.sql"),
    },
    Migration {
        version: 8,
        name: "online_tags",
        sql: include_str!("../../migrations/library/0008_online_tags.sql"),
    },
    Migration {
        version: 9,
        name: "gallery",
        sql: include_str!("../../migrations/library/0009_gallery.sql"),
    },
    Migration {
        version: 10,
        name: "gloss_cache",
        sql: include_str!("../../migrations/library/0010_gloss_cache.sql"),
    },
    Migration {
        version: 11,
        name: "ad_pages",
        sql: include_str!("../../migrations/library/0011_ad_pages.sql"),
    },
    Migration {
        version: 12,
        name: "smart_collections",
        sql: include_str!("../../migrations/library/0012_smart_collections.sql"),
    },
    Migration {
        version: 13,
        name: "ad_reason",
        sql: include_str!("../../migrations/library/0013_ad_reason.sql"),
    },
    Migration {
        version: 14,
        name: "page_mark_identity",
        sql: include_str!("../../migrations/library/0014_page_mark_identity.sql"),
    },
    Migration {
        version: 15,
        name: "multi_source_refs",
        sql: include_str!("../../migrations/library/0015_multi_source_refs.sql"),
    },
    Migration {
        version: 16,
        name: "work_notes",
        sql: include_str!("../../migrations/library/0016_work_notes.sql"),
    },
    Migration {
        version: 17,
        name: "remote_sessions",
        sql: include_str!("../../migrations/library/0017_remote_sessions.sql"),
    },
    Migration {
        version: 18,
        name: "remote_device_id",
        sql: include_str!("../../migrations/library/0018_remote_device_id.sql"),
    },
    Migration {
        version: 19,
        name: "remote_roles",
        sql: include_str!("../../migrations/library/0019_remote_roles.sql"),
    },
    Migration {
        version: 20,
        name: "series_cover_and_presets",
        sql: include_str!("../../migrations/library/0020_series_cover_and_presets.sql"),
    },
    Migration {
        version: 21,
        name: "integer_ratings",
        sql: include_str!("integer_ratings.sql"),
    },
    Migration {
        version: 22,
        name: "local_import",
        sql: include_str!("local_import.sql"),
    },
    Migration {
        version: 23,
        name: "partition_history",
        sql: include_str!("partition_history.sql"),
    },
    Migration {
        version: 24,
        name: "reading_policy",
        sql: include_str!("reading_policy.sql"),
    },
];

const THUMBS_MIGRATIONS: &[Migration<'static>] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../../migrations/thumbs/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "dhash",
        sql: include_str!("../../migrations/thumbs/0002_dhash.sql"),
    },
    Migration {
        version: 3,
        name: "page_hashes",
        sql: include_str!("../../migrations/thumbs/0003_page_hashes.sql"),
    },
    Migration {
        version: 4,
        name: "ad_detection",
        sql: include_str!("../../migrations/thumbs/0004_ad_detection.sql"),
    },
];

/// 一条连续编号的数据库迁移。
#[derive(Clone, Copy)]
pub struct Migration<'a> {
    pub version: i32,
    pub name: &'a str,
    pub sql: &'a str,
}

impl Migration<'_> {
    fn checksum(&self) -> String {
        format!("{:016x}", xxhash3_64::Hasher::oneshot(self.sql.as_bytes()))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Kind {
    Library,
    Thumbs,
}

impl Kind {
    pub(super) const fn file_name(self) -> &'static str {
        match self {
            Self::Library => "library.db",
            Self::Thumbs => "thumbs.db",
        }
    }

    const fn application_id(self) -> i32 {
        match self {
            Self::Library => 0x425A4C31,
            Self::Thumbs => 0x425A5431,
        }
    }

    pub(super) const fn migrations(self) -> &'static [Migration<'static>] {
        match self {
            Self::Library => LIBRARY_MIGRATIONS,
            Self::Thumbs => THUMBS_MIGRATIONS,
        }
    }
}

/// 返回内置的主库迁移，可追加测试迁移后交给 [`apply_library`]。
pub const fn library_migrations() -> &'static [Migration<'static>] {
    LIBRARY_MIGRATIONS
}

/// 在主库写连接上应用指定迁移列表。
/// 调用方需提供该连接对应的数据目录，并在启动写线程前调用。
/// 若文件检查失败，将禁用该连接关闭时的自动回写。调用方应关闭连接并排除异常后重新打开。
pub fn apply_library(
    connection: &mut Connection,
    data_dir: &Path,
    migrations: &[Migration<'_>],
) -> Result<(), DbError> {
    apply(connection, data_dir, Kind::Library, migrations)
}

pub(super) fn inspect(
    connection: &Connection,
    kind: Kind,
    migrations: &[Migration<'_>],
) -> Result<i32, DbError> {
    let (application_id, found, has_schema): (i32, i32, bool) = connection.query_row(
        "SELECT application_id,user_version,EXISTS(SELECT 1 FROM sqlite_schema)
         FROM pragma_application_id(),pragma_user_version()",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let supported = migrations.last().map_or(0, |migration| migration.version);
    if application_id != kind.application_id() {
        let empty = application_id == 0 && found == 0 && !has_schema;
        if !empty {
            return Err(DbError::WrongApplication);
        }
    }
    if found > supported {
        return Err(DbError::TooNew { found, supported });
    }
    if found < 0 {
        return Err(DbError::MigrationHistory);
    }
    Ok(found)
}

pub(super) fn apply(
    connection: &mut Connection,
    data_dir: &Path,
    kind: Kind,
    migrations: &[Migration<'_>],
) -> Result<(), DbError> {
    if migrations.is_empty()
        || (1..)
            .zip(migrations)
            .any(|(version, m)| m.version != version)
    {
        return Err(DbError::MigrationOrder);
    }
    let mut backed_up = false;
    let mut fresh_library = false;
    loop {
        super::check_connection_files(connection)?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version = inspect(&tx, kind, migrations)?;
        fresh_library |= kind == Kind::Library && version == 0;
        let applied = version as usize;
        if kind == Kind::Library && applied > 0 {
            validate_history(&tx, &migrations[..applied]).map_err(migration_error)?;
        }
        let Some(migration) = migrations.get(applied) else {
            return Ok(());
        };

        if kind == Kind::Library && !backed_up {
            if version > 0 {
                // 保留写锁，用独立读连接复制迁移前的已提交快照。
                let path = tx
                    .path()
                    .filter(|path| !path.is_empty())
                    .ok_or(DbError::InvalidArgument("备份需要文件型数据库"))?;
                let source = super::open_sqlite(Path::new(path), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                source.busy_timeout(Duration::from_secs(5))?;
                backup(&source, data_dir, version).map_err(migration_error)?;
            }
            backed_up = true;
        }

        let migrate_one = || {
            tx.execute_batch(migration.sql)?;
            // 仅内置的本步脚本可触发旧证据回填。和建表、校验记录及版本号共同提交。
            if kind == Kind::Library
                && migration.version == 23
                && migration.name == LIBRARY_MIGRATIONS[22].name
                && migration.sql == LIBRARY_MIGRATIONS[22].sql
            {
                super::repo::tags::targets::upgrade(&tx)?;
            }
            if kind == Kind::Library
                && migration.version == 24
                && migration.name == LIBRARY_MIGRATIONS[23].name
                && migration.sql == LIBRARY_MIGRATIONS[23].sql
            {
                crate::local_metadata::mapping::HistoryIndex::backfill(&tx)?;
            }
            if version == 0 {
                tx.pragma_update(None, "application_id", kind.application_id())?;
                if kind == Kind::Library {
                    super::repo::settings::initialize_meta(&tx)?;
                }
            }
            if kind == Kind::Library {
                tx.execute(
                    "INSERT INTO schema_migrations (version, name, checksum, applied_at, app_version)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![migration.version, migration.name, migration.checksum(), now_ms(), env!("CARGO_PKG_VERSION")],
                )?;
            }
            // 新库没有历史成员，默认三档互斥。升级库保留旧半分边界映射。
            if fresh_library && migration.name == "integer_ratings" {
                tx.execute_batch(
                    "UPDATE smart_collections SET query=json_set(query,'$.ratingMax',
                    CASE name WHEN '3星喜欢' THEN 7 ELSE 9 END)
                    WHERE name IN ('3星喜欢','4星喜欢')",
                )?;
            }
            if kind == Kind::Library && migration.name == "series_cover_and_presets" {
                let mut marked = tx.prepare(
                    "SELECT edition_id FROM page_marks WHERE page_index=0 AND kind='ad'",
                )?;
                for id in marked.query_map([], |r| r.get(0))? {
                    crate::ads::enqueue_cover(&tx, id?)?;
                }
            }
            tx.pragma_update(None, "user_version", migration.version)?;
            tx.commit()?;
            Ok(())
        };
        migrate_one().map_err(migration_error)?;
    }
}

pub(super) fn validate_history(
    connection: &Connection,
    migrations: &[Migration<'_>],
) -> Result<(), DbError> {
    let mut statement =
        connection.prepare("SELECT version, checksum FROM schema_migrations ORDER BY version")?;
    let mut rows = statement.query([])?;
    for migration in migrations {
        let row = rows.next()?.ok_or(DbError::MigrationHistory)?;
        if row.get::<_, i32>(0)? != migration.version
            || row.get::<_, String>(1)? != migration.checksum()
        {
            return Err(DbError::MigrationHistory);
        }
    }
    if rows.next()?.is_some() {
        return Err(DbError::MigrationHistory);
    }
    Ok(())
}

fn migration_error(error: DbError) -> DbError {
    DbError::Migration(Box::new(error))
}

pub(super) fn now_ms() -> i64 {
    let now = OffsetDateTime::now_utc();
    now.unix_timestamp() * 1_000 + i64::from(now.millisecond())
}

pub(super) fn timestamp(time: OffsetDateTime) -> String {
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        time.year(),
        u8::from(time.month()),
        time.day(),
        time.hour(),
        time.minute(),
        time.second()
    )
}

pub(super) fn snapshot(source: &Connection, pending: &Path) -> Result<(), DbError> {
    super::check_connection_files(source)?;
    let mut target = super::open_sqlite(pending, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let backup = Backup::new(source, &mut target)?;
    if backup.step(-1)? != StepResult::Done {
        return Err(DbError::BackupIncomplete);
    }
    drop(backup);
    super::allow_close_checkpoint(&target)
}

fn backup(source: &Connection, data_dir: &Path, version: i32) -> Result<(), DbError> {
    let directory = data_dir.join("backups");
    fs::create_dir_all(&directory)?;
    // 备份和保留策略都只能作用于数据目录内，不能沿符号链接或目录联接清理文件。
    if !fs::symlink_metadata(&directory)?.is_dir() {
        return Err(DbError::InvalidArgument("备份路径须为普通目录"));
    }
    let instant = OffsetDateTime::now_utc();
    let mut offset = time::Duration::ZERO;
    let (destination, pending) = loop {
        let path = directory.join(format!(
            "library-v{version}-{}.db",
            timestamp(instant + offset)
        ));
        if !path.try_exists()? {
            let pending = path.with_extension("db.pending");
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&pending)
            {
                Ok(_) => break (path, pending),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        offset += time::Duration::SECOND;
    };

    // 备份完成后才发布，避免中断留下的文件挤掉可用备份。
    let copy = || -> Result<(), DbError> {
        snapshot(source, &pending)?;
        fs::rename(&pending, &destination)?;
        Ok(())
    };
    if let Err(error) = copy() {
        if let Err(cleanup) = fs::remove_file(&pending) {
            log::warn!(
                "无法清除不完整的数据库备份 code={}",
                DbError::from(cleanup).code().as_str()
            );
        }
        return Err(error);
    }
    prune_backups(&directory, &destination)
}

fn prune_backups(directory: &Path, current: &Path) -> Result<(), DbError> {
    let mut backups = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        // 本次迁移的恢复点必须保留，即使系统时间比旧备份的时间早。
        if entry.path() == current || !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some((version, stamp)) = name
            .to_str()
            .and_then(|name| name.strip_prefix("library-v"))
            .and_then(|name| name.strip_suffix(".db"))
            .and_then(|name| name.split_once('-'))
        else {
            continue;
        };
        if version.parse::<u32>().is_ok()
            && stamp.len() == 15
            && stamp.bytes().enumerate().all(|(index, byte)| {
                if index == 8 {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            })
        {
            backups.push((stamp.to_owned(), entry.path()));
        }
    }
    backups.sort_unstable();
    for (_, path) in backups.iter().rev().skip(4) {
        fs::remove_file(path)?;
    }
    Ok(())
}
