//! 主库与缩略图库的连接管理。

pub mod backup;
pub mod migrate;
pub mod repo;
mod search;

use crate::{error::DbError, online::Dictionary, query::mapped};
use migrate::{timestamp, Kind};
use rusqlite::{Connection, OpenFlags, Transaction};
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
        connection.busy_timeout(Duration::from_secs(5))?;
        migrate::inspect(&connection, kind, kind.migrations())?;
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
        configure(&connection)?;
        migrate::apply(&mut connection, data_dir, kind, kind.migrations())?;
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
        Ok(connection)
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
            let _ = result.send(f(connection));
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

fn open_sqlite(path: &Path, flags: OpenFlags) -> rusqlite::Result<Connection> {
    #[cfg(windows)]
    {
        Connection::open_with_flags_and_vfs(path, flags, "win32-longpath")
    }
    #[cfg(not(windows))]
    {
        Connection::open_with_flags(path, flags)
    }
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

fn check_database_files(data_dir: &Path, kind: Kind) -> Result<(), DbError> {
    for suffix in DATABASE_SUFFIXES {
        let path = data_dir.join(format!("{}{suffix}", kind.file_name()));
        match fs::symlink_metadata(path) {
            Ok(metadata) if !metadata.is_file() => {
                return Err(DbError::InvalidArgument("数据库及其附属文件须为普通文件"));
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

fn quarantine_thumbs(data_dir: &Path) -> Result<(), DbError> {
    let instant = OffsetDateTime::now_utc();
    let mut offset = time::Duration::ZERO;
    let original = data_dir.join(Kind::Thumbs.file_name());
    let archive = loop {
        let archive = data_dir.join(format!("thumbs.db.broken-{}", timestamp(instant + offset)));
        if !archive.try_exists()? {
            break archive;
        }
        offset += time::Duration::SECOND;
    };

    // WAL 可能含有尚未检查点的缓存数据，保留与原库相同的后缀。
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in DATABASE_SUFFIXES {
        let from = data_dir.join(format!("{}{suffix}", Kind::Thumbs.file_name()));
        let mut archive_name = archive.as_os_str().to_os_string();
        archive_name.push(suffix);
        let to = PathBuf::from(archive_name);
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
        check_database_files(&data_dir, Kind::Library)?;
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
        check_database_files(&data_dir, Kind::Thumbs)?;
        let existing = path.try_exists()?;
        let writer = match Database::prepare(&data_dir, Kind::Thumbs) {
            Ok(writer) => writer,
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
