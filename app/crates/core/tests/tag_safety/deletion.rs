use super::*;
use benzi_core::{
    db::repo::tags::deletion::{self, Preview},
    reading_tags::{self, policy},
};
use rusqlite::types::Value;
use std::collections::BTreeMap;

#[path = "anomalies.rs"]
mod anomalies;
#[path = "references.rs"]
mod references;
#[path = "tracking.rs"]
mod tracking;

impl Fixture {
    pub(super) fn preview(&self, choice: selections::Choice) -> Result<Preview, DbError> {
        self.db
            .read(|db| deletion::preview(db, &Dictionary::default(), choice))
    }
    fn delete(&self, preview: Preview) -> Result<(), DbError> {
        self.db
            .write(move |tx| deletion::delete(tx, &Dictionary::default(), preview))
    }
    fn others(&self) -> BTreeMap<String, Vec<Vec<Value>>> {
        self.db
            .read(|db| {
                let mut tables = BTreeMap::new();
                let mut stmt = db.prepare("SELECT name FROM sqlite_schema WHERE type='table'")?;
                let names = stmt.query_map([], |row| row.get::<_, String>(0))?;
                for name in names {
                    let name = name?;
                    let sql = match name.as_str() {
                        "tags" => "SELECT * FROM tags WHERE id<>2".to_owned(),
                        "reading_targets" => {
                            "SELECT * FROM reading_targets WHERE tag_id<>2".to_owned()
                        }
                        "reading_policy" => {
                            "SELECT singleton,mode,authorized FROM reading_policy".to_owned()
                        }
                        _ => format!("SELECT * FROM {name}"),
                    };
                    let mut stmt = db.prepare(&sql)?;
                    let n = stmt.column_count();
                    let rows = stmt.query_map([], |row| (0..n).map(|i| row.get(i)).collect())?;
                    tables.insert(name, rows.collect::<rusqlite::Result<_>>()?);
                }
                Ok(tables)
            })
            .unwrap()
    }
}

#[test]
fn delete_only_the_unused_tag_empty_identity_and_one_policy_revision_then_restore() {
    let source = tempdir().unwrap();
    let sample = source.path().join("synthetic.txt");
    fs::write(&sample, "合成来源").unwrap();
    let f = fixture();
    f.sql("INSERT INTO smart_collections(name,query,position,created_at,updated_at)
           VALUES('其他','{\"version\":2,\"includeTags\":[1],\"tagNames\":{\"1\":\"旅行\"}}',5,4,4);");
    let original = target(&f.db, f.tag);
    let package = f.backup();
    let previous = f.db.read(policy::revision).unwrap();
    let before = f.revision();
    let others = f.others();
    let choice = f.choice();
    let preview = f.preview(choice.clone()).unwrap();
    assert_eq!(f.revision(), before);
    f.delete(preview).unwrap();
    assert_eq!(f.db.read(policy::revision).unwrap(), previous + 1);
    assert_eq!(f.others(), others);
    f.db.read(|db| {
        assert!(matches!(tags::get(db, f.tag), Err(DbError::NotFound)));
        assert!(!db
            .prepare("SELECT 1 FROM reading_targets WHERE tag_id=2")?
            .exists([])?);
        assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
        Ok(())
    })
    .unwrap();
    let id =
        f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "旅行", 3))
            .unwrap();
    assert_eq!(id, f.tag);
    assert_ne!(target(&f.db, id).1, original.1);
    assert!(f.preview(choice.clone()).is_err());
    assert!(f.add(&choice, &[1, 2]).is_err());
    let (restored, _dir) = f.restore(&package);
    assert_eq!(target(&restored, id), original);
    assert!(restored
        .read(|db| deletion::preview(db, &Dictionary::default(), choice))
        .is_err());
    assert_eq!(fs::read_to_string(&sample).unwrap(), "合成来源");
    assert_eq!(fs::read_dir(source.path()).unwrap().count(), 1);
}

#[test]
fn same_number_reuse_rename_roundtrip_or_failed_transaction_never_permits_stale_delete() {
    let f = fixture();
    let plan = f.preview(f.choice()).unwrap();
    let before = f.revision();
    let failure: Result<(), _> = f.db.write(move |tx| {
        deletion::delete(tx, &Dictionary::default(), plan)?;
        Err(DbError::Conflict("模拟提交失败"))
    });
    assert!(matches!(failure, Err(DbError::Conflict("模拟提交失败"))));
    assert_eq!(f.revision(), before);
    for sql in [
        "UPDATE tags SET name='临时',name_norm='临时' WHERE id=2;
         UPDATE tags SET name='旅行',name_norm='旅行' WHERE id=2",
        "DELETE FROM tags WHERE id=2;
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(2,'content','旅行','旅行',3)",
        "UPDATE reading_targets SET identity='abcdabcdabcdabcdabcdabcdabcdabcd' WHERE tag_id=2",
    ] {
        let plan = f.preview(f.choice()).unwrap();
        f.sql(sql);
        let before = f.revision();
        assert!(f.delete(plan).is_err(), "{sql}");
        assert_eq!(f.revision(), before);
    }
    let other = fixture();
    let before = other.revision();
    assert!(other.delete(f.preview(f.choice()).unwrap()).is_err());
    assert_eq!(other.revision(), before);
}

fn blocks(sql: &str, reason: &str) {
    let f = fixture();
    let choice = f.choice();
    let preview = f.preview(choice.clone()).unwrap();
    f.sql(sql);
    let before = f.revision();
    let check = |error: DbError| {
        assert!(
            matches!(error, DbError::Conflict(msg) if msg.contains(reason)),
            "{reason} / {error:?} / {sql}"
        );
        assert_eq!(f.revision(), before, "{sql}");
    };
    check(f.preview(choice).err().expect(sql));
    check(f.delete(preview).expect_err(sql));
}

#[test]
fn direct_references_settings_and_name_only_decisions_block_preflight_and_commit() {
    for (sql, reason) in [
        ("INSERT INTO work_tags VALUES(2,2,'rule',0.9,1,9)", "作品使用"),
        ("INSERT INTO tag_vetoes VALUES(2,2,9)", "移除"),
        ("INSERT INTO ad_signatures(hash,group_tag_id,created_at) VALUES(42,2,1)", "广告"),
        ("UPDATE reading_targets SET favorite=1 WHERE tag_id=2", "偏好"),
        ("UPDATE reading_targets SET silenced=1 WHERE tag_id=2", "偏好"),
        ("UPDATE reading_targets SET next_prompt=10 WHERE tag_id=2", "偏好"),
        ("INSERT INTO reading_denials(work_id,namespace,key,tag_id) VALUES(2,'other','other',2)", "否决"),
        ("INSERT INTO reading_denials(work_id,namespace,key) VALUES(2,'content','旅行')", "否决"),
        ("INSERT INTO reading_blocks(tag_id,namespace,key) VALUES(2,'other','other')", "屏蔽"),
        ("INSERT INTO reading_blocks(namespace,key) VALUES('content','旅行')", "屏蔽"),
        ("INSERT INTO reading_blocks(namespace,key) VALUES('other','other');
          INSERT INTO reading_block_keys VALUES(1,'other','旅行')", "屏蔽"),
        ("INSERT INTO reading_keys VALUES(1,1,'content','旅行')", "学习"),
        ("INSERT INTO tag_aliases VALUES(9,'出行','出行','content',' 旅行 ',1,1)", "别名"),
        ("INSERT INTO tag_aliases VALUES(9,'旅行','旅行',NULL,NULL,1,1)", "别名"),
        ("INSERT INTO settings VALUES('local.renamed.[\"content\",\"曾用名\"]','2',1)", "旧名"),
        ("INSERT INTO settings VALUES('local.renamed.[\"content\",\"旅行\"]','1',1)", "旧名"),
        ("INSERT INTO settings VALUES('local.mapping.[\"other\",\"trip\"]','{\"rawTag\":\"other:trip\",\"action\":\"map\",\"namespace\":\"content\",\"name\":\"旅行\"}',1)", "原词"),
        ("INSERT INTO settings VALUES('local.mapping.[\"\",\"trip\"]','{\"rawTag\":\"trip\",\"action\":\"block\",\"namespace\":\"content\",\"name\":\"旅行\"}',1)", "原词"),
        ("INSERT INTO online_tag_prefs VALUES('other','旅行','skip')", "原词"),
        ("INSERT INTO online_tags VALUES('other','旅行',NULL,2)", "原词"),
    ] {
        blocks(sql, reason);
    }
    for state in ["pending", "rejected"] {
        blocks(&format!("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
                VALUES(2,'content','旅行','旅行',1,'title','{state}',1,1)"), "建议");
    }
}

const BATCH: &str = "INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,counts)
    SELECT 1,uid,1,'{\"archives\":false,\"author\":\"pending\",\"circle\":\"pending\",\"ip\":\"pending\",
    \"character\":\"pending\",\"language\":\"pending\",\"content\":\"pending\",\"attribute\":\"pending\"}',
    'manual','undone',1,'{}' FROM local_options;
    INSERT INTO local_items(batch,work) VALUES(1,2);";

#[test]
fn archived_inactive_observed_renamed_and_undo_history_is_never_cleaned_up() {
    for (row, reason) in [
        ("INSERT INTO local_changes VALUES(1,2,'content','其他','auto',2,1,1)", "导入批次"),
        ("INSERT INTO local_changes VALUES(1,2,'content','旅行','pending',8,1,1)", "导入历史"),
        ("INSERT INTO local_evidence VALUES(1,2,3,'x',1,'file',NULL,'other:x','content','旅行',-1,'other','x')", "导入历史"),
        ("INSERT INTO local_evidence VALUES(1,2,3,'x',1,'file',NULL,'other:x','','[\"other:x\",[\"content\",\"旅行\"]]',0,'other','x')", "导入历史"),
        ("INSERT INTO local_evidence VALUES(1,2,3,'x',1,'file',NULL,'other:x','content','其他',0,'other','x');
          INSERT INTO local_history VALUES(1);
          INSERT INTO local_history_targets VALUES(1,2,3,'content','其他','content','旅行',1)", "导入历史"),
        ("INSERT INTO local_evidence VALUES(1,2,3,'x',1,'file',NULL,'other:x','','损坏',0,'other','x')", "可靠核实"),
        ("INSERT INTO local_changes VALUES(1,2,'content','其他','unknown',2,1,1)", "可靠核实"),
    ] {
        blocks(&format!("{BATCH}{row}"), reason);
    }
}

#[test]
fn raw_collection_ids_deleted_markers_and_invalid_snapshots_block_even_when_decode_hides_them() {
    for query in [
        r#"{"version":2,"includeTags":[2],"tagNames":{"2":"旅行"}}"#,
        r#"{"version":2,"excludeTags":[2],"tagNames":{"2":"旧标签"},"deletedTags":{"2":1}}"#,
        r#"{"version":2,"tagNames":{"2":"旧标题"}}"#,
        r#"{"version":2,"deletedTags":{"2":1}}"#,
        r#"{"version":2,"includeTags":[2],"includeTags":[]}"#,
        r#"{"version":2,"includeTags":["2"]}"#,
        r#"{"version":2,"tagNames":{"02":"旧标题"}}"#,
        r#"{"version":3}"#,
        r#"{"version":2,"unknown":true}"#,
        "非 JSON",
    ] {
        blocks(
            &format!("UPDATE smart_collections SET query='{query}' WHERE id=1"),
            "合集",
        );
    }
    for sql in [
        "INSERT INTO settings VALUES('local.renamed.invalid','002',1)",
        "INSERT INTO settings VALUES('local.mapping.bad','{}',1)",
        "INSERT INTO settings VALUES('local.mapping.bad','not json',1)",
        "INSERT INTO tag_aliases VALUES(99,'空写法','空写法','content','   ',2,2)",
    ] {
        blocks(sql, "可靠核实");
    }
}

fn actor(f: &Fixture) -> reading_tags::Access {
    let identity = reading_tags::Identity {
        library_uid: f.uid.clone(),
        generation: 1,
        selection: 1,
        scope: "test".to_owned(),
        role: reading_tags::Role::Desktop,
    };
    reading_tags::Access::bind(move || Ok(identity.clone()), policy::Threshold::default()).unwrap()
}

#[test]
fn reading_favorite_receipts_still_reference_target_after_the_preference_is_cleared() {
    let f = fixture();
    let actor = actor(&f);
    for value in [true, false] {
        let revision =
            f.db.read(|db| reading_tags::management(db, &actor))
                .unwrap()
                .revision;
        reading_tags::configure(
            &f.db,
            &actor,
            reading_tags::Change {
                operation_id: format!("favorite-{value}"),
                revision,
                command: policy::Command::Favorite { tag: 2, value },
            },
        )
        .unwrap();
    }
    let before = f.revision();
    assert!(
        matches!(f.preview(f.choice()),Err(DbError::Conflict(reason)) if reason.contains("历史选择"))
    );
    assert_eq!(f.revision(), before);
}

#[test]
fn reading_receipts_preserve_target_ids_identities_pending_and_name_keys_even_for_inactive_work() {
    const ID: &str = "0123456789abcdef0123456789abcdef";
    let request = serde_json::json!({"operation_id":"choose","revision":ID,
        "action":{"Select":{"action":"Add","ids":["row"]}}});
    let sql = |request: &str, evidence: &str| {
        format!("INSERT INTO reading_receipts VALUES('choose',1,'{ID}',88,'{request}',{evidence},'{ID}',0)")
    };
    for row in [
        serde_json::json!(["row", 2, ID, [], [2], []]),
        serde_json::json!(["row", null, null, [["content", "旅行"]], [2], []]),
        serde_json::json!(["row",null,null,[],[2],[{"id":19,"namespace":"content","name":"旅行","origin":"local","provider":null,"alias":null,"state":"pending","updated_at":0}]]),
    ] {
        let data = serde_json::json!({"base":ID,"editions":[],"rows":[row],"prompts":[]});
        blocks(&sql(&request.to_string(), &format!("'{data}'")), "历史选择");
    }
    let prompt = format!(
        "json_object('base','{ID}','editions',json_array(),'rows',json_array(),
        'prompts',json_array((SELECT identity FROM reading_targets WHERE tag_id=2)))"
    );
    blocks(&sql(&request.to_string(), &prompt), "历史选择");
    let response = serde_json::json!({"operation_id":"choose","revision":ID,
        "action":{"Respond":{"original":"previous","tag":2,"answer":"Later"}}});
    blocks(&sql(&response.to_string(), "'{}'"), "历史选择");
    blocks(&sql(&request.to_string(), "'malformed'"), "无法核实阅读");
    blocks(
        &sql(&request.to_string(), "'{\"unknown\":true}'"),
        "无法核实阅读",
    );
    blocks(
        &format!(
            r#"INSERT INTO reading_receipts VALUES('choose',1,'{ID}',0,
      '{{"operation_id":"choose","revision":"{ID}","command":{{"Favorite":{{"tag":2,"tag":1,"value":true}}}}}}',
      '{ID}','{ID}',0)"#
        ),
        "无法核实阅读",
    );
}

const ROOT: &str = "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,0);
    INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'合成','合成',0);";

#[test]
fn unrelated_real_reading_receipt_and_synthetic_source_are_unchanged() {
    use benzi_core::{
        local_import,
        local_metadata::{Mode, Rules},
    };
    let f = fixture();
    let actor = actor(&f);
    let mount = tempdir().unwrap();
    let root = mount.path().join("合成").join("册");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("001.jpg"), b"synthetic").unwrap();
    fs::write(
        root.join("ComicInfo.xml"),
        "<ComicInfo><Tags>other:星空</Tags><PageCount>1</PageCount></ComicInfo>",
    )
    .unwrap();
    let tree = || {
        let mut rows: Vec<_> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                (
                    path.clone(),
                    fs::metadata(&path).unwrap().modified().unwrap(),
                    fs::read(path).unwrap(),
                )
            })
            .collect();
        rows.sort();
        rows
    };
    let original = tree();
    f.sql(&format!("{ROOT}
        INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        VALUES(2,1,'册','册','folder',0,1,1,0,0,1);"));
    local_import::save(
        &f.db,
        &f.uid,
        true,
        false,
        Rules {
            content: Mode::Auto,
            ..Default::default()
        },
        true,
    )
    .unwrap();
    let dict = std::sync::Arc::new(Dictionary::default());
    let path = mount.path().to_owned();
    let view =
        f.db.read(|db| reading_tags::read(db, &actor, WorkId(2), &dict, |_| Some(path.clone())))
            .unwrap();
    let id = view
        .candidates
        .iter()
        .find(|item| item.name == "星空")
        .unwrap()
        .id
        .clone();
    let outcome = reading_tags::submit(
        &f.db,
        &actor,
        WorkId(2),
        reading_tags::Submission {
            operation_id: "choose-2".to_owned(),
            revision: view.revision,
            action: reading_tags::Operation::Select {
                action: reading_tags::Action::Add,
                ids: vec![id],
            },
        },
        dict,
        move |_| Some(path.clone()),
    )
    .unwrap();
    assert!(matches!(outcome.applied, reading_tags::Applied::Committed));
    let before = f.others();
    assert_eq!(before["reading_receipts"].len(), 1);
    f.delete(f.preview(f.choice()).unwrap()).unwrap();
    assert_eq!(f.others(), before);
    assert_eq!(tree(), original);
}

#[test]
fn explicit_folder_rules_and_descendants_are_references_even_without_works() {
    for (ns, label, path, meaning, value) in [
        (Ns::Personal, "常看", "书架", "personal_tag", Some(" 常看 ")),
        (Ns::Personal, "常看", "书架", "topic_container", None),
        (Ns::Author, "画师", "［画师］ 作品", "series", None),
        (Ns::Circle, "社团", "社团 (画师)", "author", None),
        (Ns::Source, "合成", "", "event", None),
        (Ns::Type, "画集", "０２．画集", "type", None),
        (Ns::Attribute, "单本", "单行本", "single", None),
    ] {
        let f = fixture();
        f.sql(ROOT);
        f.db.write(move |tx| tags::get_or_create(tx, ns, label, 3))
            .unwrap();
        let choice = f
            .page(Some(ns), Some(label), None, 10)
            .unwrap()
            .items
            .remove(0)
            .choice;
        let preview = f.preview(choice.clone()).unwrap();
        f.db.write(move |tx| {
            tx.execute(
                "INSERT INTO folder_rules VALUES(1,1,?,?,?,'manual',1)",
                rusqlite::params![path, meaning, value],
            )?;
            tx.execute_batch(
                "INSERT INTO dirs(root_id,rel_path,mtime_ns,kind,seen_scan_id)
                VALUES(1,'书架/常看/分组',1,'category',1);",
            )?;
            Ok(())
        })
        .unwrap();
        let before = f.revision();
        for error in [f.preview(choice).err(), f.delete(preview).err()] {
            assert!(
                matches!(error,Some(DbError::Conflict(msg)) if msg.contains("文件夹")),
                "{meaning} {error:?}"
            );
        }
        assert_eq!(f.revision(), before);
    }
}

#[test]
fn only_trusted_schema_and_enforced_references_allow_deletion() {
    for sql in [
        "CREATE TABLE future_rules(tag_id INTEGER)",
        "CREATE TRIGGER unexpected AFTER DELETE ON tags BEGIN UPDATE works SET title='unexpected'; END",
        "DROP TRIGGER reading_target_deleted",
        "PRAGMA user_version=25",
    ] {
        let f = fixture();
        let choice = f.choice();
        let preview = f.preview(choice.clone()).unwrap();
        let original = target(&f.db,f.tag);
        f.sql(sql);
        assert!(f.preview(choice).is_err(),"{sql}");
        assert!(f.delete(preview).is_err(),"{sql}");
        assert_eq!(target(&f.db,f.tag),original);
        f.db.read(|conn| {
            assert!(!conn.prepare("SELECT 1 FROM works WHERE title='unexpected'")?.exists([])?);
            Ok(())
        }).unwrap();
    }
    let f = fixture();
    let choice = f.choice();
    let conn = Connection::open(f.dir.path().join("library.db")).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    assert!(deletion::preview(&conn, &Dictionary::default(), choice.clone()).is_err());
    conn.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA recursive_triggers=ON; PRAGMA temp_store=MEMORY;",
    )
    .unwrap();
    deletion::preview(&conn, &Dictionary::default(), choice.clone()).unwrap();
    conn.execute_batch("CREATE TEMP TABLE tag_vetoes(work_id INTEGER,tag_id INTEGER)")
        .unwrap();
    assert!(deletion::preview(&conn, &Dictionary::default(), choice.clone()).is_err());
    conn.execute_batch("DROP TABLE temp.tag_vetoes; CREATE TEMP TRIGGER unexpected AFTER DELETE ON main.tags BEGIN SELECT 1; END").unwrap();
    assert!(deletion::preview(&conn, &Dictionary::default(), choice).is_err());
}

#[test]
fn adding_a_reference_while_delete_is_queued_forces_commit_to_recheck() {
    let f = fixture();
    let plan = f.preview(f.choice()).unwrap();
    let (send, ready) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            f.db.write(move |tx| {
                tx.execute("INSERT INTO tag_vetoes VALUES(2,2,123)", [])?;
                send.send(()).unwrap();
                wait.recv_timeout(std::time::Duration::from_secs(15))
                    .unwrap();
                Ok(())
            })
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(15))
            .unwrap();
        let confirm = scope.spawn(|| f.delete(plan));
        release.send(()).unwrap();
        holder.join().unwrap().unwrap();
        assert!(
            matches!(confirm.join().unwrap(),Err(DbError::Conflict(message)) if message.contains("移除"))
        );
    });
    f.db.read(|db| {
        assert!(tags::is_vetoed(db, WorkId(2), f.tag)?);
        assert_eq!(tags::get(db, f.tag)?.work_count, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn racing_delete_and_manual_writes_cannot_erase_a_new_association_or_recreate_a_missing_tag() {
    for ids in [&[1][..], &[1, 2]] {
        let f = fixture();
        let choice = f.choice();
        let plan = f.preview(choice.clone()).unwrap();
        let go = std::sync::Barrier::new(2);
        let (deleted, added) = std::thread::scope(|scope| {
            let remove = scope.spawn(|| {
                go.wait();
                f.delete(plan)
            });
            go.wait();
            let result = f.add(&choice, ids);
            (remove.join().unwrap().is_ok(), result.is_ok())
        });
        assert_ne!(deleted, added);
        f.db.read(|db| {
            if deleted {
                assert!(matches!(tags::get(db, f.tag), Err(DbError::NotFound)));
                assert!(!db
                    .prepare("SELECT 1 FROM work_tags WHERE tag_id=2")?
                    .exists([])?);
            } else {
                assert_eq!(tags::get(db, f.tag)?.work_count, ids.len() as i64);
            }
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn dynamic_collection_text_is_not_an_id_or_an_exact_name_reference() {
    use benzi_core::db::repo::collections;
    let f = fixture();
    let id = f.db.write(|tx| collections::create(tx, "动态文本", serde_json::json!({
        "includeTags":[1], "excludeTags":[], "text":"tag:旅行 content:旅行 -旅行 2", "expandAliases":true
    }), 4)).unwrap();
    let before = f.others();
    f.delete(f.preview(f.choice()).unwrap()).unwrap();
    assert_eq!(f.others(), before);
    let collection =
        f.db.read(collections::list)
            .unwrap()
            .into_iter()
            .find(|c| c.id == id)
            .unwrap();
    assert_eq!(collection.query["text"], "tag:旅行 content:旅行 -旅行 2");
    assert_eq!(collection.query["includeTags"], serde_json::json!([1]));
    assert_eq!(collection.tags[0].namespace, Ns::Personal);
    assert!(collection.missing_tags.is_empty());
}

#[test]
fn scoped_batch_exclusions_are_checked_without_interpreting_work_ids_as_tag_ids() {
    let scoped = |raw: &str| {
        let scope = benzi_core::local_import::Selection {
            work_ids: [2].into(),
            excluded_raw_tags: [raw.to_owned()].into(),
            ..Default::default()
        };
        let rules = serde_json::json!({"rules": benzi_core::local_metadata::Rules::default(), "selection":scope});
        format!("{BATCH} UPDATE local_batches SET rules='{rules}';")
    };
    blocks(&scoped("other:旅行"), "导入历史");
    blocks(
        &format!("{BATCH} UPDATE local_batches SET rules='{{\"unknownTag\":2}}'"),
        "可靠核实",
    );
    let f = fixture();
    f.sql(&scoped("other:星空"));
    let before = f.others();
    f.delete(f.preview(f.choice()).unwrap()).unwrap();
    assert_eq!(f.others(), before);
}
