//! 将宿主锁定的只读原件接入已有查询。绝不调用可写库的初始化、迁移和后台维护。
use super::*;

impl Reader {
    fn protected(
        conn: Connection,
        guard: impl Send + Sync + 'static,
        kind: Kind,
    ) -> Result<Self, DbError> {
        // 校验失败的异常路径也须先关闭 SQLite 再释放保护。
        let reader = Self {
            conn,
            mappings: None,
            _source: Some(Box::new(guard)),
        };
        let c = &reader.conn;
        if !c.is_readonly("main")?
            || !c.is_autocommit()
            || c.path().and_then(|s| Path::new(s).file_name()) != Some(kind.file_name().as_ref())
        {
            return Err(DbError::WrongApplication);
        }
        c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        check_connection_files(c)?;
        c.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA query_only=ON;")?;
        let migrations = kind.migrations();
        if migrate::inspect(c, kind, migrations)?
            != migrations.last().ok_or(DbError::MigrationOrder)?.version
        {
            return Err(DbError::MigrationHistory);
        }
        match kind {
            Kind::Library => {
                migrate::validate_history(c, migrations)?;
                registration::identity(c)?;
            }
            Kind::Thumbs => {
                c.prepare("SELECT edition_id,rev,page_index,bytes FROM covers")?;
            }
        }
        Ok(reader)
    }
}

impl Database {
    fn without_writer(reader: Option<Reader>) -> Result<Self, DbError> {
        let (tx, rx) = mpsc::channel();
        let return_reader = if let Some(reader) = reader {
            tx.send(reader).map_err(|_| DbError::Closed)?;
            Some(tx)
        } else {
            None
        };
        Ok(Self {
            writes: None,
            writer: None,
            files: None,
            dictionary: Default::default(),
            readers: Mutex::new(rx),
            return_reader,
        })
    }
}

impl LibraryDb {
    /// 借助宿主已核对登记、根目录、WAL 和文件保护的只读连接查询冷库。
    /// guard 须阻止写入与替换，直至连接关闭。只有一个连接，禁止嵌套借用。
    pub fn read_only(conn: Connection, guard: impl Send + Sync + 'static) -> Result<Self, DbError> {
        let reader = Reader::protected(conn, guard, Kind::Library)?;
        let path = fs::canonicalize(reader.conn.path().ok_or(DbError::WrongApplication)?)?;
        Ok(Self(Database::without_writer(Some(reader))?, path))
    }
}

impl ThumbsDb {
    /// 只读已存在的封面缓存，不隔离、不重建。宿主保护与单连接约束同主库。
    pub fn read_only(conn: Connection, guard: impl Send + Sync + 'static) -> Result<Self, DbError> {
        let reader = Reader::protected(conn, guard, Kind::Thumbs)?;
        Ok(Self(Database::without_writer(Some(reader))?))
    }

    /// 仅供宿主核实缓存文件确实不存在时使用，读取立即返回 NotFound。
    pub fn empty_cache() -> Result<Self, DbError> {
        Ok(Self(Database::without_writer(None)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::{thumbs, EditionId};
    use std::collections::BTreeMap;

    fn immutable(path: &Path) -> Connection {
        let uri = format!(
            "file:{}?mode=ro&immutable=1",
            path.to_string_lossy().replace('\\', "/")
        );
        Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .unwrap()
    }

    fn files(path: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fs::read_dir(path)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect()
    }

    #[test]
    fn cold_library_reads_real_jobs_without_writer_and_holds_source_until_close() {
        let dir = tempfile::tempdir().unwrap();
        let db = LibraryDb::open(dir.path()).unwrap();
        let path = dir.path().join("library.db");
        db.write(|tx| {
            tx.execute(
                "INSERT INTO jobs(id,kind,priority,state,resource,created_at,updated_at)
                        VALUES(1,'scan',0,'running','cpu',1,1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let uid = db.read(registration::identity).unwrap();
        drop(db);
        let before = files(dir.path());
        let guard = Arc::new(());
        let weak = Arc::downgrade(&guard);
        let db = LibraryDb::read_only(immutable(&path), guard).unwrap();
        assert!(db.0.writer.is_none() && db.0.writes.is_none());
        assert_eq!(db.path(), fs::canonicalize(&path).unwrap());
        assert_eq!(db.read(registration::identity).unwrap(), uid);
        assert!(db
            .write(|_| -> Result<(), DbError> { panic!("不应执行写闭包") })
            .is_err());
        assert!(db.write_checkpointed(|_| panic!("不应执行检查点")).is_err());
        assert!(db.read(|c| Ok(c.execute("DELETE FROM jobs", [])?)).is_err());
        let status = db
            .read(|c| {
                Ok(c.query_row("SELECT state FROM jobs WHERE id=1", [], |r| {
                    r.get::<_, String>(0)
                })?)
            })
            .unwrap();
        assert_eq!(status, "running");
        assert!(weak.upgrade().is_some());
        drop(db);
        assert!(weak.upgrade().is_none());
        assert!(files(dir.path()) == before);
        LibraryDb::open(dir.path())
            .unwrap()
            .write(|tx| {
                assert_eq!(
                    tx.execute(
                        "UPDATE jobs SET state='cancelled' WHERE state='running'",
                        []
                    )?,
                    1
                );
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn cold_thumbs_reads_actual_cache_and_only_missing_file_uses_empty_handle() {
        let dir = tempfile::tempdir().unwrap();
        let empty = ThumbsDb::empty_cache().unwrap();
        assert!(matches!(empty.read(|_| Ok(())), Err(DbError::NotFound)));
        assert!(empty.write(|_| Ok(())).is_err());
        let db = ThumbsDb::open(dir.path()).unwrap();
        db.write(|tx| {
            thumbs::put(
                tx,
                &thumbs::NewCover {
                    edition_id: EditionId(7),
                    cover: thumbs::Cover {
                        rev: "aaaaaaaaaaaaaaaa".into(),
                        bytes: vec![8, 9],
                    },
                    page_index: 2,
                    width: 1,
                    height: 2,
                    created_at: 3,
                },
            )
        })
        .unwrap();
        drop(db);
        let before = files(dir.path());
        let db = ThumbsDb::read_only(immutable(&dir.path().join("thumbs.db")), ()).unwrap();
        let hit = db
            .read(|c| thumbs::get_for_page(c, EditionId(7), 2))
            .unwrap()
            .unwrap();
        assert_eq!(hit.bytes, vec![8, 9]);
        assert!(db.write(|_| Ok(())).is_err());
        drop(db);
        assert!(files(dir.path()) == before);
    }

    #[test]
    fn reject_writable_wrong_kind_hardlink_and_old_schema_without_repair() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        drop(LibraryDb::open(dir.path()).unwrap());
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "query_only", true).unwrap();
        assert!(LibraryDb::read_only(c, ()).is_err());
        assert!(ThumbsDb::read_only(immutable(&path), ()).is_err());
        let link = dir.path().join("alias");
        fs::hard_link(&path, &link).unwrap();
        assert!(LibraryDb::read_only(immutable(&path), ()).is_err());
        fs::remove_file(link).unwrap();
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        let before = files(dir.path());
        assert!(matches!(
            LibraryDb::read_only(immutable(&path), ()),
            Err(DbError::MigrationHistory)
        ));
        assert!(files(dir.path()) == before);
    }
}
