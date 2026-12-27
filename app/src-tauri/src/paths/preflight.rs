//! 核实主库与已提交 WAL。期间不得创建日志、共享内存或临时副本。
use super::*;

pub(super) fn inspect(
    data: &Path,
    registered: Option<&[RegisteredRoot]>,
    probe: &dyn VolumeProbe,
) -> Result<DataPreflight, IpcError> {
    let db = data.join("library.db");
    let wal = sibling(&db, "-wal");
    let has_wal = nonempty_sibling(&db, "-wal").map_err(io_error)?;
    if nonempty_sibling(&db, "-journal").map_err(io_error)? {
        return Err(error(ErrorCode::Busy).with_detail("主库有未清理的回滚日志"));
    }
    if !db.try_exists().map_err(io_error)? {
        if has_wal {
            return Err(error(ErrorCode::Busy).with_detail("缺少 WAL 对应的主库"));
        }
        // 仅复制清单到新目录时，不能把旧登记继承到新库。
        return Ok(DataPreflight::Verified(Vec::new()));
    }
    if has_wal && registered.is_none() && !nonempty_sibling(&db, "-shm").map_err(io_error)? {
        return Err(
            error(ErrorCode::Busy).with_detail("未合并的 WAL 缺少共享内存和可用的根目录清单")
        );
    }

    // 只在持有原件的拒写、拒删句柄期间使用私有 WAL 索引，先关闭 SQLite 再释放句柄。
    let main = Source::open(&db)?;
    let log = has_wal.then(|| Source::open(&wal)).transpose()?;
    let mode = if has_wal {
        ReadMode::PrivateWal
    } else {
        ReadMode::Immutable
    };
    let conn = read_only_connection(&db, mode).map_err(database)?;
    let version = match schema_version(&conn) {
        Ok(version) => version,
        // 不足 SQLite 标头大小且无 SQLite 魔数和伴随文件的普通文件，保留原故障日志入口。
        Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(e, _)))
            if e.code == rusqlite::ErrorCode::NotADatabase
                && registered.is_some()
                && !has_wal
                && fs::metadata(&db).map_err(io_error)?.len() < 100
                && !fs::read(&db)
                    .map_err(io_error)?
                    .starts_with(b"SQLite format 3\0")
                && !sibling(&db, "-shm").try_exists().map_err(io_error)?
                && !wal.try_exists().map_err(io_error)?
                && !sibling(&db, "-journal").try_exists().map_err(io_error)? =>
        {
            return Ok(DataPreflight::Verified(Vec::new()));
        }
        Err(e) => return Err(database(e)),
    };
    let entries = match registered_roots(&conn, probe, registered.unwrap_or_default()) {
        Ok(entries) => entries,
        Err(e) => return Ok(database_fault(version, e)),
    };
    check_registered_roots(data, &entries, probe)?;
    // 清单中的卷号和相对路径即使匹配，也不能取代主库的历史挂载点。
    if !entries.is_empty() {
        let volumes = roots::list_volumes(&conn).map_err(database)?;
        for entry in &entries {
            if let Some(mount) = volumes
                .iter()
                .find(|v| v.info.serial == entry.volume_serial)
                .and_then(|v| v.info.last_mount.as_deref())
            {
                let path = benzi_platform::volume_path(Path::new(mount), &entry.rel_path)
                    .map_err(platform)?;
                check_root(data, &path, None)?;
            }
        }
    }
    drop(conn);
    check_databases(data)?;
    main.verify()?;
    if let Some(log) = &log {
        log.verify()?;
    }
    if nonempty_sibling(&db, "-wal").map_err(io_error)? != has_wal
        || nonempty_sibling(&db, "-journal").map_err(io_error)?
    {
        return Err(error(ErrorCode::Busy).with_detail("核验期间 WAL 或回滚日志发生变化"));
    }
    Ok(DataPreflight::Verified(entries))
}

struct Source<'a> {
    path: &'a Path,
    file: File,
    initial: fs::Metadata,
}

impl<'a> Source<'a> {
    fn open(path: &'a Path) -> Result<Self, IpcError> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1); // FILE_SHARE_READ
        }
        let file = options.open(path).map_err(|e| {
            if e.raw_os_error() == Some(32) {
                error(ErrorCode::Busy).with_detail("核验时主库或 WAL 正在使用")
            } else {
                io_error(e)
            }
        })?;
        let initial = file.metadata().map_err(io_error)?;
        Ok(Self {
            path,
            file,
            initial,
        })
    }

    fn verify(&self) -> Result<(), IpcError> {
        let current = fs::symlink_metadata(self.path).map_err(io_error)?;
        let held = self.file.metadata().map_err(io_error)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if current.dev() != held.dev() || current.ino() != held.ino() {
                return Err(error(ErrorCode::Busy));
            }
        }
        for metadata in [current, held] {
            if metadata.len() != self.initial.len()
                || metadata.modified().map_err(io_error)?
                    != self.initial.modified().map_err(io_error)?
            {
                return Err(error(ErrorCode::Busy).with_detail("核验期间主库或 WAL 发生变化"));
            }
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
#[test]
fn held_source_cannot_be_overwritten_or_renamed_during_inspection() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("source");
    fs::write(&path, b"synthetic").unwrap();
    let held = Source::open(&path).unwrap();
    assert!(OpenOptions::new().write(true).open(&path).is_err());
    assert!(fs::rename(&path, tmp.path().join("other")).is_err());
    held.verify().unwrap();
    drop(held);
    assert_eq!(fs::read(&path).unwrap(), b"synthetic");
}
