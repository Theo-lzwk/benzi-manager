use crate::error::{database, error, io as io_error, platform, with_cause};
use benzi_core::{
    db::{check_database_files, repo::roots, LibraryDb},
    error::{DbError, ErrorCode},
    volumes::VolumeProbe,
};
use benzi_ipc::IpcError;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const ROOTS_FILE: &str = "roots.json";
mod preflight;
pub(crate) use preflight::{inspect_source, ReadSource};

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

pub(crate) fn display_path(path: &Path) -> String {
    let path = path.to_string_lossy();
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        if rest
            .get(..4)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"UNC\"))
        {
            return format!(r"\\{}", &rest[4..]);
        }
        if matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()) {
            return rest.to_owned();
        }
    }
    path.into_owned()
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

/// 宿主控制的目录禁止重解析点，包含还不存在的路径的已有祖先。
pub(crate) fn check_directory(path: &Path) -> Result<(), IpcError> {
    for part in path.ancestors() {
        match fs::symlink_metadata(part) {
            Ok(meta) if !meta.is_dir() || is_link(&meta) => {
                return Err(error(ErrorCode::PathNotAllowed));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_error(e)),
        }
    }
    Ok(())
}

pub(crate) fn identity(path: &Path) -> io::Result<same_file::Handle> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 与 cli 的目录保护一致，仅请求属性，避免对祖先目录要求通用读权限。
        let file = OpenOptions::new()
            .read(true)
            .access_mode(0)
            .custom_flags(0x02000000)
            .open(path)?;
        same_file::Handle::from_file(file)
    }
    #[cfg(not(windows))]
    same_file::Handle::from_path(path)
}

/// 同一目录被映射在其他路径下时，逐级比对卷和文件身份。
pub(crate) fn physical_overlap(left: &Path, right: &Path) -> Result<bool, IpcError> {
    Ok(overlaps(left, right) || physical_within(left, right)? || physical_within(right, left)?)
}

/// 复制单个页面允许写到根的上级目录，不能把双向重叠当作包含关系。
pub(crate) fn physical_within(child: &Path, parent: &Path) -> Result<bool, IpcError> {
    if within(child, parent) {
        return Ok(true);
    }
    if !parent.try_exists().map_err(io_error)? {
        return Ok(false);
    }
    let id = identity(parent).map_err(io_error)?;
    for part in child.ancestors() {
        if part.try_exists().map_err(io_error)? && identity(part).map_err(io_error)? == id {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn listable(path: &Path) -> io::Result<()> {
    fs::read_dir(path)?.next().transpose().map(drop)
}

pub(crate) fn check_file_destination(path: &Path) -> Result<(), IpcError> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_error(e)),
    };
    if is_link(&metadata) || !metadata.is_file() {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    Ok(())
}

pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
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
    check_database_files(path)?;
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(DbError::InvalidArgument("主库文件须为普通文件"));
    }
    let path = path.canonicalize()?;
    if nonempty_sibling(&path, "-journal")? {
        return Err(recovery_needed("主库有未清理的回滚日志"));
    }
    let has_wal = nonempty_sibling(&path, "-wal")?;
    #[cfg(windows)]
    let shm = open_existing_shm(&path)?;
    #[cfg(windows)]
    let has_shm = shm.is_some();
    #[cfg(not(windows))]
    let has_shm = nonempty_sibling(&path, "-shm")?;
    if has_wal && !has_shm {
        return Err(recovery_needed(
            "主库有未合并的 WAL，且缺少只读检查所需的共享内存文件",
        ));
    }
    let mode = if has_shm {
        ReadMode::ExistingShm
    } else {
        ReadMode::Immutable
    };
    let connection = read_only_connection(&path, mode)?;
    Ok(ReadOnlyDb {
        connection,
        #[cfg(windows)]
        _shm: shm,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum ReadMode {
    Immutable,
    ExistingShm,
    PrivateWal,
}

fn read_only_connection(path: &Path, mode: ReadMode) -> Result<Connection, DbError> {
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
    if mode == ReadMode::Immutable {
        uri.push_str("&immutable=1");
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    let connection = if mode == ReadMode::PrivateWal {
        // 上层已持有两个原件的只读共享句柄。关闭 SQLite 文件锁，避免只读连接请求写锁。
        #[cfg(windows)]
        let vfs = "win32-longpath-none";
        #[cfg(not(windows))]
        let vfs = "unix-none";
        Connection::open_with_flags_and_vfs(uri, flags, vfs)?
    } else {
        #[cfg(windows)]
        let conn = Connection::open_with_flags_and_vfs(uri, flags, "win32-longpath")?;
        #[cfg(not(windows))]
        let conn = Connection::open_with_flags(uri, flags)?;
        conn
    };
    connection.set_db_config(
        rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
        true,
    )?;
    if mode == ReadMode::PrivateWal {
        // 首次读库前设置 EXCLUSIVE，使 SQLite 在内存构建独立 WAL 索引，不接触原 SHM。
        let mode: String =
            connection.query_row("PRAGMA locking_mode=EXCLUSIVE", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("exclusive") {
            return Err(recovery_needed("无法启用只读 WAL 内存索引"));
        }
        connection.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA query_only=ON;")?;
    }
    Ok(connection)
}

fn sibling(db: &Path, suffix: &str) -> PathBuf {
    let mut path = db.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}

fn nonempty_sibling(db: &Path, suffix: &str) -> io::Result<bool> {
    match fs::metadata(sibling(db, suffix)) {
        Ok(file) => Ok(file.len() > 0),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn recovery_needed(reason: &'static str) -> DbError {
    io::Error::new(io::ErrorKind::WouldBlock, reason).into()
}

#[cfg(windows)]
fn open_existing_shm(db: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;

    // SQLite 的 Windows VFS 可在以只读方式打开共享内存时创建文件。
    // 持有现有文件的只读句柄并禁止删除，直到 SQLite 连接关闭。
    match OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(sibling(db, "-shm"))
    {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn schema_version(conn: &Connection) -> Result<u32, DbError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

// 只读检查已有根目录的位置，之后才能准备 WebView、锁和可写数据库。
#[derive(Debug)]
pub(crate) enum DataPreflight {
    Verified(Vec<RegisteredRoot>),
    DatabaseFault {
        schema_version: u32,
        error: IpcError,
    },
}

pub(crate) fn check_databases(data: &Path) -> Result<(), IpcError> {
    for name in ["library.db", "thumbs.db"] {
        check_database_files(&data.join(name)).map_err(|e| match e {
            DbError::InvalidArgument(reason) => {
                error(ErrorCode::PathNotAllowed).with_detail(reason)
            }
            other => database(other),
        })?;
    }
    Ok(())
}

pub(crate) fn check_data_dir(
    data: &Path,
    configured_library: Option<&Path>,
    probe: &dyn VolumeProbe,
) -> Result<DataPreflight, IpcError> {
    if let Some(library) = configured_library {
        let intersects = match resolve(library) {
            Ok(path) => physical_overlap(data, &path)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(21) => {
                overlaps(data, &std::path::absolute(library).map_err(io_error)?)
            }
            Err(e) => return Err(io_error(e)),
        };
        if intersects {
            return Err(error(ErrorCode::PathNotAllowed));
        }
    }
    for name in [
        "webview2",
        "backups",
        "backups/manual",
        "libraries",
        "generations",
        crate::partition::OPERATIONS,
        "registration-snapshots",
    ] {
        check_directory(&data.join(name))?;
    }
    let webview = resolve(&data.join("webview2")).map_err(io_error)?;
    if !within(&webview, data) || webview == data {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    check_databases(data)?;
    let manifest = data.join(ROOTS_FILE);
    check_file_destination(&manifest)?;
    let mut registered = None;
    match fs::read(&manifest) {
        Ok(bytes) => {
            let manifest = match serde_json::from_slice(&bytes) {
                Ok(manifest) => manifest,
                Err(e) => {
                    let error = error(ErrorCode::Database)
                        .with_detail(format!("无法解析根目录清单 roots.json：{e}"));
                    return Ok(database_fault(0, error));
                }
            };
            match manifest {
                RootPaths::Versioned {
                    format_version: 1,
                    roots: Some(roots),
                }
                | RootPaths::Registered(roots) => {
                    check_registered_roots(data, &roots, probe)?;
                    registered = Some(roots);
                }
                RootPaths::Versioned {
                    format_version: 1,
                    roots: None,
                } => {}
                RootPaths::Initializing {
                    format_version: 1,
                    initializing: true,
                    ..
                } if !data.join("library.db").try_exists().map_err(io_error)? => {}
                RootPaths::Versioned { .. } | RootPaths::Initializing { .. } => {
                    return Ok(database_fault(
                        0,
                        error(ErrorCode::Database).with_detail("roots.json 版本不支持"),
                    ))
                }
                RootPaths::Legacy(paths) => {
                    for path in &paths {
                        check_root(data, path, Some(path))?;
                    }
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Ok(database_fault(0, io_error(e))),
    }
    // 清单即使语法正确也可能漏项，须与主库和已提交的 WAL 核对。
    match preflight::inspect(data, registered.as_deref(), probe) {
        Err(e) if e.code != benzi_ipc::ErrorCode::PathNotAllowed => Ok(database_fault(0, e)),
        result => result,
    }
}

fn database_fault(schema_version: u32, error: IpcError) -> DataPreflight {
    DataPreflight::DatabaseFault {
        schema_version,
        error,
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct RegisteredRoot {
    pub(crate) path: PathBuf,
    pub(crate) volume_serial: u32,
    pub(crate) rel_path: String,
}

#[derive(Deserialize, Serialize, Eq, PartialEq, Debug)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum RootPaths {
    Initializing {
        #[serde(rename = "formatVersion")]
        format_version: u32,
        initializing: bool,
        roots: [RegisteredRoot; 0],
    },
    Versioned {
        #[serde(rename = "formatVersion")]
        format_version: u32,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        roots: Option<Vec<RegisteredRoot>>,
    },
    Registered(Vec<RegisteredRoot>),
    Legacy(Vec<PathBuf>),
}

fn manifest_root_error(error: IpcError, path: &Path) -> IpcError {
    error.with_detail(format!(
        "roots.json 里有无法识别的根目录记录：{}",
        path.display()
    ))
}

pub(crate) fn check_root(
    data: &Path,
    root: &Path,
    manifest_path: Option<&Path>,
) -> Result<(), IpcError> {
    let with_manifest_detail = |error| match manifest_path {
        Some(path) => manifest_root_error(error, path),
        None => error,
    };
    if !root.is_absolute() {
        return Err(with_manifest_detail(error(ErrorCode::PathNotAllowed)));
    }
    if overlaps(data, root) {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    match resolve(root) {
        Ok(path) if physical_overlap(data, &path)? => Err(error(ErrorCode::PathNotAllowed)),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(21) => Ok(()),
        Err(e) => Err(with_manifest_detail(io_error(e))),
    }
}

pub(crate) fn check_registered_roots(
    data: &Path,
    roots: &[RegisteredRoot],
    probe: &dyn VolumeProbe,
) -> Result<(), IpcError> {
    if roots.is_empty() {
        return Ok(());
    }
    let mounted = probe.mounted_volumes().map_err(platform)?;
    for root in roots {
        check_root(data, &root.path, Some(&root.path))?;
        // 即使原卷不在线，也须检查相对路径语法。
        benzi_platform::volume_path(&root.path, &root.rel_path)
            .map_err(|e| manifest_root_error(platform(e), &root.path))?;
        for volume in mounted
            .volumes
            .iter()
            .filter(|v| v.serial == root.volume_serial)
        {
            let current = benzi_platform::volume_path(&volume.mount, &root.rel_path)
                .map_err(|e| manifest_root_error(platform(e), &root.path))?;
            if current != root.path {
                check_root(data, &current, Some(&root.path))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn registered_roots(
    conn: &Connection,
    probe: &dyn VolumeProbe,
    known: &[RegisteredRoot],
) -> Result<Vec<RegisteredRoot>, IpcError> {
    let locations = roots::list_locations(conn).map_err(database)?;
    if locations.is_empty() {
        return Ok(vec![]);
    }
    let volumes = roots::list_volumes(conn).map_err(database)?;
    let mut mounted = None;
    let mut paths = Vec::with_capacity(locations.len());
    for (_, volume, rel) in locations {
        let volume = volumes
            .iter()
            .find(|v| v.id == volume)
            .ok_or_else(|| error(ErrorCode::Database).with_detail("根目录缺少对应的卷"))?;
        if let Some(root) = known
            .iter()
            .find(|root| root.volume_serial == volume.info.serial && root.rel_path == rel)
        {
            paths.push(RegisteredRoot {
                path: root.path.clone(),
                volume_serial: root.volume_serial,
                rel_path: rel,
            });
            continue;
        }
        // 旧清单和缺失清单只能从数据库及当前挂载点恢复登记路径。
        let mounted = match &mut mounted {
            Some(mounted) => mounted,
            slot @ None => slot.insert(probe.mounted_volumes().map_err(platform)?),
        };
        let mount = mounted
            .volumes
            .iter()
            .find(|v| v.serial == volume.info.serial);
        let path = if let Some(mount) = mount {
            let root = benzi_platform::volume_path(&mount.mount, &rel).map_err(platform)?;
            resolve(&root).map_err(io_error)?
        } else {
            let last_mount = volume.info.last_mount.as_deref().ok_or_else(|| {
                error(ErrorCode::LibraryOffline).with_detail("无法确定离线根目录上次的路径")
            })?;
            benzi_platform::volume_path(Path::new(last_mount), &rel).map_err(platform)?
        };
        paths.push(RegisteredRoot {
            path,
            volume_serial: volume.info.serial,
            rel_path: rel,
        });
    }
    Ok(paths)
}

// 先使旧清单失效。若提交后未能替换清单，下次启动走只读预检。
fn invalidate_roots_file(data: &Path) -> Result<(), IpcError> {
    // 即使根事务中断，旧版也必须在写回 WAL 或创建平行主库之前停下。
    crate::registry::write(
        &data.join(ROOTS_FILE),
        &RootPaths::Versioned {
            format_version: 1,
            roots: None,
        },
    )
}

pub(crate) fn write_roots_file(data: &Path, paths: &[RegisteredRoot]) -> Result<(), IpcError> {
    let destination = data.join(ROOTS_FILE);
    check_file_destination(&destination)?;
    let mut json = serde_json::to_vec(&RootPaths::Versioned {
        format_version: 1,
        roots: Some(paths.to_vec()),
    })
    .map_err(|e| with_cause(ErrorCode::Io, &e))?;
    json.push(b'\n');
    if fs::read(&destination).is_ok_and(|current| current == json) {
        return Ok(());
    }
    let mut file = tempfile::NamedTempFile::new_in(data).map_err(io_error)?;
    file.write_all(&json).map_err(io_error)?;
    file.as_file().sync_all().map_err(io_error)?;
    file.persist(destination).map_err(|e| io_error(e.error))?;
    Ok(())
}

pub(crate) struct RootsManifest {
    entries: Vec<RegisteredRoot>,
    pending: bool,
    #[cfg(test)]
    pub(crate) write_failures: usize,
}

impl RootsManifest {
    pub(crate) fn backup_roots(&self, data: &Path) -> Result<Vec<u8>, IpcError> {
        let path = data.join(ROOTS_FILE);
        check_file_destination(&path)?;
        let bytes = fs::read(path).map_err(io_error)?;
        if !matches!(serde_json::from_slice::<RootPaths>(&bytes),
            Ok(RootPaths::Versioned { format_version:1,roots:Some(entries) }) if entries == self.entries)
        {
            return Err(error(ErrorCode::Database).with_detail("根目录清单损坏或与登记信息不一致"));
        }
        // 导出包仍使用原有数组格式，版本标记只属于宿主目录。
        serde_json::to_vec(&self.entries).map_err(|e| with_cause(ErrorCode::Io, &e))
    }

    pub(crate) fn copy_roots(
        &self,
        db: &LibraryDb,
        probe: &dyn VolumeProbe,
    ) -> Result<Vec<PathBuf>, IpcError> {
        let (locations, volumes) = db
            .read(|conn| Ok((roots::list_locations(conn)?, roots::list_volumes(conn)?)))
            .map_err(database)?;
        let mounts = probe.mounted_volumes().map_err(platform)?;
        let mut paths: Vec<_> = self.entries.iter().map(|r| r.path.clone()).collect();
        for (_, id, rel) in locations {
            let info = &volumes
                .iter()
                .find(|v| v.id == id)
                .ok_or_else(|| error(ErrorCode::Database))?
                .info;
            if let Some(last) = &info.last_mount {
                paths.push(benzi_platform::volume_path(Path::new(last), &rel).map_err(platform)?);
            }
            for volume in mounts.volumes.iter().filter(|v| v.serial == info.serial) {
                paths.push(benzi_platform::volume_path(&volume.mount, &rel).map_err(platform)?);
            }
        }
        Ok(paths)
    }

    pub(crate) fn new(entries: Vec<RegisteredRoot>) -> Self {
        Self {
            entries,
            pending: true,
            #[cfg(test)]
            write_failures: 0,
        }
    }

    pub(crate) fn invalidate(&mut self, data: &Path) -> Result<(), IpcError> {
        invalidate_roots_file(data)?;
        self.pending = true;
        Ok(())
    }

    /// 数据库事务已完成。即使落盘失败也保留准确的内存清单，供下次备份或根变更重试。
    pub(crate) fn committed(&mut self, entries: Vec<RegisteredRoot>, data: &Path) {
        self.entries = entries;
        if let Err(e) = self.flush(data) {
            log::warn!(
                "根目录清单待同步 code={}",
                crate::error::core_code(e.code).as_str()
            );
        }
    }

    pub(crate) fn try_sync(
        &mut self,
        db: &LibraryDb,
        data: &Path,
        probe: &dyn VolumeProbe,
    ) -> Result<(), IpcError> {
        if !self.pending {
            return Ok(());
        }
        self.entries = db
            .read(|conn| Ok(registered_roots(conn, probe, &self.entries)))
            .map_err(database)??;
        self.flush(data)
    }

    fn flush(&mut self, data: &Path) -> Result<(), IpcError> {
        self.write(data).or_else(|_| self.write(data))?;
        self.pending = false;
        Ok(())
    }

    fn write(&mut self, data: &Path) -> Result<(), IpcError> {
        #[cfg(test)]
        if self.write_failures > 0 {
            self.write_failures -= 1;
            return Err(error(ErrorCode::Io));
        }
        write_roots_file(data, &self.entries)
    }

    #[cfg(test)]
    pub(crate) fn is_pending(&self) -> bool {
        self.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use benzi_core::volumes::PlatformVolumeProbe;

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
    fn display_path_keeps_only_the_display_form_of_windows_prefixes() {
        for (path, display) in [
            (r"\\?\C:\数据", r"C:\数据"),
            (r"\\?\unc\server\share\数据", r"\\server\share\数据"),
            (r"\\?\Volume{guid}\data", r"\\?\Volume{guid}\data"),
            (r"C:\数据", r"C:\数据"),
            ("", ""),
        ] {
            assert_eq!(display_path(Path::new(path)), display);
        }
    }

    #[test]
    fn checks_overlap_before_creating_data() {
        let root = tempfile::tempdir().unwrap();
        let data = resolve(&root.path().join("new-data")).unwrap();
        assert_eq!(
            check_data_dir(&data, Some(root.path()), &PlatformVolumeProbe)
                .unwrap_err()
                .code,
            benzi_ipc::ErrorCode::PathNotAllowed
        );
        assert!(!data.exists());
        assert_eq!(
            check_data_dir(root.path(), Some(&data), &PlatformVolumeProbe)
                .unwrap_err()
                .code,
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
                check_data_dir(&data, None, &PlatformVolumeProbe)
                    .unwrap_err()
                    .code,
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
                    rel_path: relative.clone(),
                    display_name: "合成根目录".into(),
                    enabled: true,
                    added_at: 1,
                },
            )
            .unwrap();
            tx.commit().unwrap();
        }
        let err =
            check_data_dir(&resolve(&wrong_data).unwrap(), None, &PlatformVolumeProbe).unwrap_err();
        assert_eq!(err.code, benzi_ipc::ErrorCode::PathNotAllowed);
        assert!(!wrong_data.join("benzi.lock").exists());
        assert!(!wrong_data.join("library.db-shm").exists());

        let old_mount = if mount == Path::new(r"X:\") {
            Path::new(r"Y:\")
        } else {
            Path::new(r"X:\")
        };
        let old_path = benzi_platform::volume_path(old_mount, &relative).unwrap();
        fs::write(
            wrong_data.join(ROOTS_FILE),
            serde_json::to_vec(&[old_path]).unwrap(),
        )
        .unwrap();
        let err =
            check_data_dir(&resolve(&wrong_data).unwrap(), None, &PlatformVolumeProbe).unwrap_err();
        assert_eq!(err.code, benzi_ipc::ErrorCode::PathNotAllowed);
        assert!(!wrong_data.join("benzi.lock").exists());
        assert!(!wrong_data.join("library.db-shm").exists());
    }

    #[test]
    fn reports_original_invalid_root_from_manifest() {
        use benzi_platform::{MountedVolumes, PlatformError, VolumeInfo};

        struct NoMountedVolumes;
        impl VolumeProbe for NoMountedVolumes {
            fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
                Ok(MountedVolumes {
                    volumes: vec![],
                    skipped: vec![],
                })
            }

            fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
                panic!("预检只应按序列号查询挂载点");
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let data = resolve(dir.path()).unwrap();
        let path = r"\?\F:\合成目录";
        let manifests = [
            serde_json::json!([path]),
            serde_json::json!([{"path": path, "volumeSerial": 1, "relPath": "合成目录"}]),
        ];
        for manifest in manifests {
            fs::write(data.join(ROOTS_FILE), manifest.to_string()).unwrap();
            let err = check_data_dir(&data, None, &NoMountedVolumes).unwrap_err();
            assert_eq!(err.code, benzi_ipc::ErrorCode::PathNotAllowed);
            assert_eq!(
                err.detail.unwrap(),
                format!("roots.json 里有无法识别的根目录记录：{path}")
            );
        }
    }

    #[test]
    fn rejects_overlap_from_legacy_roots_manifest_before_opening_database() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("data");
        fs::create_dir(&data).unwrap();
        let root = root.path().canonicalize().unwrap();
        let data = data.canonicalize().unwrap();
        fs::write(data.join(ROOTS_FILE), serde_json::to_vec(&[root]).unwrap()).unwrap();
        let err = check_data_dir(&data, None, &PlatformVolumeProbe).unwrap_err();
        assert_eq!(err, error(ErrorCode::PathNotAllowed));
        assert!(!data.join("library.db").exists());
        assert!(!data.join("benzi.lock").exists());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_overlap_after_registered_volume_changes_drive_letter() {
        use benzi_platform::{MountedVolume, MountedVolumes, PlatformError, VolumeInfo};

        struct RemountedVolume(MountedVolume);
        impl VolumeProbe for RemountedVolume {
            fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
                Ok(MountedVolumes {
                    volumes: vec![MountedVolume {
                        mount: self.0.mount.clone(),
                        serial: self.0.serial,
                    }],
                    skipped: vec![],
                })
            }

            fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
                panic!("预检只应按序列号查询挂载点");
            }
        }

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let (mount, rel_path) = benzi_platform::split_volume_path(&root).unwrap();
        let old_mount = if mount == Path::new(r"X:\") {
            Path::new(r"Y:\")
        } else {
            Path::new(r"X:\")
        };
        let old_path = benzi_platform::volume_path(old_mount, &rel_path).unwrap();
        let data = root.join("synthetic-data");
        fs::create_dir(&data).unwrap();
        assert!(!overlaps(&data, &old_path));
        write_roots_file(
            &data,
            &[RegisteredRoot {
                path: old_path,
                volume_serial: 12345,
                rel_path,
            }],
        )
        .unwrap();

        let probe = RemountedVolume(MountedVolume {
            mount,
            serial: 12345,
        });
        let err = check_data_dir(&data, None, &probe).unwrap_err();
        assert_eq!(err, error(ErrorCode::PathNotAllowed));
        assert!(!data.join("library.db").exists());
        assert!(!data.join("benzi.lock").exists());
    }
}
