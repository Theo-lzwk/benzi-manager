use crate::error::{database, error, io as io_error, platform};
use benzi_core::{
    db::repo::roots,
    error::{DbError, ErrorCode},
};
use benzi_ipc::IpcError;
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

// 规范化已有前缀，保留尚待创建的每段目录。
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut cursor = path.as_path();
    let mut tail = Vec::new();
    loop {
        match cursor.canonicalize() {
            Ok(mut resolved) => {
                resolved.extend(tail.into_iter().rev());
                return Ok(resolved);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = cursor.file_name().ok_or(e)?;
                tail.push(name);
                cursor = cursor
                    .parent()
                    .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            }
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn within(path: &Path, parent: &Path) -> bool {
    #[cfg(windows)]
    {
        let key = |part: std::path::Component<'_>| {
            use std::path::{Component, Prefix};
            if let Component::Prefix(prefix) = part {
                if let Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) = prefix.kind() {
                    return format!("{}:", drive.to_ascii_uppercase() as char);
                }
            }
            part.as_os_str().to_string_lossy().to_uppercase()
        };
        let mut path = path.components();
        parent
            .components()
            .all(|parent| path.next().is_some_and(|child| key(child) == key(parent)))
    }
    #[cfg(not(windows))]
    path.starts_with(parent)
}

pub(crate) fn overlaps(left: &Path, right: &Path) -> bool {
    within(left, right) || within(right, left)
}

pub(crate) fn listable(path: &Path) -> io::Result<()> {
    fs::read_dir(path)?.next().transpose().map(drop)
}

fn check_file_destination(path: &Path) -> Result<(), IpcError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_error(e)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(error(ErrorCode::PathNotAllowed));
        }
    }
    if !metadata.is_file() {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    Ok(())
}

pub(crate) fn lock(data: &Path) -> Result<File, IpcError> {
    let path = data.join("benzi.lock");
    check_file_destination(&path)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ，不允许其他实例以写方式打开。
    }
    let lock = options.open(path).map_err(|e| {
        if e.raw_os_error() == Some(32) {
            error(ErrorCode::Busy).with_detail("另一个实例正在使用此数据目录")
        } else {
            io_error(e)
        }
    })?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => {
            error(ErrorCode::Busy).with_detail("另一个实例正在使用此数据目录")
        }
        std::fs::TryLockError::Error(e) => io_error(e),
    })?;
    Ok(lock)
}

pub(crate) struct ReadOnlyDb {
    connection: Connection,
    #[cfg(windows)]
    _shm: Option<File>,
}

impl std::ops::Deref for ReadOnlyDb {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

pub(crate) fn read_existing_db(path: &Path) -> Result<ReadOnlyDb, DbError> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(DbError::InvalidArgument("主库文件须为普通文件"));
    }
    let path = path.canonicalize()?;
    #[cfg(windows)]
    let shm = open_existing_shm(&path)?;
    let path = path
        .to_str()
        .ok_or(DbError::InvalidArgument("主库路径须为有效的 Unicode"))?;
    // URI 同时约束主库和 WAL 共享内存为只读。转义路径，保留原有的路径分隔符和 Windows 扩展前缀。
    let mut uri = String::from("file:");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            uri.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            uri.push('%');
            uri.push(char::from(HEX[usize::from(byte >> 4)]));
            uri.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    uri.push_str("?mode=ro&readonly_shm=1");
    #[cfg(windows)]
    if shm.is_none() {
        uri.push_str("&immutable=1");
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    #[cfg(windows)]
    let connection = Connection::open_with_flags_and_vfs(uri, flags, "win32-longpath")?;
    #[cfg(not(windows))]
    let connection = Connection::open_with_flags(uri, flags)?;
    Ok(ReadOnlyDb {
        connection,
        #[cfg(windows)]
        _shm: shm,
    })
}

#[cfg(windows)]
fn open_existing_shm(db: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;

    let sibling = |suffix: &str| {
        let mut path = db.as_os_str().to_os_string();
        path.push(suffix);
        PathBuf::from(path)
    };
    // SQLite 的 Windows VFS 可在以只读方式打开共享内存时创建文件。
    // 持有现有文件的只读句柄并禁止删除，直到 SQLite 连接关闭。
    match OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(sibling("-shm"))
    {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::metadata(sibling("-wal")) {
            Ok(wal) if wal.len() != 0 => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "主库有未合并的 WAL，且缺少只读检查所需的共享内存文件",
            )),
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(None),
        },
        Err(e) => Err(e),
    }
}

pub(crate) fn schema_version(conn: &Connection) -> Result<u32, DbError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

// 只读检查已有根目录的位置，之后才能准备 WebView、锁和可写数据库。
pub(crate) fn check_data_dir(
    data: &Path,
    configured_library: Option<&Path>,
) -> Result<(), IpcError> {
    if let Some(library) = configured_library {
        let library = match resolve(library) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(21) => {
                std::path::absolute(library).map_err(io_error)?
            }
            Err(e) => return Err(io_error(e)),
        };
        if overlaps(data, &library) {
            return Err(error(ErrorCode::PathNotAllowed));
        }
    }
    let webview = resolve(&data.join("webview2")).map_err(io_error)?;
    if !within(&webview, data) || webview == data {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    // 即使主库文件不存在，SQLite 仍可能打开或修改这些文件。
    for name in ["library.db", "thumbs.db"] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            check_file_destination(&data.join(format!("{name}{suffix}")))?;
        }
    }
    let conn = match read_existing_db(&data.join("library.db")) {
        Ok(conn) => conn,
        Err(DbError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {
            return Err(error(ErrorCode::Busy).with_detail(e.to_string()));
        }
        Err(_) => return Ok(()),
    };
    let locations = match roots::list_locations(&conn) {
        Ok(locations) => locations,
        Err(e) if e.code() == ErrorCode::Busy => return Err(database(e)),
        // 新建、损坏或不能迁移的库由主库打开流程报告。
        Err(_) => return Ok(()),
    };
    if locations.is_empty() {
        return Ok(());
    }
    let volumes = roots::list_volumes(&conn).map_err(database)?;
    let mounted = benzi_platform::mounted_volumes().map_err(platform)?;
    for (_, volume, rel) in locations {
        let Some(volume) = volumes.iter().find(|v| v.id == volume) else {
            continue;
        };
        let Some(mount) = mounted
            .volumes
            .iter()
            .find(|v| v.serial == volume.info.serial)
        else {
            continue;
        };
        let root = benzi_platform::volume_path(&mount.mount, &rel).map_err(platform)?;
        if overlaps(data, &resolve(&root).map_err(io_error)?) {
            return Err(error(ErrorCode::PathNotAllowed));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_lock_for_a_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        let first = lock(dir.path()).unwrap();
        assert_eq!(
            lock(dir.path()).unwrap_err().code,
            benzi_ipc::ErrorCode::Busy
        );
        drop(first);
        assert!(lock(dir.path()).is_ok());
    }

    #[test]
    fn checks_overlap_before_creating_data() {
        let root = tempfile::tempdir().unwrap();
        let data = resolve(&root.path().join("new-data")).unwrap();
        assert_eq!(
            check_data_dir(&data, Some(root.path())).unwrap_err().code,
            benzi_ipc::ErrorCode::PathNotAllowed
        );
        assert!(!data.exists());
        assert_eq!(
            check_data_dir(root.path(), Some(&data)).unwrap_err().code,
            benzi_ipc::ErrorCode::PathNotAllowed
        );
    }

    #[test]
    fn preflight_rejects_non_file_database_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let data = resolve(dir.path()).unwrap();
        for name in ["library.db", "thumbs.db", "thumbs.db-wal", "library.db-shm"] {
            let destination = data.join(name);
            fs::create_dir(&destination).unwrap();
            assert_eq!(
                check_data_dir(&data, None).unwrap_err().code,
                benzi_ipc::ErrorCode::PathNotAllowed
            );
            fs::remove_dir(destination).unwrap();
        }
        assert!(!data.join("benzi.lock").exists());
    }

    #[cfg(windows)]
    #[test]
    fn checks_persisted_roots_before_opening_a_relocated_database() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("synthetic-library");
        let wrong_data = root_path.join("synthetic-data");
        fs::create_dir_all(&wrong_data).unwrap();
        let (mount, relative) = benzi_platform::split_volume_path(&root_path).unwrap();
        let volume = benzi_platform::volume_of(&mount).unwrap();
        {
            let mut db = Connection::open(wrong_data.join("library.db")).unwrap();
            db.execute_batch(include_str!(
                "../../crates/core/migrations/library/0001_init.sql"
            ))
            .unwrap();
            let tx = db.transaction().unwrap();
            let id = roots::upsert_volume(
                &tx,
                &roots::VolumeInfo {
                    serial: volume.serial,
                    guid_path: None,
                    label: None,
                    fs_name: None,
                    bus_type: roots::BusType::Unknown,
                    seek_penalty: None,
                    last_mount: Some(mount.to_string_lossy().into_owned()),
                    last_seen_at: 1,
                },
            )
            .unwrap();
            roots::insert(
                &tx,
                &roots::NewRoot {
                    volume_id: id,
                    rel_path: relative,
                    display_name: "合成根目录".into(),
                    enabled: true,
                    added_at: 1,
                },
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let err = check_data_dir(&resolve(&wrong_data).unwrap(), None).unwrap_err();
        assert_eq!(err.code, benzi_ipc::ErrorCode::PathNotAllowed);
        assert!(!wrong_data.join("benzi.lock").exists());
        assert!(!wrong_data.join("library.db-shm").exists());
    }

    #[cfg(windows)]
    #[test]
    fn preflight_refuses_to_create_a_missing_wal_index() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let db = Connection::open(&path).unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
        drop(db);
        fs::write(dir.path().join("library.db-wal"), [0; 32]).unwrap();

        let failure = check_data_dir(&resolve(dir.path()).unwrap(), None).unwrap_err();
        assert_eq!(failure.code, benzi_ipc::ErrorCode::Busy);
        assert!(!dir.path().join("library.db-shm").exists());
        assert!(!dir.path().join("benzi.lock").exists());
    }
}
