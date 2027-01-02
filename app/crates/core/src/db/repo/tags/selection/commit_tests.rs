//! 仅用临时库和真实写线程，不替换事务、提交或发布方法。
use super::*;
use crate::db::{backup, repo::tags};
use std::{
    sync::{mpsc, TryLockError},
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn insert(tx: &Transaction<'_>) -> Result<TagId, DbError> {
    tags::get_or_create(tx, TagNamespace::Content, "测试", 1)
}

fn retry(db: &Arc<LibraryDb>) {
    let latest = Arc::new(Dictionary::default());
    db.set_search_dictionary(latest.clone());
    write_selected(db, latest, insert).unwrap();
    assert!(db
        .read(|c| Ok(c
            .prepare("SELECT 1 FROM tags WHERE name='测试'")?
            .exists([])?))
        .unwrap());
}

#[test]
fn publication_waits_for_sqlite_commit_then_observes_the_tag() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let initial = Arc::new(Dictionary::default());
    db.set_search_dictionary(initial.clone());

    // 主库仍走 WAL。在测试连接附加一个临时回滚日志库，写入一行。
    // 其共享读锁允许写事务执行，直到真正 COMMIT 升级排他锁才会挂起。
    let path = dir.path().join("gate.sqlite");
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch(
            "PRAGMA journal_mode=DELETE; CREATE TABLE gate(value INTEGER);
         BEGIN; SELECT * FROM gate;",
        )
        .unwrap();
    let probe = Connection::open(&path).unwrap();
    probe.busy_timeout(Duration::ZERO).unwrap();
    let (started, waiting) = mpsc::channel();
    let (finished, published) = mpsc::channel();
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            write_selected(&db, initial, move |tx| {
                tx.execute("ATTACH DATABASE ? AS extra", [path.to_str().unwrap()])?;
                tx.execute("INSERT INTO extra.gate VALUES(1)", [])?;
                insert(tx)
            })
        });

        // PENDING 会拒绝新读者，证明实际提交已开始，业务 SQL 早已结束。
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            match probe.query_row("SELECT count(*) FROM gate", [], |r| r.get::<_, i64>(0)) {
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::DatabaseBusy =>
                {
                    break
                }
                Ok(0) => {}
                other => panic!("提交前附加库状态异常 {other:?}"),
            }
            assert!(!writer.is_finished() && Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(db.0.dictionary.try_read().is_ok());
        assert!(matches!(
            db.0.dictionary.try_write(),
            Err(TryLockError::WouldBlock)
        ));
        let publisher = scope.spawn(|| {
            started.send(()).unwrap();
            db.set_search_dictionary(Arc::new(Dictionary::default()));
            finished
                .send(db.read(|c| {
                    Ok(c.prepare("SELECT 1 FROM tags WHERE name='测试'")?
                        .exists([])?)
                }))
                .unwrap();
        });
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let pending = published.recv_timeout(Duration::from_millis(50));
        reader.execute_batch("ROLLBACK").unwrap();
        assert!(matches!(pending, Err(mpsc::RecvTimeoutError::Timeout)));
        assert_eq!(writer.join().unwrap().unwrap(), TagId(1));
        assert!(published
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap());
        publisher.join().unwrap();
    });
}

#[test]
fn mutation_cannot_commit_against_a_republished_or_busy_dictionary() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let old = Arc::new(Dictionary::default());
    db.set_search_dictionary(old.clone());
    let before = db.read(backup::restore_revision).unwrap();
    let current = Arc::new(Dictionary::default());
    let library = db.clone();
    let replacement = current.clone();
    let stale = write_selected(&db, old, move |tx| {
        let id = insert(tx)?;
        // 业务 SQL 期间不应持词表锁。换回同样内容也已是另一次发布。
        assert!(library.0.dictionary.try_write().is_ok());
        library.set_search_dictionary(Arc::new(Dictionary::default()));
        library.set_search_dictionary(replacement);
        Ok(id)
    });
    assert!(matches!(stale, Err(DbError::Conflict(_))));
    assert_eq!(before, db.read(backup::restore_revision).unwrap());

    let (done, result) = mpsc::channel();
    thread::scope(|scope| {
        let held = db.0.dictionary.write().unwrap();
        scope.spawn(|| done.send(write_selected(&db, current, insert)).unwrap());
        let failure = result.recv_timeout(Duration::from_secs(3));
        drop(held);
        assert!(matches!(failure, Ok(Err(DbError::Conflict(_)))));
    });
    assert_eq!(before, db.read(backup::restore_revision).unwrap());
    retry(&db);
}

#[test]
fn commit_failure_rolls_back_and_releases_publication_before_retry() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    let expected = Arc::new(Dictionary::default());
    db.set_search_dictionary(expected.clone());
    let before = db.read(backup::restore_revision).unwrap();
    let failed = write_selected(&db, expected, |tx| {
        let id = insert(tx)?;
        // 延迟外键约束让整个业务闭包成功，错误必须来自真正提交。
        tx.execute_batch("PRAGMA defer_foreign_keys=ON")?;
        assert_eq!(
            tx.execute("INSERT INTO work_tags VALUES(1,?,'manual',1,1,1)", [id])?,
            1
        );
        Ok(())
    });
    assert!(matches!(
        failed,
        Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(e, _)))
            if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
    ));
    assert!(db.0.dictionary.try_write().is_ok());
    assert_eq!(before, db.read(backup::restore_revision).unwrap());
    retry(&db);
}
