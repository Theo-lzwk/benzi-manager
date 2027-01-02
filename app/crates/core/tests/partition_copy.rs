//! 使用现有的 ZIP 备份格式和真实解包升级入口，区分旧包身份和另存结果。
use benzi_core::db::{
    backup,
    migrate::{apply_library, library_migrations},
    partition::{
        prepare_confirmed_copy, prepare_copy, preview_copy, verify_candidate, CopyPreview,
    },
    registration, LibraryDb,
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};
use tempfile::tempdir;
use zip::{write::SimpleFileOptions, ZipWriter};

fn old_package(dir: &Path, version: usize) -> String {
    let file = dir.join("library.db");
    let mut src = Connection::open(&file).unwrap();
    apply_library(&mut src, dir, &library_migrations()[..version]).unwrap();
    src.execute_batch(
        "INSERT INTO meta VALUES('data_generation','3'),('remote.secret','private-legacy-marker');
         INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,1);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'A','甲',1);
         INSERT INTO works(id,title,title_norm,rating,notes,created_at,updated_at) VALUES(1,'测试','test',9,'保留的笔记',1,1);
         INSERT INTO scan_runs(id,root_id,mode,status,threads,started_at) VALUES(1,1,'full','running',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,
           added_at,updated_at,seen_scan_id) VALUES(1,1,1,'x','x','folder',10,1,8,1,1,1);
         INSERT INTO progress VALUES(1,3,8,9);
         INSERT INTO tag_aliases VALUES(1,'personal','personal',NULL,NULL,1,1);
         INSERT INTO jobs(id,kind,state,priority,resource,payload,created_at,updated_at)
          VALUES(1,'cover','queued',2,'cpu','private-queue-marker',1,2);
         INSERT INTO remote_sessions(id,token_hash,device_name,created_at,last_seen_at,expires_at)
          VALUES(1,zeroblob(32),'private-legacy-marker',1,2,3);
         INSERT INTO settings VALUES('remote.enabled','true',0),
            ('online.enabled','true',0),('index.pending.1','restore-secret',0);"
    ).unwrap();
    if version >= 22 {
        src.execute_batch(
            "UPDATE local_options SET enabled=1,on_scan=1,auto_confirmed=1;
             INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'author','current-name','current-name',1);
             INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed) VALUES(1,1,'manual',4,1);
             INSERT INTO settings VALUES('local.renamed.'||json_array('author','legacy-old-name'),'1',1);",
        ).unwrap();
        src.execute(
            "INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
             SELECT 1,uid,revision,?1,'full','completed',1,1,?2 FROM local_options",
            [
                serde_json::to_string(&benzi_core::local_metadata::Rules::default()).unwrap(),
                serde_json::to_string(&benzi_core::local_import::Counts::default()).unwrap(),
            ],
        )
        .unwrap();
        src.execute_batch(
            "INSERT INTO local_items(batch,work,state) VALUES(1,1,'done');
             INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
              VALUES(1,1,1,'a',1,'local','artist:legacy-old-name','author','legacy-old-name');",
        )
        .unwrap();
    }
    let info = registration::inspect(&src).unwrap();
    drop(src);
    let mut zip = ZipWriter::new(File::create(dir.join("sample.bzbak")).unwrap());
    let manifest = serde_json::json!({
        "version": if version==21 {"0.4.3"} else {"0.4.4"}, "createdAt":"2026-01-01T00:00:00Z",
        "libraryVersion":version, "thumbsVersion":4, "contents":["library.db","roots.json","ui-prefs.json"]
    });
    for (name, bytes) in [
        ("manifest.json", serde_json::to_vec(&manifest).unwrap()),
        ("library.db", fs::read(&file).unwrap()),
        ("roots.json", b"[]".to_vec()),
        ("ui-prefs.json", br#"{"entries":[]}"#.to_vec()),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    info.normalized_uuid
}

#[test]
fn failed_save_as_removes_unredacted_staging_and_preserves_recovery_input() {
    let tmp = tempdir().unwrap();
    let original = old_package(tmp.path(), 22);
    let db = Connection::open(tmp.path().join("library.db")).unwrap();
    db.execute("UPDATE jobs SET kind='unknown'", []).unwrap();
    let before = fs::read(tmp.path().join("library.db")).unwrap();
    let dest = tmp.path().join("单独暂存");
    assert!(prepare_copy(&db, &dest).is_err());
    assert!(!dest.exists());
    assert_eq!(fs::read(tmp.path().join("library.db")).unwrap(), before);
    assert_eq!(registration::identity(&db).unwrap(), original);
    assert!(db
        .prepare("SELECT 1 FROM remote_sessions")
        .unwrap()
        .exists([])
        .unwrap());
}

#[test]
fn old_backup_with_or_without_native_identity_gets_a_new_clean_copy() {
    for version in [21, 22] {
        let tmp = tempdir().unwrap();
        let old = old_package(tmp.path(), version);
        let prepared = tempdir().unwrap();
        let archive = tmp.path().join("sample.bzbak");
        let bytes = fs::read(&archive).unwrap();
        // 原件的排队内容必须仍在，隔离解包与候选均不能携带重放凭据。
        let raw = tmp.path().join("raw.db");
        let mut zip = zip::ZipArchive::new(File::open(&archive).unwrap()).unwrap();
        std::io::copy(
            &mut zip.by_name("library.db").unwrap(),
            &mut File::create_new(&raw).unwrap(),
        )
        .unwrap();
        let original = Connection::open_with_flags(&raw, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert!(original
            .prepare("SELECT 1 FROM jobs WHERE state='queued' AND payload='private-queue-marker'")
            .unwrap()
            .exists([])
            .unwrap());
        assert!(original
            .prepare("SELECT 1 FROM scan_runs WHERE status='running'")
            .unwrap()
            .exists([])
            .unwrap());
        assert!(original
            .prepare(
                "SELECT 1 FROM settings WHERE key='index.pending.1' AND value='restore-secret'"
            )
            .unwrap()
            .exists([])
            .unwrap());
        let manifest = backup::prepare(&archive, prepared.path()).unwrap();
        assert_eq!(manifest.library_uid, (version == 22).then(|| old.clone()));
        let path = prepared.path().join("library.db");
        let source = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(registration::identity(&source).unwrap(), old);
        assert!(!source
            .prepare("SELECT 1 FROM meta WHERE key='data_generation'")
            .unwrap()
            .exists([])
            .unwrap());
        let dest = tmp.path().join("新索引");
        let first = preview_copy(&source, &manifest).unwrap();
        assert_eq!(first.original_uid, manifest.library_uid);
        assert_eq!(first.prepared_uid, old);
        let serialized = serde_json::to_vec(&first).unwrap();
        let confirmed: CopyPreview = serde_json::from_slice(&serialized).unwrap();
        // 模拟进程重启。原包未变，迁移补写的 applied_at 与首次不同。
        let second = tempdir().unwrap();
        let latest = backup::prepare(&archive, second.path()).unwrap();
        let again = Connection::open_with_flags(
            second.path().join("library.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let migrated_at = |connection: &Connection| {
            connection
                .query_row(
                    "SELECT applied_at FROM schema_migrations WHERE version=23",
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
        };
        assert_ne!(migrated_at(&source), migrated_at(&again));
        assert_eq!(confirmed, preview_copy(&again, &latest).unwrap());
        let candidate = prepare_confirmed_copy(&again, &latest, &confirmed, &dest).unwrap();
        assert_eq!(candidate.generation, 1);
        assert_ne!(candidate.uid, old);
        verify_candidate(&dest, &candidate).unwrap();
        assert!(prepare_confirmed_copy(&source, &manifest, &confirmed, &dest).is_err());
        assert_eq!(fs::read(&archive).unwrap(), bytes);
        assert_eq!(registration::identity(&source).unwrap(), old);
        assert!(!source
            .prepare("SELECT 1 FROM jobs UNION ALL SELECT 1 FROM scan_runs WHERE status='running'
                UNION ALL SELECT 1 FROM remote_sessions UNION ALL SELECT 1 FROM settings WHERE key GLOB 'index.pending.*'")
            .unwrap()
            .exists([])
            .unwrap());
        assert!(source
            .prepare("SELECT 1 FROM settings WHERE key='index.restore.1' AND value='blocked'")
            .unwrap()
            .exists([])
            .unwrap());
        assert!(original
            .prepare("SELECT 1 FROM jobs")
            .unwrap()
            .exists([])
            .unwrap());
        let clean = fs::read(dest.join("library.db")).unwrap();
        for token in [
            "private-legacy-marker",
            "private-queue-marker",
            "restore-secret",
            old.as_str(),
        ] {
            assert!(!clean.windows(token.len()).any(|s| s == token.as_bytes()));
        }
        let db = LibraryDb::open(&dest).unwrap();
        db.read(|db| {
            assert!(db.prepare(
                "SELECT 1 FROM works w JOIN editions e ON w.id=e.work_id JOIN progress p ON p.edition_id=e.id
                 WHERE w.notes='保留的笔记' AND w.rating=9 AND p.page=3"
            )?.exists([])?);
            assert!(db.prepare(
                "SELECT 1 FROM local_options WHERE uid=?1 AND enabled=0 AND on_scan=0 AND auto_confirmed=0"
            )?.exists([&candidate.uid])?);
            assert!(!db.prepare(
                "SELECT 1 FROM remote_sessions UNION ALL SELECT 1 FROM tag_aliases
                 UNION ALL SELECT 1 FROM jobs UNION ALL SELECT 1 FROM scan_runs WHERE status='running'
                 UNION ALL SELECT 1 FROM settings WHERE key IN ('online.enabled','remote.enabled','index.pending.1')
                 OR key GLOB 'local.renamed.*'"
            )?.exists([])?);
            assert_eq!(db.prepare(
                "SELECT 1 FROM local_history_targets WHERE batch=1 AND work=1 AND edition=1 AND ns='author'
                 AND norm='legacy-old-name' AND target_ns='author' AND target_norm='current-name'"
            )?.exists([])?, version == 22);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn cannot_claim_an_upgrade_uid_or_reuse_another_copy_confirmation() {
    for version in [21, 22] {
        let tmp = tempdir().unwrap();
        old_package(tmp.path(), version);
        let prepared = tempdir().unwrap();
        let mut manifest =
            backup::prepare(&tmp.path().join("sample.bzbak"), prepared.path()).unwrap();
        let src = Connection::open(prepared.path().join("library.db")).unwrap();
        let preview = preview_copy(&src, &manifest).unwrap();
        let dest = tmp.path().join("待验另存");
        let original = manifest.library_uid.clone();
        manifest.library_uid = if version == 21 {
            Some(preview.prepared_uid.clone())
        } else {
            None
        };
        assert!(preview_copy(&src, &manifest).is_err());
        assert!(prepare_confirmed_copy(&src, &manifest, &preview, &dest).is_err());
        manifest.library_uid = original;
        let mut stale = preview.clone();
        stale.original_version = if version == 21 { 22 } else { 21 };
        assert!(prepare_confirmed_copy(&src, &manifest, &stale, &dest).is_err());
        stale = preview.clone();
        stale.prepared_uid = "0".repeat(32);
        assert!(prepare_confirmed_copy(&src, &manifest, &stale, &dest).is_err());
        src.execute("UPDATE works SET notes='字数相同' WHERE id=1", [])
            .unwrap();
        let new = preview_copy(&src, &manifest).unwrap();
        assert_eq!(preview.before, new.before);
        assert_ne!(preview.source_revision, new.source_revision);
        assert!(prepare_confirmed_copy(&src, &manifest, &preview, &dest).is_err());
        src.execute(
            "UPDATE schema_migrations SET applied_at=applied_at+1 WHERE version=1",
            [],
        )
        .unwrap();
        assert!(prepare_confirmed_copy(&src, &manifest, &new, &dest).is_err());
        assert!(!dest.exists());
    }
}

#[test]
fn unchanged_logical_rows_do_not_authorize_extra_tail_bytes() {
    let tmp = tempdir().unwrap();
    old_package(tmp.path(), 22);
    let prepared = tempdir().unwrap();
    backup::prepare(&tmp.path().join("sample.bzbak"), prepared.path()).unwrap();
    let src = Connection::open(prepared.path().join("library.db")).unwrap();
    let dest = tmp.path().join("verified");
    let candidate = prepare_copy(&src, &dest).unwrap();
    let path = dest.join("library.db");
    File::options()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(b"synthetic-extra-tail")
        .unwrap();
    assert!(verify_candidate(&dest, &candidate).is_err());
}
