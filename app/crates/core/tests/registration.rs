//! 旧库登记只用临时数据库，不接触任何真实内容目录。
use benzi_core::db::{
    migrate,
    registration::{self, inspect, snapshot, verify, verify_snapshot},
    LibraryDb,
};
use rusqlite::{Connection, OpenFlags};
use std::{fs, path::Path};
use tempfile::tempdir;

fn seed(dir: &Path, version: usize) -> Connection {
    let mut writer = Connection::open(dir.join("library.db")).unwrap();
    migrate::apply_library(&mut writer, dir, &migrate::library_migrations()[..version]).unwrap();
    writer.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         PRAGMA foreign_keys=ON;
         BEGIN;
         INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,100,1);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'A','A',1),(2,1,'B','B',1);
         INSERT INTO works(id,title,title_norm,rating,rating_source,notes,created_at,updated_at)
           VALUES(1,'Synthetic','synthetic',7,'manual','note',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
           VALUES(1,1,1,'A','A','folder',0,1,2,1,1,1),(2,1,2,'B','B','folder',0,1,2,1,1,1);
         INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count) VALUES(2,1,3,0,1,1,2);
         INSERT INTO progress VALUES(2,1,2,3);
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'content','A','a',1);
         INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(1,1,'manual',1,1);
         INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
           VALUES (1,'content','B','b',1,'title','rejected',1,1);
         COMMIT;").unwrap();
    if version >= 22 {
        writer
            .execute_batch(
                "INSERT INTO local_batches(uid,revision,rules,scope,state,created_at,counts)
          SELECT uid,1,'{}','all','done',1,'{}' FROM local_options",
            )
            .unwrap();
    }
    writer
}

#[test]
fn registration_rejects_late_hardlink_without_checkpoint_on_external_close() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir(&data).unwrap();
    let writer = seed(&data, 21);
    let alias = tmp.path().join("alias");
    fs::hard_link(data.join("library.db"), &alias).unwrap();
    let bytes = fs::read(&alias).unwrap();
    let wal = fs::read(data.join("library.db-wal")).unwrap();
    assert!(!wal.is_empty());
    assert!(matches!(
        snapshot(&writer, &data),
        Err(benzi_core::error::DbError::InvalidArgument(_))
    ));
    writer.close().unwrap();
    assert!(!data.join("registration-snapshots").exists());
    assert!(fs::read(&alias).unwrap() == bytes);
    assert!(fs::read(data.join("library.db-wal")).unwrap() == wal);
    fs::remove_file(alias).unwrap();
    let db = Connection::open(data.join("library.db")).unwrap();
    assert_eq!(inspect(&db).unwrap().counts["works"], 1);
}

#[test]
fn register_21_and_22_with_committed_wal_and_recheck_after_interruption() {
    for version in [21, 22] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let writer = seed(dir, version);
        assert!(fs::metadata(dir.join("library.db-wal")).unwrap().len() > 32);
        writer
            .execute_batch("BEGIN IMMEDIATE; DELETE FROM progress;")
            .unwrap();
        let reader =
            Connection::open_with_flags(dir.join("library.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        reader.execute_batch("PRAGMA query_only=ON").unwrap();
        let before = snapshot(&reader, dir).unwrap();
        assert_eq!(before.uid.is_some(), version == 22);
        assert_eq!(before.version, version as i32);
        for (name, count) in [
            ("roots", 2),
            ("works", 1),
            ("editions", 2),
            ("reading_sessions", 1),
            ("progress", 1),
            ("manual_ratings", 1),
            ("notes", 1),
            ("manual_tags", 1),
            ("tag_suggestions", 1),
            ("rejected", 1),
            ("local_batches", u64::from(version == 22)),
        ] {
            assert_eq!(before.counts[name], count, "{name}");
        }
        drop(reader);
        drop(writer);
        for _ in 0..2 {
            verify_snapshot(dir, &before).unwrap();
            let db = LibraryDb::open(dir).unwrap();
            let uid = db.read(|conn| verify(conn, &before)).unwrap();
            assert_eq!(uid, before.normalized_uuid);
            assert_eq!(
                db.read(inspect).unwrap().version,
                migrate::library_migrations().len() as i32
            );
        }
        let db = LibraryDb::open(dir).unwrap();
        db.write(|tx| {
            tx.execute("UPDATE works SET notes=NULL", [])?;
            Ok(())
        })
        .unwrap();
        assert!(db.read(|conn| verify(conn, &before)).is_err());
        verify_snapshot(dir, &before).unwrap();
        let mut forged = before.clone();
        forged.snapshot_id = Some("../".into());
        assert!(verify_snapshot(dir, &forged).is_err());
        let path = dir
            .join("registration-snapshots")
            .join(before.snapshot_id.as_ref().unwrap())
            .join("library.db");
        fs::write(path, b"damaged").unwrap();
        assert!(verify_snapshot(dir, &before).is_err());
    }
}

#[test]
fn schema_24_keeps_old_batches_and_refuses_older_writers() {
    for version in [21, 22, 23] {
        let dir = tempdir().unwrap();
        let mut writer = seed(dir.path(), version);
        let before = inspect(&writer).unwrap();
        migrate::apply_library(&mut writer, dir.path(), migrate::library_migrations()).unwrap();
        let uid = verify(&writer, &before).unwrap();
        assert_eq!(uid, before.normalized_uuid);
        let current = inspect(&writer).unwrap();
        assert_eq!(current.version, 24);
        assert!(!writer
            .prepare("SELECT 1 FROM local_history")
            .unwrap()
            .exists([])
            .unwrap());
        for supported in [22, 23] {
            let old = &migrate::library_migrations()[..supported];
            assert!(matches!(
                migrate::apply_library(&mut writer, dir.path(), old),
                Err(benzi_core::error::DbError::TooNew {
                    found: 24, supported: v
                }) if v==supported as i32
            ));
            assert_eq!(inspect(&writer).unwrap(), current);
        }
        if version == 22 {
            writer
                .execute("INSERT INTO local_history VALUES(1)", [])
                .unwrap();
            assert!(writer
                .execute("INSERT INTO local_history VALUES(2)", [])
                .is_err());
            writer
                .execute("DELETE FROM local_batches WHERE id=1", [])
                .unwrap();
            assert!(!writer
                .prepare("SELECT 1 FROM local_history")
                .unwrap()
                .exists([])
                .unwrap());
        }
    }
}

#[test]
fn existing_upgrade_path_recognizes_old_schemas_and_preset_additions() {
    for version in [1, 12, 19, 20] {
        let tmp = tempdir().unwrap();
        let dir = tmp.path();
        let mut conn = Connection::open(dir.join("library.db")).unwrap();
        migrate::apply_library(&mut conn, dir, &migrate::library_migrations()[..version]).unwrap();
        conn.execute_batch(
            "INSERT INTO works(title,title_norm,rating,rating_source,created_at,updated_at)
            VALUES('a','a',0,'manual',1,1),('b','b',17,'manual',1,1);",
        )
        .unwrap();
        if (12..20).contains(&version) {
            conn.execute_batch(
                "INSERT INTO smart_collections(name,query,position,created_at,updated_at)
                VALUES('3星喜欢','{}',1,1,1),('Custom','{}',2,1,1);",
            )
            .unwrap();
        }
        let before = snapshot(&conn, dir).unwrap();
        assert!(before.matches_upgrade(&inspect(&conn).unwrap()));
        migrate::apply_library(&mut conn, dir, &migrate::library_migrations()[..20]).unwrap();
        assert!(before.matches_upgrade(&inspect(&conn).unwrap()));
        drop(conn);
        let db = LibraryDb::open(dir).unwrap();
        assert_eq!(
            db.read(|c| verify(c, &before)).unwrap(),
            before.normalized_uuid
        );
    }
}

#[test]
fn reject_other_library_broken_identity_migration_history_and_future_version() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    let db = seed(a.path(), 22);
    let other = seed(b.path(), 22);
    let original = inspect(&db).unwrap();
    assert!(verify(&other, &original).is_err());
    db.execute(
        "UPDATE meta SET value='00000000-0000-0000-0000-000000000000' WHERE key='db_uuid'",
        [],
    )
    .unwrap();
    assert!(registration::identity(&db).is_err());
    assert!(snapshot(&db, a.path()).is_err());
    assert!(!a.path().join("registration-snapshots").exists());
    other
        .execute(
            "UPDATE schema_migrations SET checksum='invalid' WHERE version=21",
            [],
        )
        .unwrap();
    assert!(inspect(&other).is_err());
    other.execute_batch("PRAGMA user_version=999").unwrap();
    assert!(inspect(&other).is_err());
}

#[test]
fn migration_failure_leaves_previous_version_and_verified_snapshot() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let writer = seed(dir, 21);
    let before = snapshot(&writer, dir).unwrap();
    drop(writer);
    fs::write(dir.join("backups"), b"occupied").unwrap();
    assert!(LibraryDb::open(dir).is_err());
    let reader = Connection::open(dir.join("library.db")).unwrap();
    assert_eq!(inspect(&reader).unwrap().version, 21);
    drop(reader);
    verify_snapshot(dir, &before).unwrap();
    fs::remove_file(dir.join("backups")).unwrap();
    let db = LibraryDb::open(dir).unwrap();
    assert_eq!(
        db.read(|conn| verify(conn, &before)).unwrap(),
        before.normalized_uuid
    );
}

#[cfg(any(windows, unix))]
#[test]
fn redirected_snapshot_directory_does_not_write_to_target() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let writer = seed(dir, 21);
    let target = dir.join("other");
    fs::create_dir(&target).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd.exe")
        .args([
            "/d",
            "/c",
            "mklink",
            "/j",
            "registration-snapshots",
            "other"
        ])
        .current_dir(dir)
        .output()
        .unwrap()
        .status
        .success());
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, dir.join("registration-snapshots")).unwrap();
    assert!(snapshot(&writer, dir).is_err());
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
    assert_eq!(inspect(&writer).unwrap().version, 21);
}
