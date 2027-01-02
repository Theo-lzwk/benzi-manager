//! 关键撤权事务、普通写入与旧读快照共用真实连接池。
use benzi_core::{
    db::{repo::remote, LibraryDb},
    error::{DbError, ErrorCode},
};
use rusqlite::{Connection, OpenFlags};
use std::{fs, path::Path, time::Instant};
use tempfile::tempdir;

fn sessions(c: &Connection) -> Result<i64, DbError> {
    Ok(c.query_row("SELECT count(*) FROM remote_sessions", [], |r| r.get(0))?)
}

fn write_session(db: &LibraryDb) {
    db.write(|tx| {
        let mode: i64 = tx.pragma_query_value(None, "synchronous", |r| r.get(0))?;
        assert_eq!(mode, 1);
        remote::create_session(tx, [1; 32], "合成", "test", None, 0)?;
        Ok(())
    })
    .unwrap();
}

fn revoke(db: &LibraryDb) -> Result<(), DbError> {
    db.write_checkpointed(|tx| remote::revoke(tx, None).map(drop))
}

fn assert_checkpoint(db: &LibraryDb, copy: &Path) {
    // 写连接仍开着，单独复制主文件，不带 WAL，确认不是依赖 Drop 时才完成的检查点。
    fs::copy(db.path(), copy).unwrap();
    let conn = Connection::open_with_flags(copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(sessions(&conn).unwrap(), 0);
}

#[test]
fn critical_commit_rolls_back_on_error_and_keeps_normal_writes_unchanged() {
    let temp = tempdir().unwrap();
    let db = LibraryDb::open(temp.path()).unwrap();
    write_session(&db);
    let failed = db.write_checkpointed(|tx| {
        remote::revoke(tx, None)?;
        Err(DbError::NotFound)
    });
    assert_eq!(failed.unwrap_err().code(), ErrorCode::NotFound);
    assert_eq!(db.read(sessions).unwrap(), 1);
    revoke(&db).unwrap();
    assert_checkpoint(&db, &temp.path().join("checkpoint.db"));
    write_session(&db);
    assert_eq!(db.read(sessions).unwrap(), 1);
}

#[test]
fn pinned_reader_keeps_checkpoint_pending_and_empty_retry_finishes_it() {
    let temp = tempdir().unwrap();
    let db = LibraryDb::open(temp.path()).unwrap();
    write_session(&db);
    db.read(|c| {
        let snapshot = c.unchecked_transaction()?;
        assert_eq!(sessions(&snapshot)?, 1);
        let start = Instant::now();
        assert_eq!(revoke(&db).unwrap_err().code(), ErrorCode::Busy);
        eprintln!("旧快照占用时关键事务返回 Busy 耗时 {:?}", start.elapsed());
        assert_eq!(sessions(&snapshot)?, 1);
        assert_eq!(db.read(sessions)?, 0);
        assert_eq!(revoke(&db).unwrap_err().code(), ErrorCode::Busy);
        snapshot.rollback()?;
        Ok(())
    })
    .unwrap();
    revoke(&db).unwrap();
    assert_checkpoint(&db, &temp.path().join("retry.db"));
    write_session(&db);
}
