//! 只用临时合成库。通过正常迁移、在线快照、两侧落盘和重新打开核对拆分。
use benzi_core::{
    db::{
        migrate::{apply_library, library_migrations},
        partition::{
            preview, stage, verify, verify_candidate, Binding, Choice, Decision, Preview, Staged,
        },
        registration, LibraryDb,
    },
    error::DbError,
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::{tempdir, TempDir};

struct Fixture {
    db: Connection,
    binding: Binding,
    data: PathBuf,
    temp: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempdir().unwrap();
        let source = temp.path().join("旧索引");
        let data = temp.path().join("内部操作区");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&data).unwrap();
        let mut db = Connection::open(source.join("library.db")).unwrap();
        apply_library(&mut db, &source, library_migrations()).unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             BEGIN;
             INSERT INTO meta VALUES('data_generation','5'),('remote.token','obsolete-token-synthetic');
             INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,101,1),(2,102,1),(3,103,1);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
              VALUES(11,1,'A','A',1),(22,1,'B','B',1),(33,2,'C','C',1);
             INSERT INTO scan_runs(id,root_id,mode,status,threads,started_at)
              VALUES(91,11,'full','ok',1,1),(92,22,'incremental','partial',1,1),(93,33,'verify','failed',1,1);
             INSERT INTO scan_issues VALUES(1,92,'moved-issue-marker','io',NULL);
             INSERT INTO dirs VALUES
              (110,11,NULL,'',1,'category',0,2,91),
              (111,11,110,'d',1,'category',0,1,91),
              (112,11,111,'d/one',1,'book',8,0,91),
              (220,22,NULL,'',1,'category',0,0,92);
             INSERT INTO works(id,title,title_norm,rating,rating_source,notes,created_at,updated_at)
              VALUES(10,'跨根','shared',9,'manual','retained-shared-note',1,2),
                    (20,'原根','retained',7,'manual','retained-work-marker',1,2),
                    (30,'新根','moved',NULL,NULL,'moved-work-marker',1,2);
             INSERT INTO editions(id,work_id,root_id,dir_id,rel_path,name,format,size_bytes,mtime_ns,
               page_count,fp,status,added_at,updated_at,seen_scan_id) VALUES
              (1,10,11,112,'d/one','one','folder',20,1,8,zeroblob(16),'ok',1,2,91),
              (2,10,22,220,'two.cbz','two','cbz',40,2,9,zeroblob(16),'ok',1,2,92),
              (3,20,11,NULL,'retained-lost','three','folder',10,3,2,NULL,'missing',1,3,91),
              (4,30,33,NULL,'bad.zip','four','zip',30,4,0,NULL,'unreadable',1,3,93);
             INSERT INTO progress VALUES(1,5,8,11),(2,2,9,12),(3,1,2,10);
             INSERT INTO reading_sessions VALUES(1,1,1,4,1,2,2,8,1),(2,2,1,4,2,4,4,9,2),(3,2,5,7,4,8,8,9,4);
             INSERT INTO page_favorites VALUES(1,10,1,'d/a',0,11),(2,10,2,'b',1,12),
               (3,10,NULL,'page-no-edition',2,13),(4,20,NULL,'lost-page',1,14),(5,30,NULL,'c',0,15);
             INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(55,'group','group','group',1);
             INSERT INTO ad_signatures VALUES(15,111,55,1,1,2),(16,222,NULL,2,2,2),(17,333,NULL,NULL,6,2);
             INSERT INTO page_marks VALUES
              (1,1,'ad','manual',4,15,NULL,'p1','h1'),(1,5,'not_ad','manual',5,NULL,NULL,'p5','h5'),
              (2,1,'ad','auto',6,15,'signature','p2','h2'),(2,2,'ad','manual',7,16,NULL,'p3','h3');
             INSERT INTO jobs(id,kind,state,priority,resource,payload,created_at,updated_at)
              VALUES(1,'cover','done',2,'cpu','private-job-marker',1,1);
             INSERT INTO settings VALUES('remote.password','private-password-marker',1);
             INSERT INTO remote_sessions(id,token_hash,device_name,created_at,last_seen_at,expires_at)
              VALUES(1,zeroblob(32),'private-device-marker',1,2,3);
             DELETE FROM smart_collections WHERE id=3;
             UPDATE sqlite_sequence SET seq=81 WHERE name='smart_collections';
             COMMIT;"
        ).unwrap();
        let binding = Binding {
            uid: registration::identity(&db).unwrap(),
            generation: 5,
            registry_revision: 7,
        };
        Self {
            temp,
            db,
            binding,
            data,
        }
    }

    fn preview(&self) -> Preview {
        preview(&self.db, &self.binding, &[33, 22]).unwrap()
    }

    fn stage(&self, p: &Preview) -> Staged {
        stage(&self.db, &self.binding, p, &decisions(p), &self.data).unwrap()
    }

    fn dir(&self, p: &Preview) -> PathBuf {
        self.data.join(&p.details().operation_id)
    }

    fn version(&self) -> u64 {
        self.db.total_changes()
    }
}

fn decisions(p: &Preview) -> Vec<Decision> {
    p.details()
        .conflicts
        .iter()
        .map(|c| Decision {
            choice: match c.key.as_str() {
                "work:10:notes" => Choice::Retained,
                "work:10:favorites" => Choice::Moved,
                _ => Choice::Both,
            },
            key: c.key.clone(),
        })
        .collect()
}

fn one(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn assert_clean(dir: &Path, extra: &[&str]) {
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    let bytes = fs::read(dir.join("library.db")).unwrap();
    for word in [
        "obsolete-token-synthetic",
        "private-password-marker",
        "private-device-marker",
        "private-job-marker",
    ]
    .iter()
    .chain(extra)
    {
        assert!(
            !bytes.windows(word.len()).any(|w| w == word.as_bytes()),
            "残留 {word}"
        );
    }
}

#[test]
fn exact_roots_history_marks_identity_and_privacy_survive_reopen() {
    let f = Fixture::new();
    let before = f.version();
    let p = f.preview();
    assert_eq!(fs::read_dir(&f.data).unwrap().count(), 0);
    assert_eq!(f.version(), before);
    let d = p.details();
    assert_eq!((d.retained.generation, d.moved.generation), (6, 1));
    assert_eq!(d.retained.uid, f.binding.uid);
    assert_ne!(d.moved.uid, f.binding.uid);
    assert_eq!(d.moved.uid.as_bytes()[12], b'4');
    assert_eq!(
        (d.retained.works, d.moved.works, d.before["works"]),
        (2, 2, 3)
    );
    assert_eq!(
        (d.retained.editions, d.moved.editions, d.before["editions"]),
        (2, 2, 4)
    );
    assert_eq!((d.retained.missing, d.moved.unreadable), (1, 1));
    assert_eq!(
        (d.retained.reading_sessions, d.moved.reading_sessions),
        (1, 2)
    );
    assert_eq!((d.retained.page_marks, d.moved.page_marks), (2, 2));
    assert_eq!(d.shared_works.iter().copied().collect::<Vec<_>>(), [10]);
    assert!(d.required_bytes > 8 * 1024 * 1024);
    assert!(d.conflicts.iter().any(|c| c.key == "signature:15"));
    let result = f.stage(&p);
    assert_eq!(result.retained.counts["page_favorites"], 2);
    assert_eq!(result.moved.counts["page_favorites"], 3);
    assert_eq!(result.retained.counts["volumes"], 1);
    assert_eq!(result.moved.counts["volumes"], 2);
    assert_eq!(result.retained.counts["dirs"], 3);
    assert_eq!(result.moved.counts["scan_issues"], 1);
    assert_eq!(result.moved.counts["ad_signatures"], 2);
    assert_eq!(result.retained.counts["ad_signatures"], 2);
    let dir = f.dir(&p);
    let left = dir.join("retained");
    let right = dir.join("moved");
    assert_clean(
        &left,
        &["moved-work-marker", "moved-issue-marker", "page-no-edition"],
    );
    assert_clean(
        &right,
        &[
            "retained-work-marker",
            "retained-shared-note",
            "retained-lost",
            "lost-page",
        ],
    );
    let p2 = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    let result2 = serde_json::from_slice(&serde_json::to_vec(&result).unwrap()).unwrap();
    let reopened =
        Connection::open_with_flags(f.db.path().unwrap(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    for _ in 0..2 {
        verify(
            &reopened,
            &f.binding,
            &p2,
            &decisions(&p),
            &f.data,
            &result2,
        )
        .unwrap();
    }
    assert!(stage(&f.db, &f.binding, &p, &decisions(&p), &f.data).is_err());
    assert_eq!(f.version(), before);
    assert_eq!(one(&f.db, "SELECT count(*) FROM remote_sessions"), 1);
    for (dest, id, page) in [(&left, 1, 5), (&right, 2, 2)] {
        let output = LibraryDb::open(dest).unwrap();
        output.read(|db| {
            assert_eq!(one(db,&format!("SELECT page FROM progress WHERE edition_id={id}")),page);
            assert_eq!(one(db,"SELECT count(*) FROM remote_sessions"),0);
            assert_eq!(one(db,"SELECT count(*) FROM jobs"),0);
            assert_eq!(one(db,"SELECT count(*) FROM smart_collections"),2);
            assert_eq!(one(db,"SELECT seq FROM sqlite_sequence WHERE name='smart_collections'"),81);
            assert_eq!(one(db,"SELECT rating FROM works WHERE id=10"),9);
            assert_eq!(one(db,"SELECT notes IS NULL FROM works WHERE id=10"),id-1);
            assert_eq!(one(db,"SELECT sample_edition_id IS NULL AND sample_page IS NULL FROM ad_signatures WHERE id=15"),id-1);
            assert_eq!(one(db,"SELECT count(*) FROM page_marks WHERE page_hash IS NOT NULL"),2);
            assert_eq!(one(db,"SELECT count(*) FROM tags WHERE id=55"),1);
            assert_eq!(one(db,"SELECT count(*) FROM meta WHERE key='suggest.cancelled_dict_version'"),1);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn incomplete_roots_identity_and_inconsistent_confirmation_are_refused_before_writes() {
    let f = Fixture::new();
    let before = f.version();
    for roots in [&[][..], &[11, 22, 33], &[44], &[22, 22], &[11, 44]] {
        assert!(preview(&f.db, &f.binding, roots).is_err());
    }
    let p = f.preview();
    let answer = decisions(&p);
    for id in ["00000000000000000000000000000000", "../unexpected"] {
        let mut changed = serde_json::to_value(&p).unwrap();
        changed["moved"]["uid"] = serde_json::json!(id);
        let altered: Preview = serde_json::from_value(changed).unwrap();
        assert!(stage(&f.db, &f.binding, &altered, &answer, &f.data).is_err());
    }
    let mut extra = answer.clone();
    extra.push(Decision {
        key: "fake".into(),
        choice: Choice::Both,
    });
    let mut duplicate = answer.clone();
    duplicate.push(answer[0].clone());
    let mut invalid = answer.clone();
    invalid
        .iter_mut()
        .find(|d| d.key == "work:10:split")
        .unwrap()
        .choice = Choice::Retained;
    for incorrect in [Vec::new(), answer[1..].to_vec(), extra, duplicate, invalid] {
        assert!(p.check_decisions(&incorrect).is_err());
        assert!(stage(&f.db, &f.binding, &p, &incorrect, &f.data).is_err());
    }
    for bad in [
        Binding {
            generation: 4,
            ..f.binding.clone()
        },
        Binding {
            registry_revision: 8,
            ..f.binding.clone()
        },
        Binding {
            uid: "a".repeat(32),
            ..f.binding.clone()
        },
    ] {
        assert!(stage(&f.db, &bad, &p, &answer, &f.data).is_err());
    }
    assert_eq!(before, f.version());
    assert_eq!(fs::read_dir(&f.data).unwrap().count(), 0);
}

#[test]
fn same_counts_cannot_hide_changed_records_or_new_version_assignment() {
    let f = Fixture::new();
    for update in [
        "UPDATE works SET notes='new text' WHERE id=10",
        "UPDATE editions SET fp=randomblob(16) WHERE id=1",
        "UPDATE page_marks SET page_name='new' WHERE edition_id=1",
        "UPDATE remote_sessions SET last_seen_at=99",
        "UPDATE settings SET value='changed'",
        "UPDATE progress SET page=2 WHERE edition_id=1",
        "UPDATE sqlite_sequence SET seq=seq+1 WHERE name='works'",
        "UPDATE dirs SET image_count=image_count+1 WHERE id=112",
        "UPDATE roots SET display_name='alias' WHERE id=22",
        "UPDATE editions SET root_id=22,dir_id=NULL,seen_scan_id=92 WHERE id=4",
    ] {
        let p = f.preview();
        f.db.execute_batch(update).unwrap();
        let next = f.preview();
        assert_ne!(p.details().source_revision, next.details().source_revision);
        if update.starts_with("UPDATE editions") {
            assert_ne!(
                p.details().edition_revision,
                next.details().edition_revision
            );
        }
        assert!(matches!(
            stage(&f.db, &f.binding, &p, &decisions(&p), &f.data),
            Err(DbError::Conflict(_))
        ));
    }
    assert_eq!(fs::read_dir(&f.data).unwrap().count(), 0);
}

#[test]
fn implicit_references_unknown_structure_and_pending_actions_block_preview() {
    let f = Fixture::new();
    for update in [
        "UPDATE dirs SET parent_id=220 WHERE id=111",
        "UPDATE dirs SET parent_id=111 WHERE id=111",
        "UPDATE dirs SET parent_id=NULL WHERE id=111",
        "UPDATE dirs SET seen_scan_id=92 WHERE id=111",
        "UPDATE editions SET dir_id=110 WHERE id=2",
        "UPDATE editions SET dir_id=111 WHERE id=1",
        "UPDATE editions SET seen_scan_id=42 WHERE id=1",
        "UPDATE editions SET seen_scan_id=91 WHERE id=4",
        "UPDATE page_favorites SET edition_id=3 WHERE id=1",
        "UPDATE roots SET rel_path='a/nested' WHERE id=22",
        "UPDATE scan_runs SET status='running' WHERE id=93",
        "UPDATE jobs SET state='running'",
        "UPDATE jobs SET state='queued'",
        "UPDATE jobs SET kind='unknown'",
        "INSERT INTO settings VALUES('index.pending.11','{}',1)",
        "INSERT INTO works(title,title_norm,created_at,updated_at) VALUES('orphan','orphan',1,1)",
        "INSERT INTO sqlite_sequence VALUES('secret',1)",
        "UPDATE sqlite_sequence SET seq=0 WHERE name='editions'",
        "CREATE TABLE unrelated(value TEXT)",
        "CREATE TRIGGER unexpected AFTER DELETE ON works BEGIN INSERT INTO meta VALUES('x','y'); END",
        "ALTER TABLE editions ADD COLUMN sensitive TEXT",
        "UPDATE meta SET value='18446744073709551615' WHERE key='data_generation'",
    ] {
        let tmp=tempdir().unwrap();
        let candidate=tmp.path().join("library.db");
        f.db.backup("main",&candidate,None).unwrap();
        let db=Connection::open(candidate).unwrap();
        db.execute_batch(update).unwrap();
        assert!(preview(&db,&f.binding,&[33]).is_err(),"{update}");
    }
}

#[test]
fn restart_validates_source_and_rollback_and_both_sides_even_after_relocation() {
    for role in ["moved", "retained", "rollback", "source"] {
        let f = Fixture::new();
        let p = f.preview();
        let s = f.stage(&p);
        let dir = f.dir(&p);
        let target = match role {
            "source" => PathBuf::from(f.db.path().unwrap()),
            "rollback" => dir
                .join("registration-snapshots")
                .join(s.backup.snapshot_id.as_ref().unwrap())
                .join("library.db"),
            _ => dir.join(role).join("library.db"),
        };
        let check = || verify(&f.db, &f.binding, &p, &decisions(&p), &f.data, &s);
        let mut altered = decisions(&p);
        altered
            .iter_mut()
            .find(|d| d.key == "work:10:rating")
            .unwrap()
            .choice = Choice::Moved;
        assert!(verify(&f.db, &f.binding, &p, &altered, &f.data, &s).is_err());
        check().unwrap();
        let db = Connection::open(target).unwrap();
        db.execute("UPDATE works SET title='changed' WHERE id=10", [])
            .unwrap();
        drop(db);
        assert!(check().is_err(), "{role}");
        let final_dir = f.temp.path().join("最终布局");
        fs::rename(dir.join("moved"), &final_dir).unwrap();
        assert_eq!(
            verify_candidate(&final_dir, &s.moved).is_ok(),
            role != "moved"
        );
        assert!(verify_candidate(&final_dir, &s.retained).is_err());
    }
}

#[test]
fn hardlinked_source_or_redirected_destination_never_writes_the_alias() {
    let f = Fixture::new();
    let p = f.preview();
    let source = PathBuf::from(f.db.path().unwrap());
    let alias = f.temp.path().join("protected-file");
    fs::hard_link(&source, &alias).unwrap();
    let bytes = fs::read(&alias).unwrap();
    assert!(preview(&f.db, &f.binding, &[22]).is_err());
    assert!(stage(&f.db, &f.binding, &p, &decisions(&p), &f.data).is_err());
    assert_eq!(bytes, fs::read(&alias).unwrap());
    fs::remove_file(&alias).unwrap();
    let destination = f.temp.path().join("reserved");
    fs::create_dir(&destination).unwrap();
    let link = f.temp.path().join("redirect");
    #[cfg(windows)]
    {
        let result = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/j", "redirect", "reserved"])
            .current_dir(f.temp.path())
            .output()
            .unwrap();
        assert!(result.status.success());
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&destination, &link).unwrap();
    assert_eq!(
        fs::canonicalize(&link).unwrap(),
        fs::canonicalize(&destination).unwrap()
    );
    assert!(stage(&f.db, &f.binding, &p, &decisions(&p), &link).is_err());
    assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
}

#[test]
fn confirmed_split_of_empty_roots_keeps_an_empty_unshared_library() {
    let f = Fixture::new();
    f.db.execute_batch(
        "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(44,1,'empty','empty',1);"
    ).unwrap();
    let p = preview(&f.db, &f.binding, &[44]).unwrap();
    assert_eq!(p.details().moved.works, 0);
    assert!(p.details().conflicts.is_empty());
    let staged = f.stage(&p);
    assert_eq!(staged.moved.counts["roots"], 1);
    assert_eq!(staged.moved.counts["editions"], 0);
    assert_eq!(staged.moved.counts["works"], 0);
    assert_eq!(staged.moved.counts["remote_sessions"], 0);
    assert_eq!(staged.retained.counts["works"], 3);
}

#[test]
fn committed_wal_is_included_uncommitted_edit_is_never_in_a_snapshot() {
    let f = Fixture::new();
    let reader =
        Connection::open_with_flags(f.db.path().unwrap(), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let p = preview(&reader, &f.binding, &[22, 33]).unwrap();
    f.db.execute_batch("BEGIN IMMEDIATE; UPDATE works SET notes='uncommitted-marker' WHERE id=20;")
        .unwrap();
    let staged = stage(&reader, &f.binding, &p, &decisions(&p), &f.data).unwrap();
    assert_clean(&f.dir(&p).join("retained"), &["uncommitted-marker"]);
    f.db.execute_batch("COMMIT").unwrap();
    assert!(verify(&reader, &f.binding, &p, &decisions(&p), &f.data, &staged).is_err());
}

#[test]
fn projected_library_never_changes_the_synthetic_content_tree() {
    fn contents(dir: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                contents(&path, found);
                found.push((path, vec![]));
            } else {
                let bytes = fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    let f = Fixture::new();
    let content = f.temp.path().join("只读合成内容");
    for path in ["A/d/one/p1.jpg", "B/two.cbz", "C/bad.zip"] {
        let file = content.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, path.as_bytes()).unwrap();
    }
    let snapshot = || {
        let mut files = Vec::new();
        contents(&content, &mut files);
        files.sort();
        files
    };
    f.db.execute(
        "UPDATE volumes SET last_mount=?1",
        [content.to_str().unwrap()],
    )
    .unwrap();
    let initial = snapshot();
    let p = f.preview();
    assert!(stage(&f.db, &f.binding, &p, &[], &f.data).is_err());
    assert_eq!(initial, snapshot());
    let s = f.stage(&p);
    verify(&f.db, &f.binding, &p, &decisions(&p), &f.data, &s).unwrap();
    assert_eq!(initial, snapshot());
}
