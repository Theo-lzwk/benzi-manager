//! 使用真实标签改名、合并、移除、备份和重联接口，验证拆分前后的本作保护。
use super::*;
use benzi_core::db::{
    backup,
    repo::{
        jobs,
        tags::{self, TagNamespace as Ns},
        TagId,
    },
};

fn cancel_scan(tx: &rusqlite::Transaction<'_>) {
    let job = tx
        .query_row(
            "SELECT id FROM jobs WHERE dedupe_key='suggest_tags:all' AND state='queued'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(jobs::cancel_active(tx, job, 90).unwrap());
}

fn rename_history(f: &Source) {
    let tx = f.src.unchecked_transaction().unwrap();
    tx.execute_batch(
        "INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm) VALUES
          (1,22,202,'bb',1,'local','artist:declined','author','old'),
          (1,22,202,'bb',1,'local','artist:elsewhere','author','alpha');
         UPDATE local_evidence SET raw_ns='artist',raw_norm=substr(raw,8) WHERE raw_norm='';",
    )
    .unwrap();
    // 作品 22 曾看见 alpha，但只有作品 11 真正持有它。不能按别的作品推断。
    tags::rename(&tx, TagId(1), "foreign-only").unwrap();
    tags::rename(&tx, TagId(3), "cross-current").unwrap();
    tags::rename(&tx, TagId(2), "temporary-redirect").unwrap();
    let merged = tags::get_or_create(&tx, Ns::Content, "first-current", 20).unwrap();
    tags::merge(&tx, TagId(2), merged).unwrap();
    assert!(tags::remove(&tx, WorkId(22), merged, 21).unwrap());
    for (old, new) in [("review", "pending-current"), ("old", "rejected-current")] {
        let id = tags::get_or_create(&tx, Ns::Author, old, 30).unwrap();
        tags::rename(&tx, id, new).unwrap();
    }
    cancel_scan(&tx);
    tx.commit().unwrap();
}

fn staged(f: &Source, choice: Choice) -> (LibraryDb, LibraryDb) {
    let moved = if number(&f.src, "SELECT count(*) FROM roots WHERE id=2") == 1 {
        2
    } else {
        3
    };
    let preview = partition::preview(&f.src, &f.binding, &[moved]).unwrap();
    let choices = preview
        .details()
        .conflicts
        .iter()
        .map(|c| Decision {
            key: c.key.clone(),
            choice: if c.key.ends_with(":tags") {
                choice
            } else if c.allowed.contains(&Choice::AcknowledgeLoss) {
                Choice::AcknowledgeLoss
            } else {
                Choice::Both
            },
        })
        .collect::<Vec<_>>();
    let staged = partition::stage(&f.src, &f.binding, &preview, &choices, f.dir.path()).unwrap();
    partition::verify(
        &f.src,
        &f.binding,
        &preview,
        &choices,
        f.dir.path(),
        &staged,
    )
    .unwrap();
    let op = f.dir.path().join(staged.operation_id);
    (
        LibraryDb::open(op.join("retained")).unwrap(),
        LibraryDb::open(op.join("moved")).unwrap(),
    )
}

#[test]
fn targets_follow_only_same_work_and_edition_with_the_selected_label_or_veto() {
    for choice in [Choice::Retained, Choice::Moved, Choice::Both] {
        let f = fixture();
        rename_history(&f);
        let (a, b) = staged(&f, choice);
        a.read(|c| {
            // 原库的活动批次也保留逐作绑定，绝不因写入目标被标成已经归档。
            assert_eq!(
                number(
                    c,
                    "SELECT count(*) FROM local_history_targets WHERE archived_batch IS NULL"
                ),
                1 + i64::from(choice != Choice::Moved)
            );
            assert_eq!(number(c, "SELECT count(*) FROM local_history"), 0);
            Ok(())
        })
        .unwrap();
        b.read(|c| {
            assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE work=22"),4);
            assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE archived_batch IS NOT batch"),0);
            assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE work=22 AND edition=202
                AND target_ns='content' AND target_norm='first-current' AND (norm='beta' OR ns='')"),2);
            assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE work=22 AND target_ns='author'
                AND ((norm='review' AND target_norm='pending-current') OR (norm='old' AND target_norm='rejected-current'))"),2);
            assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE work=33 AND edition=304 AND target_norm='cross-current'"),
                i64::from(choice != Choice::Retained));
            assert_eq!(number(c,"SELECT count(*) FROM settings WHERE key GLOB 'local.*'"),0);
            Ok(())
        }).unwrap();
        assert_clean(b.path(), &["foreign-only", "temporary-redirect"]);
        if choice == Choice::Retained {
            assert_clean(b.path(), &["cross-current"]);
        }
        assert_eq!(
            number(
                &f.src,
                "SELECT count(*) FROM local_history_targets WHERE archived_batch IS NULL"
            ),
            7
        );
    }
}

#[test]
fn real_backup_after_another_rename_and_a_deleted_suggestion_rechecks_every_target() {
    let f = fixture();
    rename_history(&f);
    let first = f.dir.path().join("first");
    partition::prepare_copy(&f.src, &first).unwrap();
    let db = LibraryDb::open(&first).unwrap();
    db.write(|tx| {
        let id = tags::get_or_create(tx, Ns::Content, "first-current", 60)?;
        tags::rename(tx, id, "second-current")?;
        tx.execute("DELETE FROM tag_suggestions WHERE id=502", [])?;
        cancel_scan(tx);
        Ok(())
    })
    .unwrap();
    let archive = f.dir.path().join("roundtrip.bzbak");
    let stage = tempdir().unwrap();
    let mut file = std::fs::File::create_new(&archive).unwrap();
    backup::create(
        &db,
        None,
        b"[]",
        br#"{"entries":[]}"#,
        stage.path(),
        &mut file,
    )
    .unwrap();
    drop(file);
    drop(db);
    let unpacked = tempdir().unwrap();
    let manifest = backup::prepare(&archive, unpacked.path()).unwrap();
    let unpacked_db = Connection::open(unpacked.path().join("library.db")).unwrap();
    let preview = partition::preview_copy(&unpacked_db, &manifest).unwrap();
    let next = f.dir.path().join("second");
    let candidate =
        partition::prepare_confirmed_copy(&unpacked_db, &manifest, &preview, &next).unwrap();
    let again = Source {
        src: Connection::open(next.join("library.db")).unwrap(),
        binding: Binding {
            uid: candidate.uid,
            generation: 1,
            registry_revision: 2,
        },
        dir: tempdir().unwrap(),
    };
    assert_eq!(
        number(
            &again.src,
            "SELECT count(*) FROM local_history_targets WHERE target_norm='second-current'"
        ),
        2
    );
    assert_eq!(number(&again.src,"SELECT count(*) FROM local_history_targets WHERE target_norm IN ('pending-current','first-current')"),0);
    let (a, b) = staged(&again, Choice::Retained);
    a.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE work=33 AND edition=303 AND target_norm='cross-current'"),1);
        Ok(())
    }).unwrap();
    // 手动移除产生的本作否决必须保留旧名。只允许这一条，旧名不能留在另一侧或其他历史。
    assert_clean(a.path(), &["first-current"]);
    b.read(|c| {
        assert_eq!(
            number(
                c,
                "SELECT count(*) FROM reading_denials WHERE work_id=22 AND key='first-current'"
            ),
            1
        );
        Ok(())
    })
    .unwrap();
    // WITHOUT ROWID 的辅助索引也保存主键，物理文件仅允许表和索引各有一份。
    let marker = b"first-current";
    assert_eq!(
        std::fs::read(b.path())
            .unwrap()
            .windows(marker.len())
            .filter(|w| *w == marker)
            .count(),
        2
    );
    let check = again.dir.path().join("verify-denial.db");
    Connection::open(b.path())
        .unwrap()
        .execute("VACUUM INTO ?1", [check.to_str().unwrap()])
        .unwrap();
    let copy = Connection::open(&check).unwrap();
    assert_eq!(
        copy.execute(
            "DELETE FROM reading_denials WHERE work_id=22 AND key='first-current'",
            []
        )
        .unwrap(),
        1
    );
    copy.execute_batch("VACUUM").unwrap();
    drop(copy);
    assert_clean(&check, &["first-current"]);
    assert_clean(
        b.path(),
        &["pending-current", "cross-current", "foreign-only"],
    );
    b.write(|tx| {
        assert_eq!(
            number(
                tx,
                "SELECT count(*) FROM local_history_targets WHERE work=22"
            ),
            3
        );
        assert_eq!(
            tx.execute(
                "DELETE FROM local_evidence WHERE work=22 AND ns='author' AND norm='beta'",
                []
            )?,
            1
        );
        assert_eq!(
            number(
                tx,
                "SELECT count(*) FROM local_history_targets WHERE target_norm='second-current'"
            ),
            1
        );
        assert_eq!(
            tx.execute("DELETE FROM local_history WHERE batch=1", [])?,
            1
        );
        assert_eq!(number(tx, "SELECT count(*) FROM local_history_targets"), 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn relinked_history_uses_the_current_version_even_when_the_old_root_was_removed() {
    for removed in [false, true] {
        let f = relinked(removed);
        rename_history(&f);
        let (a, b) = staged(&f, Choice::Both);
        a.read(|c| {
            assert_eq!(
                number(
                    c,
                    "SELECT count(*) FROM local_history_targets WHERE batch=2 AND work=33
            AND edition=304 AND norm='shared' AND target_norm='cross-current'"
                ),
                1
            );
            assert_eq!(
                number(
                    c,
                    "SELECT count(*) FROM local_history_targets WHERE edition=303 AND archived_batch IS NOT NULL"
                ),
                0
            );
            Ok(())
        })
        .unwrap();
        assert_clean(b.path(), &["cross-current"]);
    }
}

#[test]
fn ordinary_alias_and_personal_mapping_cannot_forge_a_target_and_bad_history_stops_preview() {
    let f = fixture();
    let dest = f.dir.path().join("untouched");
    partition::prepare_copy(&f.src, &dest).unwrap();
    let copy = Connection::open(dest.join("library.db")).unwrap();
    assert_eq!(
        number(&copy, "SELECT count(*) FROM local_history_targets"),
        0
    );
    for bad in [
        "UPDATE settings SET value='01' WHERE key GLOB 'local.renamed.*'",
        "UPDATE settings SET value='999' WHERE key GLOB 'local.renamed.*'",
        "INSERT INTO settings VALUES('local.renamed.invalid','1',0)",
    ] {
        let tx = f.src.unchecked_transaction().unwrap();
        tx.execute_batch(bad).unwrap();
        tx.commit().unwrap();
        assert!(
            partition::preview(&f.src, &f.binding, &[2]).is_err(),
            "{bad}"
        );
        assert!(
            partition::preview_copy(&f.src, &copy_manifest(&f)).is_err(),
            "{bad}"
        );
        f.src
            .execute_batch(
                "DELETE FROM settings WHERE key='local.renamed.invalid';
                             UPDATE settings SET value='1' WHERE key GLOB 'local.renamed.*'",
            )
            .unwrap();
    }
}

fn reuse(tx: &rusqlite::Transaction<'_>, name: &str) {
    let id = tags::get_or_create(tx, Ns::Author, name, 100).unwrap();
    // 22 的写入器没有阅读否决表。仅在构造升级前的旧数据时使用原版字段。
    if number(tx, "PRAGMA user_version") == 22 {
        tx.execute(
            "INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed,confidence)
          VALUES(2,?1,'manual',101,1,1)",
            [id],
        )
        .unwrap();
    } else {
        tags::add_manual(tx, WorkId(2), id, 101).unwrap();
    }
    tags::rename(tx, id, &format!("second-{name}")).unwrap();
}

fn old_22() -> (TempDir, Connection) {
    use benzi_core::db::migrate::{apply_library, library_migrations};
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..22]).unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,111,1);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'aa','A',1);
         INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'甲','甲',1,1),(2,'乙','乙',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
          VALUES(1,1,1,'a','a','folder',1,1,1,1,1,0),(2,2,1,'b','b','folder',1,1,1,1,1,0);
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
          (1,'author','alpha','alpha',1),(2,'author','manual','manual',1),(3,'author','suggest','suggest',1);
         INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed) VALUES
          (1,1,'rule',8,1),(1,2,'manual',8,1);
         INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
          VALUES(50,1,'author','suggest','suggest',0.9,'local','pending',8,8);",
    ).unwrap();
    db.execute(
        "INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
           SELECT 1,uid,revision,?1,'full','completed',1,1,?2 FROM local_options",
        [
            json!(Rules::default()).to_string(),
            json!(Counts::default()).to_string(),
        ],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO local_items(batch,work,state) VALUES(1,1,'done');
         INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm) VALUES
          (1,1,1,'aa',1,'local','artist:initial','author','alpha'),
          (1,1,1,'aa',1,'local','artist:manual','author','manual'),
          (1,1,1,'aa',1,'local','artist:suggest','author','suggest');
         INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES
          (1,1,'author','alpha','auto',1,8),(1,1,'author','suggest','pending',50,8);",
    )
    .unwrap();
    let tx = db.transaction().unwrap();
    for (id, new) in [
        (1, "first-alpha"),
        (2, "first-manual"),
        (3, "first-suggest"),
    ] {
        tags::rename(&tx, TagId(id), new).unwrap();
    }
    reuse(&tx, "alpha");
    reuse(&tx, "suggest");
    cancel_scan(&tx);
    tx.commit().unwrap();
    assert_eq!(number(&db, "PRAGMA user_version"), 22);
    assert!(db.prepare("SELECT 1 FROM local_history_targets").is_err());
    (dir, db)
}

#[test]
fn real_22_backfill_is_atomic_once_and_retains_verified_decisions_after_name_reuse() {
    use benzi_core::db::migrate::{apply_library, library_migrations};
    let (dir, mut db) = old_22();
    db.execute_batch(
        "INSERT INTO settings VALUES('local.renamed.'||json_array('author','orphan'),'999',1);
         CREATE TRIGGER fail_migration BEFORE INSERT ON schema_migrations WHEN NEW.version=23
         BEGIN SELECT RAISE(ABORT,'simulated stop'); END;",
    )
    .unwrap();
    assert!(apply_library(&mut db, dir.path(), library_migrations()).is_err());
    assert_eq!(number(&db, "PRAGMA user_version"), 22);
    assert_eq!(number(&db, "SELECT count(*) FROM schema_migrations"), 22);
    assert!(db.prepare("SELECT 1 FROM local_history_targets").is_err());
    db.execute_batch("DROP TRIGGER fail_migration").unwrap();
    apply_library(&mut db, dir.path(), library_migrations()).unwrap();
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM local_history_targets WHERE
             work=1 AND edition=1 AND target_norm='first-'||norm AND archived_batch IS NULL"
        ),
        3
    );
    assert_eq!(number(&db, "SELECT count(*) FROM local_history"), 0);
    assert_eq!(
        number(&db, "SELECT count(*) FROM local_changes WHERE protected=1"),
        2
    );
    let tx = db.transaction().unwrap();
    reuse(&tx, "manual");
    cancel_scan(&tx);
    tx.execute(
        "DELETE FROM settings WHERE value='999' AND key GLOB 'local.renamed.*'",
        [],
    )
    .unwrap();
    tx.commit().unwrap();
    let dest = dir.path().join("legacy");
    partition::prepare_copy(&db, &dest).unwrap();
    let copied = LibraryDb::open(dest).unwrap();
    copied.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_history_targets WHERE archived_batch=batch AND target_norm='first-'||norm"),3);
        assert_eq!(number(c,"SELECT count(*) FROM settings WHERE key GLOB 'local.renamed.*'"),0);
        Ok(())
    }).unwrap();
    db.execute("DELETE FROM local_history_targets WHERE norm='alpha'", [])
        .unwrap();
    drop(db);
    let reopened = LibraryDb::open(dir.path()).unwrap();
    assert_eq!(
        reopened
            .read(|c| Ok(number(c, "SELECT count(*) FROM local_history_targets")))
            .unwrap(),
        2
    );
}

#[test]
fn custom_migration_cannot_trigger_the_builtin_backfill() {
    use benzi_core::db::migrate::{apply_library, library_migrations, Migration};
    let (dir, mut db) = old_22();
    let mut steps = library_migrations()[..22].to_vec();
    let script = format!("{}\n-- custom\n", library_migrations()[22].sql);
    steps.push(Migration {
        version: 23,
        name: "partition_history",
        sql: &script,
    });
    apply_library(&mut db, dir.path(), &steps).unwrap();
    assert_eq!(number(&db, "SELECT count(*) FROM local_history_targets"), 0);
}

#[test]
fn an_old_id_alone_cannot_backfill_a_manual_relation_or_veto() {
    use benzi_core::db::migrate::{apply_library, library_migrations};
    for change in [
        "UPDATE work_tags SET source='manual',created_at=100 WHERE tag_id=1",
        "DELETE FROM work_tags WHERE tag_id=1;INSERT INTO tag_vetoes VALUES(1,1,100)",
    ] {
        let (dir, mut db) = old_22();
        db.execute_batch(change).unwrap();
        apply_library(&mut db, dir.path(), library_migrations()).unwrap();
        assert_eq!(
            number(
                &db,
                "SELECT count(*) FROM local_history_targets WHERE norm='alpha'"
            ),
            0
        );
        let dest = dir.path().join("uncertain");
        assert!(partition::prepare_copy(&db, &dest).is_err());
        assert!(!dest.exists());
    }
}

#[test]
fn rename_and_merge_rollback_cannot_leave_a_binding_or_transfer_an_unrelated_name() {
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tags::rename(&tx, TagId(1), "rolled-back").unwrap();
    tags::merge(&tx, TagId(2), TagId(4)).unwrap();
    assert_eq!(number(&tx, "SELECT count(*) FROM local_history_targets"), 3);
    tx.rollback().unwrap();
    assert_eq!(
        number(&f.src, "SELECT count(*) FROM local_history_targets"),
        0
    );
    assert_eq!(text(&f.src, "SELECT name FROM tags WHERE id=1"), "alpha");
    let tx = f.src.unchecked_transaction().unwrap();
    tx.execute(
        "INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm)
                VALUES(1,22,202,'bb',1,'local','artist:initial','author','alpha','artist','initial')",
        [],
    )
    .unwrap();
    // 作品 22 本来就有 edited。作品 11 把 alpha 合并到 edited 不能反过来保护作品 22。
    tags::merge(&tx, TagId(1), TagId(4)).unwrap();
    cancel_scan(&tx);
    tx.commit().unwrap();
    let dest = f.dir.path().join("unrelated-copy");
    partition::prepare_copy(&f.src, &dest).unwrap();
    let first = Connection::open(dest.join("library.db")).unwrap();
    assert_eq!(
        number(
            &first,
            "SELECT count(*) FROM local_history_targets WHERE norm='alpha' AND work=11"
        ),
        1
    );
    assert_eq!(
        number(
            &first,
            "SELECT count(*) FROM local_history_targets WHERE norm='alpha' AND work=22"
        ),
        0
    );
    let (_, moved) = staged(&f, Choice::Both);
    assert_eq!(
        moved
            .read(|c| Ok(number(
                c,
                "SELECT count(*) FROM local_history_targets WHERE norm='alpha'"
            )))
            .unwrap(),
        0
    );
    let again = f.dir.path().join("split-copy");
    moved.read(|c| partition::prepare_copy(c, &again)).unwrap();
    let copy = Connection::open(again.join("library.db")).unwrap();
    assert_eq!(
        number(
            &copy,
            "SELECT count(*) FROM local_history_targets WHERE norm='alpha'"
        ),
        0
    );
}

#[test]
fn binding_follows_normalized_key_only_and_never_moves_to_new_owners_or_another_raw() {
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tags::rename(&tx, TagId(2), "new-name").unwrap();
    for assignment in ["batch=3", "work=11", "edition=303"] {
        assert!(tx
            .execute(
                &format!(
                    "UPDATE local_evidence SET {assignment}
            WHERE batch=1 AND work=22 AND edition=202 AND ns='author' AND norm='beta'"
                ),
                []
            )
            .is_err());
    }
    tx.execute_batch(
        "UPDATE local_evidence SET norm='new-name' WHERE work=22 AND ns='author' AND norm='beta';
         UPDATE local_evidence SET norm=json_array(raw,json_array('author','new-name'))
          WHERE work=22 AND ns='' AND raw='artist:synonym';",
    )
    .unwrap();
    assert_eq!(
        number(
            &tx,
            "SELECT count(*) FROM local_history_targets t
        JOIN local_evidence e USING(batch,work,edition,ns,norm) WHERE t.target_norm='new-name'
        AND (e.norm='new-name' OR (e.ns='' AND json_extract(e.norm,'$[1][1]')='new-name'))"
        ),
        2
    );
    tx.execute(
        "UPDATE local_evidence SET raw='artist:replacement' WHERE work=22 AND norm='new-name'",
        [],
    )
    .unwrap();
    assert_eq!(
        number(
            &tx,
            "SELECT count(*) FROM local_history_targets WHERE target_norm='new-name'"
        ),
        1
    );
    assert_eq!(
        number(
            &tx,
            "SELECT count(*) FROM local_history_targets WHERE ns='' AND target_norm='new-name'"
        ),
        1
    );
    assert!(!tx
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .exists([])
        .unwrap());
}

fn change(
    db: &LibraryDb,
    uid: &str,
    id: i64,
    name: &str,
    token: Option<&str>,
) -> Result<Value, benzi_core::error::DbError> {
    let args = json!({"libraryUid":uid,"tagId":id,"oldName":"beta","oldNamespace":"author",
        "namespace":"author","name":name,"token":token});
    let (plan, _) = mapping::change(
        db,
        serde_json::from_value(args).unwrap(),
        std::sync::Arc::new(Dictionary::default()),
    )?;
    Ok(json!(plan))
}

#[test]
fn vocabulary_collision_preserves_both_raw_synonyms_and_the_existing_target() {
    let f = fixture();
    drop(f.src);
    let db = LibraryDb::open(f.dir.path()).unwrap();
    let uid = &f.binding.uid;
    let preview = change(&db, uid, 2, "edited", None).unwrap();
    assert_eq!(preview["rawTags"].as_array().unwrap().len(), 2);
    change(&db, uid, 2, "edited", preview["token"].as_str()).unwrap();
    db.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_history_targets t JOIN local_evidence e
            USING(batch,work,edition,ns,norm) WHERE e.ns='' AND t.target_norm='edited'
            AND e.raw IN ('artist:moved-only-marker','artist:synonym') AND json_extract(e.norm,'$[0]')=e.raw
            AND json_extract(e.norm,'$[1][1]')='edited'"),2);
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence WHERE work=22 AND norm='edited' AND raw='artist:edited'"),1);
        assert!(!c.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    }).unwrap();
}

#[test]
fn vocabulary_reusing_a_name_cannot_steal_an_existing_manual_binding() {
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tags::rename(&tx, TagId(2), "held").unwrap();
    let reused = tags::get_or_create(&tx, Ns::Author, "beta", 30).unwrap();
    tags::add_manual(&tx, WorkId(22), reused, 31).unwrap();
    cancel_scan(&tx);
    tx.commit().unwrap();
    drop(f.src);
    let db = LibraryDb::open(f.dir.path()).unwrap();
    let uid = &f.binding.uid;
    let preview = change(&db, uid, reused.0, "unrelated-name", None).unwrap();
    assert_eq!(preview["rawTags"].as_array().unwrap().len(), 2);
    let before = local_import::status(&db).unwrap();
    let error = change(
        &db,
        uid,
        reused.0,
        "unrelated-name",
        preview["token"].as_str(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        benzi_core::error::DbError::Conflict("本作原词已对应另一个手改标签，请核对后再修改")
    ));
    assert_eq!(local_import::status(&db).unwrap(), before);
    db.read(|c| {
        assert_eq!(tags::get(c, reused)?.name, "beta");
        assert_eq!(
            number(
                c,
                "SELECT count(*) FROM local_history_targets WHERE work=22 AND target_norm='held'"
            ),
            2
        );
        assert_eq!(
            number(
                c,
                "SELECT count(*) FROM local_evidence WHERE work=22 AND norm='beta'"
            ),
            1
        );
        assert_eq!(
            number(
                c,
                "SELECT count(*) FROM settings WHERE value LIKE '%unrelated-name%'"
            ),
            0
        );
        Ok(())
    })
    .unwrap();
}
