//! 核实主库与已提交 WAL。期间不得创建日志、共享内存或临时副本。
use super::*;

pub(super) fn inspect(
    data: &Path,
    registered: Option<&[RegisteredRoot]>,
    probe: &dyn VolumeProbe,
) -> Result<DataPreflight, IpcError> {
    let db = data.join("library.db");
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

    inspect_source(data, |conn| {
        let version = match schema_version(conn) {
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
                    && !sibling(&db, "-wal").try_exists().map_err(io_error)?
                    && !sibling(&db, "-journal").try_exists().map_err(io_error)? =>
            {
                return Ok(DataPreflight::Verified(Vec::new()));
            }
            Err(e) => return Err(database(e)),
        };
        let entries = match registered_roots(conn, probe, registered.unwrap_or_default()) {
            Ok(entries) => entries,
            Err(e) => return Ok(database_fault(version, e)),
        };
        check_registered_roots(data, &entries, probe)?;
        // 清单中的卷号和相对路径即使匹配，也不能取代主库的历史挂载点。
        if !entries.is_empty() {
            let volumes = roots::list_volumes(conn).map_err(database)?;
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

        // 多库必须在原地登记前确认清单归属，不能自动接管被遗漏的根。
        if registered.is_some_and(|roots| {
            entries.len() != roots.len() || entries.iter().any(|r| !roots.contains(r))
        }) {
            return Ok(database_fault(
                version,
                error(ErrorCode::Database).with_detail("roots.json 与索引登记不一致"),
            ));
        }
        Ok(DataPreflight::Verified(entries))
    })
}

/// 供登记与跨库归属复核共用，不在源目录或系统临时目录重建 SHM。
pub(crate) fn inspect_source<T>(
    data: &Path,
    inspect: impl FnOnce(&Connection) -> Result<T, IpcError>,
) -> Result<T, IpcError> {
    // 保持元组字段顺序，提前返回时也先关连接再释放拒写句柄。
    let opened = ReadSource::library(data)?;
    let result = inspect(&opened.0)?;
    drop(opened.0);
    opened.1.verify()?;
    Ok(result)
}

/// 拒写、拒删句柄由只读连接的持有方保留，关闭连接后才能交还。
pub(crate) struct ReadSource {
    dir: PathBuf,
    main: Source,
    log: Option<Source>,
}

impl ReadSource {
    pub(crate) fn library(data: &Path) -> Result<(Connection, Self), IpcError> {
        Self::open(data, "library.db")
    }

    pub(crate) fn thumbnails(data: &Path) -> Result<Option<(Connection, Self)>, IpcError> {
        check_databases(data)?;
        let db = data.join("thumbs.db");
        if !db.try_exists().map_err(io_error)? {
            for suffix in ["-wal", "-shm", "-journal"] {
                if sibling(&db, suffix).try_exists().map_err(io_error)? {
                    return Err(error(ErrorCode::Busy).with_detail("缺少附带文件对应的缩略图库"));
                }
            }
            return Ok(None);
        }
        Self::open(data, "thumbs.db").map(Some)
    }

    fn open(data: &Path, name: &str) -> Result<(Connection, Self), IpcError> {
        check_databases(data)?;
        let db = data.join(name);
        let main = Source::open(&db)?;
        let has_wal = nonempty_sibling(&db, "-wal").map_err(io_error)?;
        if nonempty_sibling(&db, "-journal").map_err(io_error)? {
            return Err(error(ErrorCode::Busy).with_detail("数据库有未清理的回滚日志"));
        }
        let log = has_wal
            .then(|| Source::open(&sibling(&db, "-wal")))
            .transpose()?;
        let mode = if has_wal {
            ReadMode::PrivateWal
        } else {
            ReadMode::Immutable
        };
        let source = Self {
            dir: data.to_owned(),
            main,
            log,
        };
        let conn = read_only_connection(&db, mode).map_err(database)?;
        Ok((conn, source))
    }

    pub(crate) fn verify(&self) -> Result<(), IpcError> {
        check_databases(&self.dir)?;
        self.main.verify()?;
        if let Some(log) = &self.log {
            log.verify()?;
        }
        if nonempty_sibling(&self.main.path, "-wal").map_err(io_error)? != self.log.is_some()
            || nonempty_sibling(&self.main.path, "-journal").map_err(io_error)?
        {
            return Err(error(ErrorCode::Busy).with_detail("核验期间 WAL 或回滚日志发生变化"));
        }
        Ok(())
    }
}

struct Source {
    path: PathBuf,
    file: File,
    initial: fs::Metadata,
}

impl Source {
    fn open(path: &Path) -> Result<Self, IpcError> {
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
            path: path.to_owned(),
            file,
            initial,
        })
    }

    fn verify(&self) -> Result<(), IpcError> {
        let current = fs::symlink_metadata(&self.path).map_err(io_error)?;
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
