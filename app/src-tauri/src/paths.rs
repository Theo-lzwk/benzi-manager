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

pub(crate) fn lock(data: &Path) -> Result<File, IpcError> {
    let path = data.join("benzi.lock");
    if fs::symlink_metadata(&path).is_ok_and(|meta| !meta.is_file()) {
        return Err(error(ErrorCode::PathNotAllowed));
    }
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

pub(crate) fn read_existing_db(path: &Path) -> Result<Connection, DbError> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(DbError::InvalidArgument("主库文件须为普通文件"));
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
    #[cfg(windows)]
    let connection = Connection::open_with_flags_and_vfs(path, flags, "win32-longpath")?;
    #[cfg(not(windows))]
    let connection = Connection::open_with_flags(path, flags)?;
    // 独占只读连接在内存中建立 WAL 索引，避免写入 -shm。
    connection.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    Ok(connection)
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
    let Ok(conn) = read_existing_db(&data.join("library.db")) else {
        return Ok(());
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
}
