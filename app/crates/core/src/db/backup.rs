//! 备份只处理调用方已隔离的临时目录。恢复时不使用压缩包中的路径创建文件。
use super::{
    migrate::{self, Kind},
    Database, LibraryDb, ThumbsDb,
};
use crate::error::DbError;
use chrono::{DateTime, Local};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io,
    path::Path,
};

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("备份文件读写失败")]
    Io(#[from] io::Error),
    #[error("备份数据库无效或迁移失败")]
    Database(#[from] DbError),
    #[error("备份清单或偏好格式错误")]
    Json(#[from] serde_json::Error),
    #[error("备份内容不完整、版本不兼容或校验失败")]
    Invalid,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub version: String,
    pub created_at: String,
    pub library_version: i32,
    pub thumbs_version: i32,
    pub contents: Vec<String>,
}

fn current(kind: Kind) -> i32 {
    kind.migrations().last().map_or(0, |m| m.version)
}

/// 为本次发布生成文件名。同秒重复备份向后找空闲秒。
pub fn filename(kind: &str, offset: i64) -> String {
    let stamp = Local::now() + chrono::Duration::seconds(offset);
    format!(
        "benzi-{}-{}-{kind}.bzbak",
        env!("CARGO_PKG_VERSION"),
        stamp.format("%Y%m%d-%H%M%S")
    )
}

fn snapshot(conn: &Connection, path: &Path) -> Result<i32, DbError> {
    File::create_new(path)?;
    migrate::snapshot(conn, path)?;
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// 将在线快照和配套文件写入新建的暂存目录，再流式写入临时包。
pub fn create(
    db: &LibraryDb,
    thumbs: Option<&ThumbsDb>,
    roots: &[u8],
    prefs: &[u8],
    stage: &Path,
    out: &mut File,
) -> Result<(), BackupError> {
    let library_version = db.read(|c| snapshot(c, &stage.join("library.db")))?;
    let mut contents = vec![
        "library.db".to_owned(),
        "roots.json".to_owned(),
        "ui-prefs.json".to_owned(),
    ];
    let thumbs_version = if let Some(cache) = thumbs {
        contents.push("thumbs.db".into());
        cache.read(|c| snapshot(c, &stage.join("thumbs.db")))?
    } else {
        current(Kind::Thumbs)
    };
    fs::write(stage.join("roots.json"), roots)?;
    fs::write(stage.join("ui-prefs.json"), prefs)?;
    let manifest = Manifest {
        version: env!("CARGO_PKG_VERSION").into(),
        created_at: Local::now().to_rfc3339(),
        library_version,
        thumbs_version,
        contents,
    };
    fs::write(stage.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    archive::pack(stage, &manifest.contents, out)?;
    out.sync_all()?;
    Ok(())
}

fn validate(stage: &Path, kind: Kind, version: i32) -> Result<(), DbError> {
    let path = stage.join(kind.file_name());
    let conn = super::open_sqlite(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if migrate::inspect(&conn, kind, kind.migrations())? != version
        || conn.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err(DbError::MigrationHistory);
    }
    drop(conn);
    // 直接走迁移，避免缩略图库打开失败时自动重建而掩盖损坏。
    let connection = Database::prepare(stage, kind)?;
    super::check_connection_files(&connection)?;
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    super::allow_close_checkpoint(&connection)?;
    connection.close().map_err(|(_, e)| DbError::from(e))?;
    Ok(())
}

/// 解包、校验数据库身份和实际版本，在隔离目录内完成迁移。
pub fn prepare(path: &Path, stage: &Path) -> Result<Manifest, BackupError> {
    let names = archive::unpack(path, stage)?;
    let manifest: Manifest = serde_json::from_slice(&fs::read(stage.join("manifest.json"))?)?;
    if manifest.version.trim().is_empty()
        || DateTime::parse_from_rfc3339(&manifest.created_at).is_err()
        || !(1..=current(Kind::Library)).contains(&manifest.library_version)
        || !(1..=current(Kind::Thumbs)).contains(&manifest.thumbs_version)
        || manifest.contents.len() + 1 != names.len()
        || names
            .iter()
            .any(|n| n != "manifest.json" && !manifest.contents.contains(n))
        || ["library.db", "roots.json", "ui-prefs.json"]
            .iter()
            .any(|n| !names.iter().any(|s| s == n))
    {
        return Err(BackupError::Invalid);
    }
    validate(stage, Kind::Library, manifest.library_version)?;
    if stage.join("thumbs.db").exists() {
        validate(stage, Kind::Thumbs, manifest.thumbs_version)?;
    }
    Ok(manifest)
}

mod archive;

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn snapshot_is_consistent_during_writes() {
        let data = tempdir().unwrap();
        let db = LibraryDb::open(data.path()).unwrap();
        db.write(|tx| {
            tx.execute_batch("CREATE TABLE counters(a,b);INSERT INTO counters VALUES(1,1)")?;
            Ok(())
        })
        .unwrap();
        let (started, ready) = std::sync::mpsc::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                db.write(move |tx| {
                    tx.execute("UPDATE counters SET a=2", [])?;
                    started.send(()).unwrap();
                    wait.recv_timeout(std::time::Duration::from_secs(20))
                        .unwrap();
                    tx.execute("UPDATE counters SET b=2", [])?;
                    Ok(())
                })
                .unwrap()
            });
            ready.recv().unwrap();
            let stage = tempdir().unwrap();
            let package = data.path().join("online.bzbak");
            create(
                &db,
                None,
                b"[]",
                br#"{"entries":[]}"#,
                stage.path(),
                &mut File::create(&package).unwrap(),
            )
            .unwrap();
            finish.send(()).unwrap();
            let restored = tempdir().unwrap();
            prepare(&package, restored.path()).unwrap();
            let conn = Connection::open(restored.path().join("library.db")).unwrap();
            assert_eq!(
                conn.query_row("SELECT a,b FROM counters", [], |r| Ok((
                    r.get::<_, i32>(0)?,
                    r.get::<_, i32>(1)?
                )))
                .unwrap(),
                (1, 1)
            );
            assert!(!restored.path().join("thumbs.db").exists());
        });
    }

    #[test]
    fn migrates_old_database_and_rejects_invalid_archives() {
        let data = tempdir().unwrap();
        let dir = data.path();
        let migrations = migrate::library_migrations();
        // v20 是半分制最后一个版本；此处固定旧夹具，避免后续迁移移动测试边界。
        let old = &migrations[..20];
        let mut conn = Connection::open(dir.join("library.db")).unwrap();
        migrate::apply_library(&mut conn, dir, old).unwrap();
        conn.execute("INSERT INTO works(title,title_norm,rating,created_at,updated_at) VALUES('test','test',17,1,1)",[]).unwrap();
        drop(conn);
        fs::write(dir.join("roots.json"), "[]").unwrap();
        fs::write(dir.join("ui-prefs.json"), r#"{"entries":[]}"#).unwrap();
        let contents = vec![
            "library.db".into(),
            "roots.json".into(),
            "ui-prefs.json".into(),
        ];
        let manifest = serde_json::json!({"version":"0.1.0","createdAt":"2026-01-01T00:00:00Z","libraryVersion":old.len(),"thumbsVersion":1,"contents":contents});
        let package = dir.join("old.bzbak");
        let pack = |value: &serde_json::Value| {
            fs::write(dir.join("manifest.json"), value.to_string()).unwrap();
            archive::pack(dir, &contents, &mut File::create(&package).unwrap()).unwrap();
        };
        pack(&manifest);
        let stage = tempdir().unwrap();
        prepare(&package, stage.path()).unwrap();
        let restored = Connection::open(stage.path().join("library.db")).unwrap();
        assert_eq!(
            restored
                .query_row("SELECT rating FROM works", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            9
        );
        assert_eq!(
            restored
                .query_row("PRAGMA user_version", [], |r| r.get::<_, usize>(0))
                .unwrap(),
            migrations.len()
        );
        for key in [
            "libraryVersion",
            "thumbsVersion",
            "createdAt",
            "version",
            "contents",
        ] {
            let mut bad = manifest.clone();
            bad.as_object_mut().unwrap().remove(key);
            pack(&bad);
            assert!(prepare(&package, tempdir().unwrap().path()).is_err());
        }
        for (key, value) in [
            ("libraryVersion", 999),
            ("thumbsVersion", 999),
            ("libraryVersion", 1),
        ] {
            let mut bad = manifest.clone();
            bad[key] = value.into();
            pack(&bad);
            assert!(prepare(&package, tempdir().unwrap().path()).is_err());
        }
        pack(&manifest);
        let mut bytes = fs::read(&package).unwrap();
        let start = bytes.windows(6).position(|s| s == b"SQLite").unwrap();
        bytes[start + 100] ^= 1;
        fs::write(&package, bytes).unwrap();
        assert!(prepare(&package, tempdir().unwrap().path()).is_err());
        fs::write(&package, b"invalid").unwrap();
        assert!(prepare(&package, tempdir().unwrap().path()).is_err());
    }
}
