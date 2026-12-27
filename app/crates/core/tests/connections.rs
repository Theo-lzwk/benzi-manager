use benzi_core::{
    db::{
        repo::{
            thumbs::{self, Cover, CoverFailure, NewCover, OrphansRemoved},
            EditionId,
        },
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
};
use rusqlite::Connection;
use std::{
    fs,
    sync::{mpsc, Arc, Barrier},
    thread,
    time::Duration,
};
use tempfile::tempdir;

#[test]
fn concurrent_writes_commit_and_survive_drop() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let start = Arc::new(Barrier::new(8));
    let workers: Vec<_> = (0..8)
        .map(|worker| {
            let (db, start) = (Arc::clone(&db), Arc::clone(&start));
            thread::spawn(move || {
                start.wait();
                for record in 0..25 {
                    db.write(move |tx| {
                        tx.execute(
                            "INSERT INTO meta(key,value) VALUES (?1,?2)",
                            (format!("synthetic-{worker}-{record}"), record.to_string()),
                        )?;
                        Ok(())
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    drop(db);
    let reopened = LibraryDb::open(dir.path()).unwrap();
    let count: i64 = reopened
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM meta WHERE key LIKE 'synthetic-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 200);
}

#[test]
fn readers_see_a_committed_snapshot_without_waiting_for_writer() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let (in_write, written) = mpsc::channel();
    let (release, commit) = mpsc::channel();
    let writer_db = Arc::clone(&db);
    let writer = thread::spawn(move || {
        writer_db.write(move |tx| {
            tx.execute(
                "INSERT INTO meta(key,value) VALUES ('fixture-uncommitted','yes')",
                [],
            )?;
            in_write.send(()).unwrap();
            commit.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(())
        })
    });
    written.recv_timeout(Duration::from_secs(5)).unwrap();

    let (sent, report) = mpsc::channel();
    let reader_db = Arc::clone(&db);
    let reader = thread::spawn(move || {
        sent.send(reader_db.read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM meta WHERE key='fixture-uncommitted'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        }))
        .unwrap();
    });
    let snapshot = report.recv_timeout(Duration::from_secs(3));
    release.send(()).unwrap();
    writer.join().unwrap().unwrap();
    reader.join().unwrap();
    assert_eq!(snapshot.unwrap().unwrap(), 0);

    let count: i64 = db
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM meta WHERE key='fixture-uncommitted'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn failed_reader_releases_snapshot_before_pool_reuse() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let error = db
        .read(|conn| {
            conn.execute_batch("BEGIN; SELECT count(*) FROM meta;")?;
            Err::<(), _>(DbError::NotFound)
        })
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::NotFound);
    db.write(|tx| {
        tx.execute(
            "INSERT INTO meta(key,value) VALUES ('synthetic-new','1')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    for _ in 0..4 {
        db.read(|conn| {
            assert!(conn.is_autocommit());
            let count: usize = conn.query_row(
                "SELECT count(*) FROM meta WHERE key='synthetic-new'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(count, 1);
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn four_read_connections_can_be_used_simultaneously() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let (entered, report) = mpsc::channel();
    let mut releases = Vec::new();
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let (db, entered) = (Arc::clone(&db), entered.clone());
            let (release, held) = mpsc::channel::<()>();
            releases.push(release);
            thread::spawn(move || {
                db.read(|_| {
                    entered.send(()).unwrap();
                    let _ = held.recv_timeout(Duration::from_secs(10));
                    Ok(())
                })
            })
        })
        .collect();
    let concurrent = (0..4).all(|_| report.recv_timeout(Duration::from_secs(3)).is_ok());
    drop(releases);
    for worker in workers {
        worker.join().unwrap().unwrap();
    }
    assert!(concurrent);
}

#[test]
fn failed_write_rolls_back_and_panicked_writer_reports_error() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let error = db
        .write(|tx| {
            tx.execute(
                "INSERT INTO meta(key,value) VALUES ('fixture-error','yes')",
                [],
            )?;
            Err::<(), _>(DbError::InvalidArgument("synthetic"))
        })
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidArgument);
    let error = db
        .write::<()>(|tx| {
            tx.execute(
                "INSERT INTO meta(key,value) VALUES ('fixture-panic','yes')",
                [],
            )?;
            panic!("synthetic failure")
        })
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Database);
    assert_eq!(
        db.write(|_| Ok(())).unwrap_err().code(),
        ErrorCode::Database
    );
    let count: i64 = db
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM meta WHERE key LIKE 'fixture-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn batch_helper_limits_transaction_size_and_preserves_committed_batches() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let error = db
        .write_batches(0..2_001, |tx, batch| {
            assert!(batch.len() <= 1_000);
            tx.execute(
                "INSERT INTO meta(key,value) VALUES (?1,?2)",
                (
                    format!("synthetic-batch-{}", batch[0]),
                    batch.len().to_string(),
                ),
            )?;
            if batch[0] == 2_000 {
                return Err(DbError::InvalidArgument("synthetic"));
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidArgument);
    let count: i64 = db
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM meta WHERE key LIKE 'synthetic-batch-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(count, 2);
}

fn cover(id: i64, rev: &str, bytes: &[u8]) -> NewCover {
    NewCover {
        edition_id: EditionId(id),
        cover: Cover {
            rev: rev.into(),
            bytes: bytes.into(),
        },
        page_index: 0,
        width: 32,
        height: 24,
        created_at: 1,
    }
}

const REV1: &str = "0123456789abcdef";
const REV2: &str = "fedcba9876543210";

#[test]
fn direct_open_rejects_hardlinks_before_creation_or_quarantine() {
    for name in ["library.db", "thumbs.db"] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let tmp = tempdir().unwrap();
            let data = tmp.path().join("data");
            let root = tmp.path().join("synthetic-root");
            fs::create_dir(&data).unwrap();
            fs::create_dir(&root).unwrap();
            let protected = root.join("protected");
            fs::write(&protected, b"synthetic").unwrap();
            let file = format!("{name}{suffix}");
            let path = data.join(&file);
            fs::hard_link(&protected, &path).unwrap();
            // 主库缺失时也要拒绝伴随文件。损坏的缓存库则不能进入隔离重建。
            let corrupt_cache = name == "thumbs.db" && !suffix.is_empty();
            if corrupt_cache {
                fs::write(data.join(name), b"corrupt").unwrap();
            }
            let error = if name == "library.db" {
                LibraryDb::open(&data).err()
            } else {
                ThumbsDb::open(&data).err()
            };
            assert_eq!(error.unwrap().code(), ErrorCode::InvalidArgument, "{file}");
            assert_eq!(fs::read(&protected).unwrap(), b"synthetic");
            assert_eq!(fs::read(&path).unwrap(), b"synthetic");
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
            if corrupt_cache {
                assert_eq!(fs::read(data.join(name)).unwrap(), b"corrupt");
            }
            assert_eq!(
                fs::read_dir(&data).unwrap().count(),
                1 + usize::from(corrupt_cache)
            );
        }
    }
}

#[test]
fn closing_with_hardlinks_preserves_wal_and_protected_files() {
    fn exercise<D>(
        name: &str,
        open: impl Fn(&std::path::Path) -> D,
        write: impl Fn(&D) -> Result<(), DbError>,
        read: impl Fn(&D) -> Result<i64, DbError>,
    ) {
        for suffix in ["", "-shm", "-wal", "-journal"] {
            for (try_write, try_read) in [(false, false), (true, false), (true, true)] {
                let tmp = tempdir().unwrap();
                let data = tmp.path().join("data");
                let root = tmp.path().join("synthetic-root");
                fs::create_dir(&root).unwrap();
                let db = open(&data);
                write(&db).unwrap();
                let path = data.join(format!("{name}{suffix}"));
                if suffix == "-journal" {
                    fs::write(&path, b"synthetic").unwrap();
                }
                let protected = root.join("protected");
                fs::hard_link(&path, &protected).unwrap();
                let before = fs::read(&protected).unwrap();
                let assert_unchanged = |step: &str| {
                    let after = fs::read(&protected).unwrap();
                    assert!(
                        before == after,
                        "{name}{suffix} {step} 内容改变，长度 {} → {}",
                        before.len(),
                        after.len()
                    );
                    assert!(before == fs::read(&path).unwrap());
                    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
                };
                if try_write {
                    assert_eq!(write(&db).unwrap_err().code(), ErrorCode::InvalidArgument);
                    assert_unchanged("拒绝写入后");
                }
                if try_read {
                    let result = read(&db);
                    assert_unchanged("读取后");
                    assert_eq!(result.unwrap_err().code(), ErrorCode::InvalidArgument);
                }
                drop(db);
                assert_unchanged("关闭后");
                assert!(data.join(format!("{name}-wal")).exists());
                assert!(data.join(format!("{name}-shm")).exists());
                // 模拟用户解除合成链接。仅删除受保护侧的测试别名，数据侧保留待恢复 WAL。
                fs::remove_file(protected).unwrap();
                if suffix == "-journal" {
                    fs::remove_file(path).unwrap();
                }
                let reopened = open(&data);
                assert_eq!(read(&reopened).unwrap(), 1);
                write(&reopened).unwrap();
                drop(reopened);
                assert!(!data.join(format!("{name}-wal")).exists());
                assert!(!data.join(format!("{name}-shm")).exists());
                assert_eq!(read(&open(&data)).unwrap(), 2);
            }
        }
    }

    fn insert(tx: &rusqlite::Transaction<'_>) -> Result<(), DbError> {
        tx.execute_batch("CREATE TABLE IF NOT EXISTS z(n); INSERT INTO z VALUES(1)")?;
        Ok(())
    }
    fn count(c: &Connection) -> Result<i64, DbError> {
        Ok(c.query_row("SELECT count(*) FROM z", [], |r| r.get(0))?)
    }
    exercise(
        "library.db",
        |p| LibraryDb::open(p).unwrap(),
        |db| db.write(insert),
        |db| db.read(count),
    );
    exercise(
        "thumbs.db",
        |p| ThumbsDb::open(p).unwrap(),
        |db| db.write(insert),
        |db| db.read(count),
    );
}

#[test]
fn writer_rechecks_links_after_open() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    let db = LibraryDb::open(&data).unwrap();
    let protected = tmp.path().join("protected");
    let journal = data.join("library.db-journal");
    fs::write(&protected, b"synthetic").unwrap();
    fs::hard_link(&protected, &journal).unwrap();
    let error = db.write::<()>(|_| panic!("不应启动写事务")).unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidArgument);
    assert_eq!(fs::read(&protected).unwrap(), b"synthetic");
    fs::remove_file(journal).unwrap();
    db.write(|_| Ok(())).unwrap();
}

#[test]
fn library_rejects_directories_at_database_paths_before_opening() {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let dir = tempdir().unwrap();
        let path = dir.path().join(format!("library.db{suffix}"));
        fs::create_dir(&path).unwrap();
        assert_eq!(
            LibraryDb::open(dir.path()).err().unwrap().code(),
            ErrorCode::InvalidArgument
        );
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[test]
fn thumbs_open_preserves_directories_at_database_paths() {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let dir = tempdir().unwrap();
        let path = dir.path().join(format!("thumbs.db{suffix}"));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("marker"), b"synthetic").unwrap();
        if !suffix.is_empty() {
            fs::write(dir.path().join("thumbs.db"), b"synthetic garbage").unwrap();
        }
        assert!(ThumbsDb::open(dir.path()).is_err());
        assert_eq!(fs::read(path.join("marker")).unwrap(), b"synthetic");
    }
}

#[test]
fn thumbs_with_missing_cache_table_are_rebuilt() {
    let dir = tempdir().unwrap();
    drop(ThumbsDb::open(dir.path()).unwrap());
    let conn = Connection::open(dir.path().join("thumbs.db")).unwrap();
    conn.execute("DROP TABLE cover_failures", []).unwrap();
    drop(conn);
    let db = ThumbsDb::open(dir.path()).unwrap();
    db.write(|tx| thumbs::put(tx, &cover(1, REV1, &[1])))
        .unwrap();
    assert_eq!(
        db.read(|conn| thumbs::get_rev(conn, EditionId(1)))
            .unwrap()
            .as_deref(),
        Some(REV1)
    );
}

#[test]
fn busy_thumbs_keep_the_existing_cache() {
    let dir = tempdir().unwrap();
    let db = ThumbsDb::open(dir.path()).unwrap();
    db.write(|tx| thumbs::put(tx, &cover(1, REV1, &[1])))
        .unwrap();
    drop(db);
    let mut locker = Connection::open(dir.path().join("thumbs.db")).unwrap();
    let lock = locker
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    assert_eq!(
        ThumbsDb::open(dir.path()).err().unwrap().code(),
        ErrorCode::Busy
    );
    drop(lock);
    drop(locker);
    let reopened = ThumbsDb::open(dir.path()).unwrap();
    assert_eq!(
        reopened
            .read(|conn| thumbs::get_rev(conn, EditionId(1)))
            .unwrap()
            .as_deref(),
        Some(REV1)
    );
    assert!(!fs::read_dir(dir.path()).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("thumbs.db.broken-")));
}

#[test]
fn garbage_thumbs_are_archived_and_cover_store_is_usable() {
    let dir = tempdir().unwrap();
    let original = b"synthetic garbage, not an SQLite database";
    fs::write(dir.path().join("thumbs.db"), original).unwrap();
    let db = ThumbsDb::open(dir.path()).unwrap();
    let archives: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|item| item.unwrap())
        .filter(|item| {
            item.file_name()
                .to_str()
                .unwrap()
                .starts_with("thumbs.db.broken-")
        })
        .collect();
    assert_eq!(archives.len(), 1);
    assert_eq!(fs::read(archives[0].path()).unwrap(), original);
    assert!(!dir.path().join("backups").exists());

    let edition = EditionId(1);
    db.write(|tx| thumbs::put(tx, &cover(1, REV1, &[1, 2, 3])))
        .unwrap();
    assert_eq!(
        db.read(|c| thumbs::get(c, edition)).unwrap().unwrap().bytes,
        [1, 2, 3]
    );
    db.write(|tx| thumbs::put(tx, &cover(1, REV2, &[4, 5])))
        .unwrap();
    assert_eq!(
        db.read(|c| thumbs::get_rev(c, edition)).unwrap().as_deref(),
        Some(REV2)
    );
    assert_eq!(
        db.read(|c| thumbs::get(c, edition)).unwrap().unwrap().bytes,
        [4, 5]
    );
    assert!(db.write(move |tx| thumbs::delete(tx, edition)).unwrap());
    assert!(db.read(|c| thumbs::get(c, edition)).unwrap().is_none());
}

#[test]
fn thumbs_rebuild_on_foreign_identity_or_newer_version() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("thumbs.db");
    for (pragma, value) in [("application_id", 99), ("user_version", 99)] {
        drop(ThumbsDb::open(dir.path()).unwrap());
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, pragma, value).unwrap();
        drop(conn);
        let rebuilt = ThumbsDb::open(dir.path()).unwrap();
        assert!(rebuilt
            .read(|c| thumbs::get(c, EditionId(1)))
            .unwrap()
            .is_none());
    }
    let count = fs::read_dir(dir.path())
        .unwrap()
        .map(|item| item.unwrap())
        .filter(|item| {
            item.file_name()
                .to_str()
                .unwrap()
                .starts_with("thumbs.db.broken-")
        })
        .count();
    assert_eq!(count, 2);
}

#[test]
fn cover_failures_are_revision_scoped_and_orphans_are_pruned() {
    let dir = tempdir().unwrap();
    let db = ThumbsDb::open(dir.path()).unwrap();
    let live = EditionId(1);
    let obsolete = EditionId(2);
    let failure = CoverFailure {
        edition_id: obsolete,
        rev: REV1.into(),
        code: ErrorCode::CorruptFile,
        failed_at: 3,
    };
    let input = failure.clone();
    db.write(move |tx| {
        thumbs::put(tx, &cover(1, REV1, &[1]))?;
        thumbs::put(tx, &cover(2, REV1, &[2]))?;
        thumbs::record_failure(tx, &input)?;
        thumbs::record_failure(
            tx,
            &CoverFailure {
                failed_at: 4,
                ..input
            },
        )?;
        thumbs::record_failure(
            tx,
            &CoverFailure {
                edition_id: live,
                rev: REV2.into(),
                code: ErrorCode::CorruptFile,
                failed_at: 5,
            },
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        db.read(|c| thumbs::get_failure(c, obsolete, REV1)).unwrap(),
        Some(failure)
    );
    assert!(db
        .read(|c| thumbs::get_failure(c, obsolete, REV2))
        .unwrap()
        .is_none());
    db.write(|tx| thumbs::put(tx, &cover(1, REV2, &[3])))
        .unwrap();
    assert!(db
        .read(|c| thumbs::get_failure(c, live, REV2))
        .unwrap()
        .is_none());
    assert_eq!(
        db.write(move |tx| thumbs::prune_orphans(tx, &[live]))
            .unwrap(),
        OrphansRemoved {
            covers: 1,
            failures: 1
        }
    );
    assert!(db.read(|c| thumbs::get(c, live)).unwrap().is_some());
    assert!(db.read(|c| thumbs::get(c, obsolete)).unwrap().is_none());
    assert!(db
        .read(|c| thumbs::get_failure(c, obsolete, REV1))
        .unwrap()
        .is_none());
}
