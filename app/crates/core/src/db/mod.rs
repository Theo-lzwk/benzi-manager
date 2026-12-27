//! 主库与缩略图库的连接管理。

pub mod backup;
pub mod migrate;
pub mod repo;
mod search;

use crate::{error::DbError, online::Dictionary, query::mapped};
use migrate::{timestamp, Kind};
use rusqlite::{config::DbConfig, Connection, OpenFlags, Transaction};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex, RwLock},
    thread::{self, JoinHandle},
    time::Duration,
};
use time::OffsetDateTime;

/// 扫描等批量操作的单事务条数上限。
pub const MAX_BATCH_SIZE: usize = 1_000;
const READERS: usize = 4;

type WriteTask = Box<dyn FnOnce(&mut Connection) + Send>;

struct Database {
    writes: Option<mpsc::Sender<WriteTask>>,
    writer: Option<JoinHandle<()>>,
    dictionary: RwLock<Arc<Dictionary>>,
    readers: Mutex<mpsc::Receiver<Reader>>,
    return_reader: mpsc::Sender<Reader>,
}

struct Reader {
    conn: Connection,
    mappings: Option<mapped::Cache>,
}

struct ReadLease<'a> {
    connection: Option<Reader>,
    destination: &'a mpsc::Sender<Reader>,
}

impl Drop for ReadLease<'_> {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.take() {
            if !connection.conn.is_autocommit() {
                if let Err(error) = connection.conn.execute_batch("ROLLBACK") {
                    log::error!(
                        "归还读连接时回滚失败 code={}",
                        DbError::from(error).code().as_str()
                    );
                }
            }
            let _ = self.destination.send(connection);
        }
    }
}

impl Database {
    fn prepare(data_dir: &Path, kind: Kind) -> Result<Connection, DbError> {
        let mut connection = open_sqlite(&data_dir.join(kind.file_name()), OpenFlags::default())?;
        // 先禁用关闭时的隐式回写，只有重新核验通过的连接才可执行关闭检查点。
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        if let Err(error) = Self::initialize(&mut connection, data_dir, kind) {
            // 版本或结构不兼容时，仍应正常清理 SQLite 新建的空伴随文件再隔离。
            allow_close_checkpoint(&connection)?;
            return Err(error);
        }
        Ok(connection)
    }

    fn initialize(connection: &mut Connection, data_dir: &Path, kind: Kind) -> Result<(), DbError> {
        connection.busy_timeout(Duration::from_secs(5))?;
        migrate::inspect(connection, kind, kind.migrations())?;
        if kind == Kind::Thumbs {
            let result: String =
                connection.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
            if result != "ok" {
                return Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                    Some(result),
                )));
            }
        }
        let journal: String =
            connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(DbError::Sqlite(rusqlite::Error::InvalidQuery));
        }
        configure(connection)?;
        migrate::apply(connection, data_dir, kind, kind.migrations())?;
        if kind == Kind::Library {
            // 打开主库与恢复备份均核实身份。已初始化的库不得重新分配 UID。
            let valid: bool = connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM local_options WHERE singleton=1
                 AND uid=(SELECT lower(replace(value,'-','')) FROM meta WHERE key='db_uuid'))",
                [],
                |r| r.get(0),
            )?;
            if !valid {
                return Err(DbError::MigrationHistory);
            }
        }
        if kind == Kind::Thumbs {
            // quick_check 只校验 SQLite 结构，缺少业务表或列的缓存也需要重建。
            connection.prepare(
                "SELECT edition_id,rev,page_index,width,height,bytes,created_at FROM covers",
            )?;
            connection.prepare("SELECT edition_id,rev,code,failed_at FROM cover_failures")?;
        }
        Ok(())
    }

    fn start(path: &Path, writer: Connection, name: &str) -> Result<Self, DbError> {
        let (return_reader, readers) = mpsc::channel();
        for _ in 0..READERS {
            let reader = open_sqlite(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            configure(&reader)?;
            reader.pragma_update(None, "query_only", true)?;
            return_reader
                .send(Reader {
                    conn: reader,
                    mappings: None,
                })
                .map_err(|_| DbError::Closed)?;
        }

        let (writes, requests) = mpsc::channel::<WriteTask>();
        let writer = thread::Builder::new().name(name.into()).spawn(move || {
            let mut writer = writer;
            for request in requests {
                request(&mut writer);
            }
            // 即使没有新请求，最后一次写入后也可能有人给主库或伴随文件添加了硬链接。
            if let Err(error) = allow_close_checkpoint(&writer) {
                log::warn!("关闭数据库时保留 WAL code={}", error.code().as_str());
            }
        })?;
        Ok(Self {
            writes: Some(writes),
            writer: Some(writer),
            readers: Mutex::new(readers),
            dictionary: Default::default(),
            return_reader,
        })
    }

    fn write<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
    ) -> Result<R, DbError> {
        self.run_on_writer(move |connection| Self::transaction(connection, f))
    }

    fn transaction<R>(
        connection: &mut Connection,
        f: impl FnOnce(&Transaction<'_>) -> Result<R, DbError>,
    ) -> Result<R, DbError> {
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let value = f(&tx)?;
        tx.commit()?;
        Ok(value)
    }

    fn run_on_writer<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<R, DbError> + Send + 'static,
    ) -> Result<R, DbError> {
        if self
            .writer
            .as_ref()
            .is_some_and(|writer| writer.thread().id() == thread::current().id())
        {
            return Err(DbError::ReentrantWrite);
        }
        let (result, receiver) = mpsc::channel();
        let request = Box::new(move |connection: &mut Connection| {
            // 排队期间也可能新增硬链接，在写线程真正领取请求时复核。
            let _ = result.send(check_connection_files(connection).and_then(|()| f(connection)));
        });
        self.writes
            .as_ref()
            .ok_or(DbError::Closed)?
            .send(request)
            .map_err(|_| DbError::Closed)?;
        receiver.recv().map_err(|_| DbError::Closed)?
    }

    fn read<R>(&self, f: impl FnOnce(&Connection) -> Result<R, DbError>) -> Result<R, DbError> {
        let connection = self
            .readers
            .lock()
            .map_err(|_| DbError::Closed)?
            .recv()
            .map_err(|_| DbError::Closed)?;
        let mut lease = ReadLease {
            connection: Some(connection),
            destination: &self.return_reader,
        };
        let reader = lease.connection.as_mut().ok_or(DbError::Closed)?;
        // SELECT 也可能更新共享内存中的 WAL 读取标记。
        check_connection_files(&reader.conn)?;
        if !reader.conn.is_autocommit() {
            // 上一次归还时回滚失败，不能把旧快照交给新的读者。
            reader.conn.execute_batch("ROLLBACK")?;
        }
        let dictionary = self.dictionary.read().map_err(|_| DbError::Closed)?.clone();
        mapped::with_cache(&reader.conn, &mut reader.mappings, dictionary, f)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // 先释放只读连接，让最后关闭的写连接能回写 WAL。
        if let Ok(readers) = self.readers.get_mut() {
            for connection in readers.try_iter() {
                drop(connection);
            }
        }
        // 关闭发送端后，迭代器会消费完队列再退出。
        drop(self.writes.take());
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

fn open_sqlite(path: &Path, flags: OpenFlags) -> Result<Connection, DbError> {
    check_database_files(path)?;
    #[cfg(windows)]
    let connection = Connection::open_with_flags_and_vfs(path, flags, "win32-longpath")?;
    #[cfg(not(windows))]
    let connection = Connection::open_with_flags(path, flags)?;
    if flags.contains(OpenFlags::SQLITE_OPEN_READ_ONLY) {
        connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    }
    Ok(connection)
}

fn allow_close_checkpoint(connection: &Connection) -> Result<(), DbError> {
    check_connection_files(connection)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
    Ok(())
}

fn configure(connection: &Connection) -> Result<(), DbError> {
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.execute_batch(
        "PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;
         PRAGMA mmap_size=268435456;
         PRAGMA cache_size=-65536;
         PRAGMA temp_store=MEMORY;",
    )?;
    Ok(())
}

const DATABASE_SUFFIXES: [&str; 4] = ["-wal", "-shm", "-journal", ""];

fn check_connection_files(connection: &Connection) -> Result<(), DbError> {
    match connection.path() {
        Some("") => Ok(()), // 内存或临时数据库
        Some(path) => verify_database_files(Path::new(path), true),
        None => Err(DbError::InvalidArgument("无法确认数据库文件路径")),
    }
}

fn database_path(database: &Path, suffix: &str) -> PathBuf {
    let mut path = database.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

/// SQLite 可能写入或清理伴随文件，哪怕主文件尚未创建。禁止通过别名改写资料库。
pub fn check_database_files(database: &Path) -> Result<(), DbError> {
    verify_database_files(database, false)
}

fn verify_database_files(database: &Path, require_main: bool) -> Result<(), DbError> {
    for suffix in DATABASE_SUFFIXES {
        let path = database_path(database, suffix);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            // 已打开连接若丢失主文件，不能再依据空路径判断可以回写。
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    && !(require_main && suffix.is_empty()) =>
            {
                continue
            }
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file() || !single_link(&path, &metadata)? {
            return Err(DbError::InvalidArgument(
                "数据库及其附属文件须为无其他硬链接的普通文件",
            ));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn single_link(path: &Path, _: &fs::Metadata) -> std::io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_ATTRIBUTE_REPARSE_POINT: u64 = 0x0400;
    // 只查询元数据，保留默认的读、写、删除共享，不能干扰 SQLite 已持有的锁。
    let file = fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let info = winapi_util::file::information(file)?;
    Ok(info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 && info.number_of_links() == 1)
}

#[cfg(unix)]
fn single_link(_: &Path, metadata: &fs::Metadata) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    // 不另开句柄，避免关闭句柄时释放本进程已有的 SQLite 文件锁。
    Ok(metadata.nlink() == 1)
}

#[cfg(not(any(windows, unix)))]
fn single_link(_: &Path, _: &fs::Metadata) -> std::io::Result<bool> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn quarantine_thumbs(data_dir: &Path) -> Result<(), DbError> {
    let instant = OffsetDateTime::now_utc();
    let mut offset = time::Duration::ZERO;
    let original = data_dir.join(Kind::Thumbs.file_name());
    let archive = 'candidate: loop {
        let archive = data_dir.join(format!("thumbs.db.broken-{}", timestamp(instant + offset)));
        // 避开残留的伴随文件，防止改名时覆盖同名文件或链接。
        for suffix in DATABASE_SUFFIXES {
            match fs::symlink_metadata(database_path(&archive, suffix)) {
                Ok(_) => {
                    offset += time::Duration::SECOND;
                    continue 'candidate;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        break archive;
    };

    // WAL 可能含有尚未检查点的缓存数据，保留与原库相同的后缀。
    check_database_files(&original)?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in DATABASE_SUFFIXES {
        let from = database_path(&original, suffix);
        let to = database_path(&archive, suffix);
        match fs::rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(error) if from != original && error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                for (from, to) in moved.into_iter().rev() {
                    if let Err(restore) = fs::rename(to, from) {
                        log::error!(
                            "无法恢复缩略图库文件 code={}",
                            DbError::from(restore).code().as_str()
                        );
                    }
                }
                return Err(error.into());
            }
        }
    }
    Ok(())
}

macro_rules! database_access {
    () => {
        /// 在线程独占的写连接上执行一次事务，提交后返回结果。
        /// 闭包返回错误时回滚。闭包应只通过传入的事务访问本库。
        pub fn write<R: Send + 'static>(
            &self,
            f: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
        ) -> Result<R, DbError> {
            self.0.write(f)
        }

        /// 从连接池借用一个只读连接执行查询。闭包应复用传入的连接。
        pub fn read<R>(
            &self,
            f: impl FnOnce(&Connection) -> Result<R, DbError>,
        ) -> Result<R, DbError> {
            self.0.read(f)
        }

        /// 按最多 1,000 条分批提交，每批一个事务。
        /// 后续批次失败时，此前已提交的批次保留。
        pub fn write_batches<T: Send + 'static, F>(
            &self,
            items: impl IntoIterator<Item = T>,
            write_batch: F,
        ) -> Result<(), DbError>
        where
            F: Fn(&Transaction<'_>, &[T]) -> Result<(), DbError> + Send + Sync + 'static,
        {
            let mut items = items.into_iter();
            let write_batch = std::sync::Arc::new(write_batch);
            loop {
                let batch: Vec<_> = items.by_ref().take(MAX_BATCH_SIZE).collect();
                if batch.is_empty() {
                    return Ok(());
                }
                let write_batch = write_batch.clone();
                self.write(move |tx| write_batch(tx, &batch))?;
            }
        }
    };
}

/// 持久化主库，包含一个写线程和四个读连接。
pub struct LibraryDb(Database, PathBuf);

impl LibraryDb {
    /// 在写连接领取请求后、开启事务前检查是否继续。
    pub(crate) fn write_if<R: Send + 'static>(
        &self,
        can_begin: impl FnOnce(&Connection) -> Result<bool, DbError> + Send + 'static,
        f: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
    ) -> Result<Option<R>, DbError> {
        self.0.run_on_writer(move |connection| {
            if !can_begin(connection)? {
                return Ok(None);
            }
            Database::transaction(connection, f).map(Some)
        })
    }

    /// 从应用配置的数据目录打开或创建主库，并应用内置迁移。
    /// 同一应用共享这个实例来访问主库。
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, DbError> {
        let data_dir = data_dir.as_ref();
        fs::create_dir_all(data_dir)?;
        let data_dir = fs::canonicalize(data_dir)?;
        let writer = Database::prepare(&data_dir, Kind::Library)?;
        if repo::settings::get(&writer)?.library_index_copy {
            crate::index_copy::tracking::configure(&writer, true)?;
        }
        let path = fs::canonicalize(data_dir.join(Kind::Library.file_name()))?;
        let db = Database::start(&path, writer, "benzi-library")?;
        db.run_on_writer(search::backfill)?;
        Ok(Self(db, path))
    }

    /// 与本库的对照表共用已校验的本地词典。切换词典后，下一次搜索重建名字索引。
    pub fn set_search_dictionary(&self, dict: Arc<Dictionary>) {
        *self
            .0
            .dictionary
            .write()
            .unwrap_or_else(|error| error.into_inner()) = dict;
    }

    /// 返回此主库文件的规范化路径。
    pub fn path(&self) -> &Path {
        &self.1
    }

    database_access!();
}

/// 可重建的缩略图库，含独立的写线程和读连接池。
pub struct ThumbsDb(Database);

impl ThumbsDb {
    /// 从应用配置的数据目录打开缓存库，无法打开的已有缓存会归档后重建。
    /// 同一应用共享这个实例来访问缓存库。
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, DbError> {
        let data_dir = data_dir.as_ref();
        fs::create_dir_all(data_dir)?;
        let data_dir = fs::canonicalize(data_dir)?;
        let path = data_dir.join(Kind::Thumbs.file_name());
        let existing = path.try_exists()?;
        let writer = match Database::prepare(&data_dir, Kind::Thumbs) {
            Ok(writer) => writer,
            // 目标文件未通过检查时不能按缓存损坏处理。
            Err(error @ (DbError::InvalidArgument(_) | DbError::Io(_))) => return Err(error),
            Err(error) if existing && error.code() != crate::error::ErrorCode::Busy => {
                log::warn!("缩略图库将归档并重建 code={}", error.code().as_str());
                quarantine_thumbs(&data_dir)?;
                Database::prepare(&data_dir, Kind::Thumbs)?
            }
            Err(error) => return Err(error),
        };
        Database::start(&path, writer, "benzi-thumbs").map(Self)
    }

    database_access!();
}
