//! 备份只处理调用方已隔离的临时目录。恢复时不使用压缩包中的路径创建文件。
use super::{
    migrate::{self, Kind},
    registration, Database, LibraryDb, ThumbsDb,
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
mod restore;
pub use restore::{finish_restore, operation_id, package_revision, restore_revision};

/// 在调用方新建的空临时文件上试分配。大小只能来自已验解包结果与本机库的实际占用。
pub fn reserve_space(scratch: &File, bytes: u64) -> io::Result<()> {
    if scratch.metadata()?.len() != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    registration::reserve(scratch, bytes)?;
    scratch.set_len(0)
}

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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub version: String,
    pub created_at: String,
    pub library_version: i32,
    /// 包内原库已持久化的身份。无 UID 的旧库即使暂存迁移后也保持 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_uid: Option<String>,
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

// 只能在隔离副本上调用。白名单不含宿主路径、凭据、联网、共享和源目录写入授权。
// 同时压实数据库，避免旧值残留在空闲页或已删除记录中。
fn sanitize(conn: &Connection) -> Result<(), DbError> {
    super::check_connection_files(conn)?;
    restore::schema(conn, Kind::Library, current(Kind::Library))?;
    restore::validate_refs(conn)?;
    super::partition::reading::validate(conn)?;
    conn.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON;
         BEGIN IMMEDIATE;
         DELETE FROM remote_sessions;
         DELETE FROM reading_receipts;
         UPDATE reading_policy SET authorized='[]' WHERE authorized<>'[]';
         DELETE FROM jobs;
         DELETE FROM local_scopes;
         UPDATE local_batches SET job_id=NULL,state=CASE WHEN state IN ('queued','running','paused','partial') THEN 'cancelled' ELSE state END;
         UPDATE local_items SET state='cancelled' WHERE state='queued';
         UPDATE scan_runs SET status='cancelled' WHERE status='running';
         UPDATE work_online_refs SET extra_json=NULL WHERE extra_json IS NOT NULL;
         INSERT OR REPLACE INTO settings SELECT 'index.restore.'||id,'blocked',0 FROM roots
           WHERE EXISTS(SELECT 1 FROM settings WHERE key IN ('index.pending.'||roots.id,'index.restore.'||roots.id));
         DELETE FROM settings WHERE key NOT IN (
             'scan.threads','scan.watch_quiet_secs','thumbs.threads','thumbs.size','thumbs.quality',
             'folders.heart_ratings','suggest.auto_accept','ads.enabled','ads.qr',
             'online.newTagName','online.contentLimit','log.level'
         ) AND key NOT GLOB 'local.mapping.*' AND key NOT GLOB 'local.renamed.*'
           AND NOT EXISTS (SELECT 1 FROM roots WHERE key='index.restore.'||id);
         DELETE FROM meta WHERE key NOT IN (
             'db_uuid','created_at','created_by_version','search_fold_version','suggest.alias_rev',
             'suggest.dict_version','suggest.cancelled_dict_version'
         );
         INSERT INTO settings VALUES('gloss.source','\"dictionary\"',0);",
    )?;
    let mut config = crate::plugins::Config::default();
    for source in &mut config.sources {
        source.enabled = false;
    }
    let value = serde_json::to_string(&config).map_err(|_| DbError::MigrationHistory)?;
    conn.execute(
        "INSERT INTO settings VALUES('plugins.config',?1,0)",
        [value],
    )?;
    conn.execute_batch("COMMIT; VACUUM;")?;
    super::check_connection_files(conn)?;
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    registration::check_integrity(conn)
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
    let library = super::open_sqlite(
        &stage.join("library.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    let library_uid = registration::identity(&library)?;
    sanitize(&library)?;
    super::allow_close_checkpoint(&library)?;
    library.close().map_err(|(_, e)| DbError::from(e))?;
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
        library_uid: Some(library_uid),
        thumbs_version,
        contents,
    };
    fs::write(stage.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    archive::pack(stage, &manifest.contents, out)?;
    out.sync_all()?;
    Ok(())
}

fn validate(stage: &Path, kind: Kind, version: i32) -> Result<Option<String>, DbError> {
    let path = stage.join(kind.file_name());
    let conn = super::open_sqlite(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if migrate::inspect(&conn, kind, kind.migrations())? != version {
        return Err(DbError::MigrationHistory);
    }
    restore::schema(&conn, kind, version)?;
    let high = if kind == Kind::Library && (12..20).contains(&version) {
        conn.query_row(
            "SELECT coalesce(max(id),0) FROM smart_collections",
            [],
            |r| r.get::<_, i64>(0),
        )?
    } else {
        0
    };
    registration::check_integrity(&conn)?;
    let uid = (kind == Kind::Library && version >= 22)
        .then(|| registration::identity(&conn))
        .transpose()?;
    drop(conn);
    // 直接走迁移，避免缩略图库打开失败时自动重建而掩盖损坏。
    let connection = Database::prepare(stage, kind)?;
    if kind == Kind::Library {
        // 第 20 版为新预设写入迁移时钟。仅固定升级新增的行，原包已有值仍逐字核验。
        if version < 20 {
            connection.execute(
                "UPDATE smart_collections SET created_at=0,updated_at=0 WHERE id>?1",
                [high],
            )?;
        }
        sanitize(&connection)?;
    }
    super::check_connection_files(&connection)?;
    connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
    super::allow_close_checkpoint(&connection)?;
    connection.close().map_err(|(_, e)| DbError::from(e))?;
    Ok(uid)
}

/// 解包、校验数据库身份和实际版本，在隔离目录内完成迁移。
pub fn prepare(path: &Path, stage: &Path) -> Result<Manifest, BackupError> {
    let names = archive::unpack(path, stage)?;
    let mut manifest: Manifest = serde_json::from_slice(&fs::read(stage.join("manifest.json"))?)?;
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
    let uid = validate(stage, Kind::Library, manifest.library_version)?;
    if (manifest.library_uid.is_some() || manifest.library_version >= 23)
        && manifest.library_uid != uid
    {
        return Err(BackupError::Invalid);
    }
    manifest.library_uid = uid;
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
            tx.execute_batch(
                "INSERT INTO works(title,title_norm,created_at,updated_at) VALUES('one','one',1,1)",
            )?;
            Ok(())
        })
        .unwrap();
        let (started, ready) = std::sync::mpsc::channel();
        let (finish, wait) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                db.write(move |tx| {
                    tx.execute("UPDATE works SET created_at=2", [])?;
                    started.send(()).unwrap();
                    wait.recv_timeout(std::time::Duration::from_secs(20))
                        .unwrap();
                    tx.execute("UPDATE works SET updated_at=2", [])?;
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
                conn.query_row("SELECT created_at,updated_at FROM works", [], |r| Ok((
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
        assert_eq!(prepare(&package, stage.path()).unwrap().library_uid, None);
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

    const PRIVATE: &str = "synthetic-private-marker";

    fn insert_private_rows(c: &Connection) {
        c.execute_batch(
            "INSERT INTO remote_sessions(token_hash,device_name,created_at,last_seen_at,expires_at)
                VALUES(zeroblob(32),'synthetic-private-marker',1,2,3);
             INSERT OR REPLACE INTO settings VALUES
                ('remote.enabled','true',1),('remote.password_hash','synthetic-private-marker',1),
                ('unknown.credential','synthetic-private-marker',1),
                ('online.enabled','true',1),('library.index_copy','true',1),
                ('plugins.config','synthetic-private-marker',1),
                ('backup.config','synthetic-private-marker',1);
             INSERT INTO jobs(kind,priority,state,resource,payload,created_at,updated_at)
                VALUES('scan',1,'queued','db','synthetic-private-marker',1,1);
             INSERT OR IGNORE INTO works(id,title,title_norm,created_at,updated_at) VALUES (1,'one','one',1,1);
             INSERT OR REPLACE INTO work_online_refs VALUES(1,'eh','123','synthetic-private-marker',1);
             INSERT INTO meta VALUES('remote.token','synthetic-private-marker');",
        )
        .unwrap();
    }

    fn assert_sanitized(path: &Path) {
        let bytes = fs::read(path).unwrap();
        assert!(!bytes
            .windows(PRIVATE.len())
            .any(|s| s == PRIVATE.as_bytes()));
        let c = Connection::open(path).unwrap();
        assert!(crate::plugins::config(&c)
            .unwrap()
            .sources
            .iter()
            .all(|s| !s.enabled));
        for query in [
            "SELECT count(*) FROM remote_sessions",
            "SELECT count(*) FROM jobs",
            "SELECT count(*) FROM work_online_refs WHERE extra_json IS NOT NULL",
            "SELECT count(*) FROM settings WHERE key NOT IN ('local.mapping.keep','plugins.config','gloss.source')",
        ] {
            assert_eq!(c.query_row(query, [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        }
        assert_eq!(
            c.query_row(
                "SELECT value FROM settings WHERE key='local.mapping.keep'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "keep"
        );
    }

    #[test]
    fn real_historical_packages_bind_stable_content_and_refuse_identity_forgery() {
        for version in [19, 21, 22, 23, 24] {
            let source = tempdir().unwrap();
            let dir = source.path();
            let mut db = Connection::open(dir.join("library.db")).unwrap();
            migrate::apply_library(&mut db, dir, &migrate::library_migrations()[..version])
                .unwrap();
            db.execute("INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'author','合成','合成',1)",[]).unwrap();
            if version >= 24 {
                db.execute_batch("UPDATE reading_targets SET favorite=1,silenced=1,next_prompt=22;
                    UPDATE reading_policy SET mode='curated',authorized=json_array('author');
                    INSERT INTO reading_receipts VALUES('private',1,'session',0,'request','proof','res',0);").unwrap();
            }
            let uid = if version >= 22 {
                Some(registration::identity(&db).unwrap())
            } else {
                None
            };
            drop(db);
            fs::write(dir.join("roots.json"), "[]").unwrap();
            fs::write(dir.join("ui-prefs.json"), r#"{"entries":[]}"#).unwrap();
            let contents = vec![
                "library.db".into(),
                "roots.json".into(),
                "ui-prefs.json".into(),
            ];
            let mut manifest = serde_json::json!({"version":"0.4.4","createdAt":"2026-01-01T00:00:00Z","libraryVersion":version,"thumbsVersion":1,"contents":contents});
            let package = dir.join("old.bzbak");
            let pack = |m: &serde_json::Value| {
                fs::write(dir.join("manifest.json"), m.to_string()).unwrap();
                archive::pack(dir, &contents, &mut File::create(&package).unwrap()).unwrap();
            };
            if version >= 23 {
                pack(&manifest);
                assert!(prepare(&package, tempdir().unwrap().path()).is_err());
                manifest["libraryUid"] = serde_json::json!(uid);
            }
            pack(&manifest);
            let read = || {
                let stage = tempdir().unwrap();
                let prepared = prepare(&package, stage.path()).unwrap();
                assert_eq!(prepared.library_uid, uid);
                let conn = Connection::open(stage.path().join("library.db")).unwrap();
                assert!(!conn.prepare("SELECT 1 FROM reading_receipts UNION ALL SELECT 1 FROM reading_policy WHERE authorized<>'[]'").unwrap().exists([]).unwrap());
                assert_eq!(conn.prepare("SELECT 1 FROM reading_targets WHERE favorite=1 AND silenced=1 AND next_prompt=22").unwrap().exists([]).unwrap(),version>=24);
                let preview = super::super::partition::preview_copy(&conn, &prepared).unwrap();
                let revision = restore_revision(&conn).unwrap();
                (stage, prepared, preview, revision)
            };
            let (_, _, a, _) = read();
            if version < 20 {
                std::thread::sleep(std::time::Duration::from_millis(1050))
            }
            let (stage, m, b, rev) = read();
            assert_eq!(a, b);
            let target = "a".repeat(32);
            let changed = finish_restore(stage.path(), &m, &rev, &target, 2, "{}");
            if let Some(uid) = &uid {
                assert!(changed.is_err());
                assert_eq!(
                    finish_restore(stage.path(), &m, &rev, uid, 2, "{}")
                        .unwrap()
                        .uid,
                    *uid
                );
            } else {
                assert_eq!(changed.unwrap().uid, target)
            }
            manifest["libraryUid"] = target.into();
            pack(&manifest);
            assert!(prepare(&package, tempdir().unwrap().path()).is_err());
            if version >= 23 {
                manifest["libraryUid"] = serde_json::json!(uid);
            } else {
                manifest.as_object_mut().unwrap().remove("libraryUid");
            }
            Connection::open(dir.join("library.db"))
                .unwrap()
                .execute_batch(
                    "CREATE TRIGGER fake AFTER DELETE ON jobs BEGIN DELETE FROM works; END;",
                )
                .unwrap();
            pack(&manifest);
            assert!(prepare(&package, tempdir().unwrap().path()).is_err());
        }
    }

    #[test]
    fn library_package_scrubs_secrets_and_checks_old_and_new_identity() {
        let tmp = tempdir().unwrap();
        let db = LibraryDb::open(tmp.path()).unwrap();
        db.write(|tx| {
            insert_private_rows(tx);
            tx.execute(
                "INSERT INTO settings VALUES('local.mapping.keep','keep',1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let uid = db.read(registration::identity).unwrap();
        let package = tmp.path().join("library.bzbak");
        let stage = tempdir().unwrap();
        let dir = stage.path();
        create(
            &db,
            None,
            b"[]",
            br#"{"entries":[]}"#,
            dir,
            &mut File::create(&package).unwrap(),
        )
        .unwrap();
        assert_sanitized(&dir.join("library.db"));
        assert!(!fs::read(&package)
            .unwrap()
            .windows(PRIVATE.len())
            .any(|s| s == PRIVATE.as_bytes()));
        assert_eq!(
            db.read(|c| Ok(c
                .query_row("SELECT device_name FROM remote_sessions", [], |r| r
                    .get::<_, String>(0))?))
                .unwrap(),
            PRIVATE
        );
        let restored = tempdir().unwrap();
        let mut manifest = prepare(&package, restored.path()).unwrap();
        assert_eq!(manifest.library_uid.as_ref(), Some(&uid));
        assert_sanitized(&restored.path().join("library.db"));
        // 现代包必须有清单 UID，主库仍需二次净化。
        insert_private_rows(&Connection::open(dir.join("library.db")).unwrap());
        let pack = |manifest: &Manifest| {
            fs::write(
                dir.join("manifest.json"),
                serde_json::to_vec(manifest).unwrap(),
            )
            .unwrap();
            archive::pack(
                dir,
                &manifest.contents,
                &mut File::create(&package).unwrap(),
            )
            .unwrap();
        };
        manifest.library_uid = None;
        pack(&manifest);
        assert!(prepare(&package, tempdir().unwrap().path()).is_err());
        manifest.library_uid = Some(uid.clone());
        pack(&manifest);
        let old = tempdir().unwrap();
        let old_manifest = prepare(&package, old.path()).unwrap();
        assert_eq!(old_manifest.library_uid, Some(uid));
        assert_sanitized(&old.path().join("library.db"));
        // 删除会话不能把自增号码复位，避免新设备沿用曾分配的旧编号。
        let conn = Connection::open(old.path().join("library.db")).unwrap();
        let next: i64 = conn.query_row(
            "INSERT INTO remote_sessions(token_hash,device_name,created_at,last_seen_at,expires_at)
             VALUES(randomblob(32),'new',1,2,3) RETURNING id",[],|r|r.get(0)).unwrap();
        assert!(next > 2);
        manifest.library_uid = Some("0".repeat(32));
        pack(&manifest);
        assert!(matches!(
            prepare(&package, tempdir().unwrap().path()),
            Err(BackupError::Invalid)
        ));
    }
}
