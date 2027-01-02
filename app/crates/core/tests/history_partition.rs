//! 只使用临时合成库。覆盖完整暂存入口、真实的撤销、词库和来源读取，不运行网络或设备服务。
use benzi_core::{
    db::{
        partition::{self, Binding, Choice, Decision},
        registration,
        repo::WorkId,
        LibraryDb,
    },
    local_import::{self, Counts},
    local_metadata::{mapping, Mode, Rules},
    online::{self, Dictionary},
    plugins,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;
use tempfile::{tempdir, TempDir};

#[path = "history_partition/targets.rs"]
mod targets;

struct Source {
    src: Connection,
    binding: Binding,
    dir: TempDir,
}

fn number(db: &Connection, sql: &str) -> i64 {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn text(db: &Connection, sql: &str) -> String {
    db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn fixture() -> Source {
    let dir = tempdir().unwrap();
    // 正常启动先完成搜索键回填，再允许用户导入。避免把旧版首次回填误当成拆分导致的手改。
    drop(LibraryDb::open(dir.path()).unwrap());
    let src = Connection::open(dir.path().join("library.db")).unwrap();
    let uid = registration::identity(&src).unwrap();
    let binding = Binding {
        uid,
        generation: 1,
        registry_revision: 1,
    };
    src.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO meta VALUES('data_generation','1'),('private','synthetic-session-marker');
         INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,111,1);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'aa','A',1),(2,1,'bb','B',1);
         INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(11,'甲','甲',1,1),(22,'乙','乙',1,1),(33,'双','双',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
          VALUES(101,11,1,'a','a','folder',1,1,1,1,1,0),(202,22,2,'b','b','folder',1,1,1,1,1,0),
              (303,33,1,'c','c','folder',1,1,1,1,1,0),(304,33,2,'d','d','folder',1,1,1,1,1,0);
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'author','alpha','alpha',1),
              (2,'author','beta','beta',1),(3,'author','shared','shared',1),(4,'author','edited','edited',1),(5,'author','veto','veto',1);
         INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed) VALUES
              (11,1,'rule',8,1),(22,2,'rule',8,1),(22,4,'manual',9,1),(33,3,'rule',8,1);
         INSERT INTO tag_vetoes VALUES(33,5,1);
         INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at) VALUES
              (501,11,'author','park','park',0.9,'local','pending',8,8),
              (502,22,'author','review','review',0.9,'local','pending',8,8),
              (503,33,'author','maybe','maybe',0.9,'local','pending',8,8),
              (504,33,'author','refusal','refusal',0.9,'filename','rejected',8,8),
              (505,22,'author','old','old',0.9,'online','rejected',8,8),
              (604,22,'author','deleted','deleted',0.9,'online','pending',8,8);
         DELETE FROM tag_suggestions WHERE id=604;
         INSERT INTO work_online_refs VALUES(11,'hitomi','99',NULL,1),
              (22,'eh','42',json_object('token','abcdef0123','hidden','synthetic-session-marker'),1),
              (33,'chaika','45',json_object('token','synthetic-session-marker'),1);
         INSERT INTO remote_sessions(token_hash,device_name,created_at,last_seen_at,expires_at)
              VALUES(zeroblob(32),'synthetic-session-marker',1,1,7);
         INSERT INTO tag_aliases(id,pattern,pattern_norm,namespace,name,created_at,updated_at)
              VALUES(7,'old-alpha','old-alpha','author','alpha',1,1);
         INSERT INTO online_tags VALUES('artist','old-alpha',7,10),('artist','unassigned-raw-marker',NULL,8),
              ('artist','favorite',NULL,2);
         INSERT INTO online_tag_prefs VALUES('artist','favorite','favorite'),('artist','skip','skip');
         INSERT INTO gloss_cache VALUES('synthetic-session-marker','gloss',1);
         INSERT INTO settings VALUES
           ('local.renamed.'||json_array('author','early'),'1',1),
           ('local.mapping.'||json_array('artist','specific'),json_object('rawTag','artist:specific','action','map','namespace','author','name','alpha'),1),
           ('plugins.config','synthetic-session-marker',1),('remote.enabled','true',1),('Remote.secret','synthetic-session-marker',1),
           ('online.enabled','true',1),('library.index_copy','true',1),('backup.config','synthetic-session-marker',1),
           ('gloss.enabled','true',1),('suggest.auto_accept',json_array('author'),1),('index.restore.2','synthetic-session-marker',1);
         INSERT INTO jobs(id,kind,state,resource,priority,created_at,updated_at,payload,checkpoint)
              VALUES(7,'local_import','failed','cpu',3,1,1,'synthetic-session-marker','synthetic-session-marker');",
    ).unwrap();
    let rules = Rules {
        author: Mode::Auto,
        ..Rules::default()
    };
    src.execute("UPDATE local_options SET enabled=1,on_scan=1,auto_confirmed=1,rules=?1,watermark=202,revision=5",
        [json!(rules).to_string()]).unwrap();
    let selection = json!({"rules":rules, "selection":{
        "libraryUid":binding.uid,"rootId":null,"directory":null,"recursive":true,
        "workIds":[11,22,33],"excludedRawTags":["synthetic-session-marker"]}});
    for (id, root, scope, state, total, snapshot) in [
        (1, None, "full", "partial", 3, selection),
        (2, Some(2), "scan", "completed", 1, json!(rules)),
        (3, Some(2), "scan", "partial_undo", 1, json!(rules)),
    ] {
        src.execute(
            "INSERT INTO local_batches(id,uid,revision,rules,root_id,scope,state,created_at,total,counts,job_id)
             VALUES(?1,?2,5,?3,?4,?5,?6,8,?7,?8,7)",
            params![id,binding.uid,snapshot.to_string(),root,scope,state,total,json!(Counts::default()).to_string()],
        ).unwrap();
    }
    for (batch, work, failed) in [(1, 11, 0), (1, 22, 1), (1, 33, 0), (2, 33, 0), (3, 22, 0)] {
        let counts = Counts {
            checked: 1,
            valid: 1,
            failed,
            ..Counts::default()
        };
        src.execute(
            "INSERT INTO local_items(batch,work,state,counts,stamp,attempts)
             VALUES(?1,?2,?3,?4,'synthetic-session-marker',2)",
            params![
                batch,
                work,
                if failed == 1 { "failed" } else { "done" },
                json!(counts).to_string()
            ],
        )
        .unwrap();
    }
    src.execute_batch(
        "INSERT INTO local_scopes VALUES(1,'synthetic-session-marker');
         INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,active) VALUES
          (1,11,101,'aa',1,'local','artist:retained-only-marker','author','alpha',1),
          (1,11,101,'aa',1,'local','artist:park','author','park',1),
          (1,22,202,'bb',1,'local','artist:moved-only-marker','author','beta',1),
          (1,22,202,'bb',1,'local','artist:edited','author','edited',1),
          (1,22,202,'bb',1,'local','artist:review','author','review',1),
          (1,22,202,'bb',1,'local','observed-only','',json_array('observed-only',NULL),1),
          (1,22,202,'bb',1,'local','artist:synonym','',json_array('artist:synonym',json_array('author','beta')),1),
          (1,33,303,'cc',1,'local','artist:first-shared','author','shared',1),
          (1,33,303,'cc',1,'local','artist:first-maybe','author','maybe',1),
          (2,33,304,'dd',1,'local','artist:other-shared','author','shared',1),
          (2,33,304,'dd',1,'local','artist:other-maybe','author','maybe',1),
          (3,22,202,'bb',1,'local','artist:removed','author','removed',-1),
          (3,22,202,'old',1,'local','artist:stale','author','stale',0);
         UPDATE local_evidence SET raw_ns=CASE WHEN raw LIKE 'artist:%' THEN 'artist' ELSE '' END,
             raw_norm=substr(raw,instr(raw,':')+1);
         INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES
          (1,11,'author','alpha','auto',1,8),(1,11,'author','park','pending',501,8),
          (1,22,'author','beta','auto',2,8),(1,22,'author','review','pending',502,8),
          (1,22,'author','edited','auto',4,8),(1,33,'author','shared','auto',3,8),
          (1,33,'author','maybe','pending',503,8);",
    ).unwrap();
    Source { src, binding, dir }
}

fn split(f: &Source, choice: Choice) -> (LibraryDb, LibraryDb) {
    let preview = partition::preview(&f.src, &f.binding, &[2]).unwrap();
    assert!(preview
        .details()
        .conflicts
        .iter()
        .any(|c| c.key == "work:33:refs" && c.count == 1));
    assert!(preview
        .details()
        .conflicts
        .iter()
        .any(|c| c.key == "work:33:tags" && c.count == 4));
    assert!(preview
        .details()
        .impacts
        .iter()
        .any(|i| i.label.contains("禁止撤销") && i.count == 3));
    assert!(preview.check_decisions(&[]).is_err());
    let decisions = preview
        .details()
        .conflicts
        .iter()
        .map(|c| Decision {
            key: c.key.clone(),
            choice: match c.key.as_str() {
                "work:33:tags" => choice,
                "work:33:refs" => Choice::Moved,
                _ => Choice::Both,
            },
        })
        .collect::<Vec<_>>();
    let staged = partition::stage(&f.src, &f.binding, &preview, &decisions, f.dir.path()).unwrap();
    partition::verify(
        &f.src,
        &f.binding,
        &preview,
        &decisions,
        f.dir.path(),
        &staged,
    )
    .unwrap();
    let op = f.dir.path().join(staged.operation_id);
    for (side, marker) in [
        ("retained", "moved-only-marker"),
        ("moved", "retained-only-marker"),
    ] {
        let path = op.join(side).join("library.db");
        assert_clean(
            &path,
            &[
                marker,
                "synthetic-session-marker",
                "unassigned-raw-marker",
                "abcdef0123",
            ],
        );
    }
    (
        LibraryDb::open(op.join("retained")).unwrap(),
        LibraryDb::open(op.join("moved")).unwrap(),
    )
}

fn assert_clean(path: &Path, markers: &[&str]) {
    let bytes = std::fs::read(path).unwrap();
    for value in markers {
        assert!(!bytes.windows(value.len()).any(|w| w == value.as_bytes()));
    }
}

fn private_defaults(db: &LibraryDb) {
    db.read(|c| {
        for table in ["remote_sessions","gloss_cache","jobs","local_scopes"] {
            assert_eq!(number(c,&format!("SELECT count(*) FROM {table}")),0);
        }
        assert!(!online::settings(c)?.enabled);
        assert!(!benzi_core::db::repo::settings::get(c)?.library_index_copy);
        assert!(plugins::config(c)?.sources.iter().all(|s| !s.enabled));
        assert_eq!(number(c,"SELECT count(*) FROM settings WHERE key LIKE 'remote.%' OR key GLOB 'index.pending.*'"),0);
        assert_eq!(number(c,"SELECT count(*) FROM local_batches WHERE job_id IS NOT NULL OR uid<>(SELECT uid FROM local_options)"),0);
        assert_eq!(number(c,"SELECT count(*) FROM local_items WHERE state='queued' OR stamp IS NOT NULL"),0);
        assert_eq!(number(c,"SELECT seq FROM sqlite_sequence WHERE name='tag_suggestions'"),604);
        assert_eq!(number(c,"SELECT count(*) FROM work_online_refs WHERE extra_json IS NOT NULL"),0);
        Ok(())
    }).unwrap();
}

#[test]
fn split_preserves_proven_undo_and_protects_manual_and_other_side_sources() {
    let f = fixture();
    let (kept, moved) = split(&f, Choice::Both);
    let original = &f.binding.uid;
    let new = local_import::status(&moved).unwrap().library_uid;
    assert_ne!(original, &new);
    private_defaults(&kept);
    private_defaults(&moved);
    kept.read(|c| {
        assert_eq!(registration::identity(c)?, *original);
        assert_eq!(number(c, "SELECT count(*) FROM local_evidence"), 4);
        assert_eq!(number(c, "SELECT count(*) FROM local_history"), 0);
        assert_eq!(
            number(c, "SELECT count(*) FROM local_changes WHERE protected=1"),
            2
        );
        assert_eq!(number(c, "SELECT count(*) FROM online_tag_prefs"), 2);
        assert_eq!(
            number(c, "SELECT count(*) FROM online_tags WHERE encounters=0"),
            2
        );
        assert_eq!(
            number(c, "SELECT count(*) FROM settings WHERE key GLOB 'local.*'"),
            2
        );
        assert_eq!(number(c, "SELECT watermark FROM local_options"), 101);
        assert_eq!(
            number(c, "SELECT count(*) FROM work_online_refs WHERE work_id=33"),
            0
        );
        assert_eq!(
            text(
                c,
                "SELECT json_extract(rules,'$.selection.workIds') FROM local_batches WHERE id=1"
            ),
            "[11,33]"
        );
        Ok(())
    })
    .unwrap();
    let status = local_import::status(&kept).unwrap();
    assert!(status.enabled && status.on_scan && status.auto_confirmed);
    assert!(status.cancellable_batch_ids.is_empty());
    assert_eq!(status.batches[0].state, "cancelled");
    assert_eq!(status.batches[0].counts.added, 2);
    assert_eq!(status.batches[0].counts.pending, 2);
    assert!(local_import::control(&kept, original, 1, "retry").is_err());
    assert!(local_import::undo(&moved, original, 1, true).is_err());
    assert!(local_import::undo(&kept, &new, 1, true).is_err());
    moved.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence"),9);
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence WHERE active<>1"),2);
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence WHERE ns=''"),2);
        assert_eq!(number(c,"SELECT count(*) FROM local_history"),3);
        assert_eq!(number(c,"SELECT count(*) FROM online_tags"),0);
        assert_eq!(number(c,"SELECT count(*) FROM online_tag_prefs"),0);
        assert_eq!(number(c,"SELECT count(*) FROM settings WHERE key GLOB 'local.*'"),0);
        assert_eq!(number(c,"SELECT count(*) FROM work_online_refs WHERE work_id=33"),1);
        assert_eq!(number(c,"SELECT count(*) FROM tag_suggestions WHERE state='rejected'"),2);
        assert_eq!(text(c,"SELECT value FROM settings WHERE key='index.restore.2'"),"blocked");
        assert_eq!(text(c,"SELECT json_extract(rules,'$.selection.libraryUid') FROM local_batches WHERE id=1"),new);
        assert_eq!(text(c,"SELECT json_extract(rules,'$.selection.workIds') FROM local_batches WHERE id=1"),"[22,33]");
        assert!(online::remembered(c,WorkId(22))?.is_none());
        assert_eq!(online::list_work_refs(c,WorkId(22))?[0].external_id,"42");
        Ok(())
    }).unwrap();
    let status = local_import::status(&moved).unwrap();
    assert!(!status.enabled && !status.on_scan && !status.auto_confirmed);
    let old = status.batches.iter().find(|b| b.id == 1).unwrap();
    assert_eq!(old.counts.failed, 1);
    assert_eq!(old.counts.added, 3);
    assert_eq!(old.counts.pending, 2);
    for (db, uid, protected) in [(&kept, original, 2), (&moved, &new, 3)] {
        let plan = local_import::undo(db, uid, 1, false).unwrap();
        assert_eq!(plan.removable, 2);
        assert_eq!(plan.protected, protected);
        assert_eq!(local_import::undo(db, uid, 1, true).unwrap(), plan);
        assert_eq!(
            local_import::undo(db, uid, 1, true).unwrap(),
            local_import::Undo::default()
        );
        db.read(|c| {
            assert_eq!(
                number(c, "SELECT count(*) FROM work_tags WHERE tag_id IN (1,2)"),
                0
            );
            assert_eq!(
                number(
                    c,
                    "SELECT count(*) FROM tag_suggestions WHERE id IN (501,502)"
                ),
                0
            );
            assert_eq!(
                number(c, "SELECT count(*) FROM work_tags WHERE tag_id=3"),
                1
            );
            assert_eq!(
                number(c, "SELECT count(*) FROM tag_suggestions WHERE id=503"),
                1
            );
            assert_eq!(
                number(c, "SELECT count(*) FROM tag_vetoes WHERE work_id=33"),
                1
            );
            assert_eq!(
                number(
                    c,
                    "SELECT count(*) FROM tag_suggestions WHERE id=504 AND state='rejected'"
                ),
                1
            );
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(
        moved
            .read(|c| Ok(number(
                c,
                "SELECT count(*) FROM work_tags WHERE tag_id=4 AND source='manual'"
            )))
            .unwrap(),
        1
    );
    assert_eq!(number(&f.src, "SELECT count(*) FROM work_tags"), 4);
    assert_eq!(
        number(
            &f.src,
            "SELECT count(*) FROM local_changes WHERE protected=1"
        ),
        0
    );
    assert_eq!(number(&f.src, "SELECT count(*) FROM jobs"), 1);
    assert!(online::remembered(&f.src, WorkId(22)).unwrap().is_some());
}

#[test]
fn shared_work_choice_keeps_rejections_and_vetoes_together_and_evidence_with_edition() {
    for choice in [Choice::Retained, Choice::Moved] {
        let f = fixture();
        let (kept, moved) = split(&f, choice);
        for (db, side, edition) in [(&kept, Choice::Retained, 303), (&moved, Choice::Moved, 304)] {
            db.read(|c| {
                let expected = i64::from(choice == side);
                assert_eq!(
                    number(c, "SELECT count(*) FROM work_tags WHERE work_id=33"),
                    expected
                );
                assert_eq!(
                    number(c, "SELECT count(*) FROM tag_suggestions WHERE work_id=33"),
                    2 * expected
                );
                assert_eq!(
                    number(c, "SELECT count(*) FROM tag_vetoes WHERE work_id=33"),
                    expected
                );
                assert_eq!(
                    number(
                        c,
                        "SELECT count(*) FROM local_changes WHERE work=33 AND protected=0"
                    ),
                    0
                );
                assert_eq!(
                    number(
                        c,
                        "SELECT count(*) FROM local_changes WHERE work=33 AND target>0"
                    ),
                    2 * expected
                );
                assert_eq!(
                    number(c, "SELECT count(*) FROM local_evidence WHERE work=33"),
                    2
                );
                assert_eq!(
                    number(c, "SELECT min(edition) FROM local_evidence WHERE work=33"),
                    edition
                );
                Ok(())
            })
            .unwrap();
        }
    }
}

fn vocabulary(db: &LibraryDb, uid: &str) -> Value {
    serde_json::to_value(mapping::vocabulary(db, uid, &Dictionary::default()).unwrap()).unwrap()
}

#[test]
fn archived_evidence_never_populates_vocabulary_but_new_decisions_work() {
    let f = fixture();
    let (kept, moved) = split(&f, Choice::Both);
    let uid = local_import::status(&moved).unwrap().library_uid;
    let old = vocabulary(&kept, &f.binding.uid);
    assert!(old["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["rawTag"] == "artist:retained-only-marker"));
    assert!(vocabulary(&moved, &uid)["rows"]
        .as_array()
        .unwrap()
        .is_empty());
    local_import::save(&moved, &uid, true, true, Rules::default(), false).unwrap();
    assert_eq!(
        moved
            .read(|c| Ok(number(c, "SELECT watermark FROM local_options")))
            .unwrap(),
        304
    );
    assert!(vocabulary(&moved, &uid)["rows"]
        .as_array()
        .unwrap()
        .is_empty());
    mapping::save(
        &moved,
        &uid,
        vec![mapping::Rule {
            raw_tag: "artist:moved-only-marker".into(),
            namespace: Some(benzi_core::db::repo::tags::TagNamespace::Author),
            action: mapping::Action::Map,
            name: Some("beta".into()),
        }],
    )
    .unwrap();
    let input = vocabulary(&moved, &uid);
    assert_eq!(input["rows"].as_array().unwrap().len(), 1);
    assert_eq!(input["rows"][0]["status"], "mapped");
    assert_eq!(input["rows"][0]["workCount"], 0);
    assert_ne!(vocabulary(&kept, &f.binding.uid), input);
}

#[test]
fn save_as_closes_active_jobs_and_keeps_manual_results_without_credentials_or_source_rules() {
    let f = fixture();
    f.src
        .execute_batch(
            "UPDATE local_batches SET state='running' WHERE id=1;
         UPDATE local_items SET state='queued' WHERE batch=1 AND work=22;
         UPDATE jobs SET state='queued';
         INSERT INTO settings VALUES('index.pending.1','synthetic-session-marker',1);",
        )
        .unwrap();
    assert!(partition::preview(&f.src, &f.binding, &[2]).is_err());
    let dest = f.dir.path().join("copied");
    let candidate = partition::prepare_copy(&f.src, &dest).unwrap();
    assert_ne!(candidate.uid, f.binding.uid);
    assert_clean(
        &dest.join("library.db"),
        &[
            "synthetic-session-marker",
            "unassigned-raw-marker",
            "abcdef0123",
            &f.binding.uid,
        ],
    );
    let db = LibraryDb::open(&dest).unwrap();
    private_defaults(&db);
    let status = local_import::status(&db).unwrap();
    assert_eq!(status.library_uid, candidate.uid);
    assert!(status.cancellable_batch_ids.is_empty());
    assert!(!status.enabled && !status.on_scan && !status.auto_confirmed);
    assert!(local_import::control(&db, &candidate.uid, 1, "resume").is_err());
    assert!(local_import::control(&db, &candidate.uid, 1, "retry").is_err());
    assert!(local_import::undo(&db, &f.binding.uid, 1, true).is_err());
    assert!(vocabulary(&db, &candidate.uid)["rows"]
        .as_array()
        .unwrap()
        .is_empty());
    db.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM tag_aliases"),0);
        assert_eq!(number(c,"SELECT count(*) FROM online_tag_prefs"),0);
        assert_eq!(number(c,"SELECT count(*) FROM online_tags"),0);
        assert_eq!(number(c,"SELECT count(*) FROM local_history"),3);
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence"),13);
        assert_eq!(number(c,"SELECT count(*) FROM local_changes"),7);
        assert_eq!(number(c,"SELECT count(*) FROM tag_suggestions"),5);
        assert_eq!(number(c,"SELECT count(*) FROM work_tags"),4);
        assert_eq!(number(c,"SELECT count(*) FROM settings WHERE key GLOB 'index.restore.*' AND value='blocked'"),2);
        assert_eq!(number(c,"SELECT json_extract(counts,'$.pending') FROM local_batches WHERE id=1"),3);
        assert_eq!(number(c,"SELECT count(*) FROM local_batches WHERE state='cancelled'"),1);
        Ok(())
    }).unwrap();
    let again = f.dir.path().join("second");
    let next = db.read(|c| partition::prepare_copy(c, &again)).unwrap();
    assert_ne!(candidate.uid, next.uid);
    let reopened = LibraryDb::open(again).unwrap();
    assert_eq!(
        reopened
            .read(|c| Ok(number(c, "SELECT count(*) FROM local_history")))
            .unwrap(),
        3
    );
    assert_eq!(
        number(&f.src, "SELECT count(*) FROM jobs WHERE state='queued'"),
        1
    );
    assert_eq!(number(&f.src, "SELECT count(*) FROM remote_sessions"), 1);
}

#[test]
fn unproven_batch_evidence_and_unfinished_work_block_read_only_preview() {
    for change in [
        "UPDATE jobs SET state='running'",
        "UPDATE jobs SET state='queued'",
        "UPDATE jobs SET kind='unrecognized'",
        "UPDATE local_batches SET state='paused' WHERE id=1",
        "INSERT INTO settings VALUES('index.pending.2','true',1)",
        "UPDATE local_evidence SET edition=202 WHERE edition=101",
        "UPDATE local_evidence SET edition=999 WHERE edition=101",
        "UPDATE local_evidence SET edition=0 WHERE edition=101",
        "UPDATE local_batches SET root_id=999 WHERE id=2",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.workIds',json_array(11,22,33,999)) WHERE id=1",
        "INSERT INTO local_items(batch,work,state) VALUES(1,999,'done');UPDATE local_batches SET total=4 WHERE id=1",
        "UPDATE local_evidence SET active=7 WHERE edition=101",
        "UPDATE local_evidence SET norm='[]' WHERE raw='observed-only'",
        "UPDATE local_batches SET root_id=1 WHERE id=1",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.libraryUid','wrong') WHERE id=1",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.workIds',json_array(11)) WHERE id=1",
        "UPDATE local_changes SET target=502 WHERE target=501",
        "UPDATE local_changes SET target=999 WHERE target=501",
        "UPDATE local_changes SET kind='unknown' WHERE target=501",
        "UPDATE work_online_refs SET external_id='not-a-public-id' WHERE work_id=22",
    ] {
        // 每组独立新建，防止前面的拒绝原因遮蔽后面的检查。
        let f = fixture();
        f.src.execute_batch(change).unwrap();
        let before = f.src.total_changes();
        assert!(partition::preview(&f.src,&f.binding,&[2]).is_err(), "{change}");
        assert_eq!(f.src.total_changes(),before);
    }
}

fn copy_manifest(f: &Source) -> benzi_core::db::backup::Manifest {
    benzi_core::db::backup::Manifest {
        version: "0.4.4".into(),
        created_at: "2026-01-01T00:00:00Z".into(),
        library_version: 23,
        library_uid: Some(f.binding.uid.clone()),
        thumbs_version: 4,
        contents: vec![],
    }
}

#[test]
fn pending_target_must_be_historical_and_belong_to_the_work_even_before_archiving_it() {
    use benzi_core::db::repo::editions;
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tx.execute("UPDATE editions SET status='missing' WHERE id=101", [])
        .unwrap();
    assert_eq!(editions::prune_missing(&tx, None).unwrap(), (1, 1));
    tx.commit().unwrap();
    assert!(partition::preview(&f.src, &f.binding, &[2]).is_ok());
    let manifest = copy_manifest(&f);
    assert!(partition::preview_copy(&f.src, &manifest).is_ok());
    for target in [502, 605] {
        f.src
            .execute(
                "UPDATE local_changes SET target=?1 WHERE work=11 AND kind='pending'",
                [target],
            )
            .unwrap();
        assert!(partition::preview(&f.src, &f.binding, &[2]).is_err());
        assert!(partition::preview_copy(&f.src, &manifest).is_err());
    }
}

fn archive_split(f: &Source, moved: i64, lost: u64) -> (LibraryDb, LibraryDb) {
    let preview = partition::preview(&f.src, &f.binding, &[moved]).unwrap();
    let detail = preview.details();
    assert!(detail
        .impacts
        .iter()
        .any(|i| i.label.contains("旧快照") && i.label.contains("证据") && i.count == lost));
    let conflict = detail
        .conflicts
        .iter()
        .find(|c| c.key == "history:snapshot")
        .unwrap();
    assert_eq!(conflict.allowed, [Choice::AcknowledgeLoss]);
    let mut choices = detail
        .conflicts
        .iter()
        .filter(|c| c.key != conflict.key)
        .map(|c| Decision {
            key: c.key.clone(),
            choice: Choice::Both,
        })
        .collect::<Vec<_>>();
    assert!(preview.check_decisions(&choices).is_err());
    choices.push(Decision {
        key: conflict.key.clone(),
        choice: Choice::AcknowledgeLoss,
    });
    let staged = partition::stage(&f.src, &f.binding, &preview, &choices, f.dir.path()).unwrap();
    let dir = f.dir.path().join(&staged.operation_id);
    partition::verify(
        &f.src,
        &f.binding,
        &preview,
        &choices,
        f.dir.path(),
        &staged,
    )
    .unwrap();
    let a = LibraryDb::open(dir.join("retained")).unwrap();
    let b = LibraryDb::open(dir.join("moved")).unwrap();
    for db in [&a, &b] {
        db.read(|c| {
            assert_eq!(number(c,"SELECT count(*) FROM local_evidence e LEFT JOIN editions d ON e.edition=d.id WHERE d.work_id IS NOT e.work"),0);
            assert_eq!(number(c,"SELECT count(*) FROM local_items i WHERE NOT EXISTS(SELECT 1 FROM works w WHERE w.id=i.work)"),0);
            assert_eq!(number(c,"SELECT count(*) FROM local_batches b WHERE b.root_id IS NOT NULL AND NOT EXISTS(SELECT 1 FROM roots r WHERE r.id=b.root_id)"),0);
            Ok(())
        }).unwrap();
    }
    assert_eq!(number(&f.src, "SELECT count(*) FROM local_evidence"), 13);
    (a, b)
}

#[test]
fn removed_only_evidence_keeps_bound_results_but_no_longer_counts_as_a_valid_edition() {
    use benzi_core::db::repo::editions;
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tx.execute("UPDATE editions SET status='missing' WHERE id=303", [])
        .unwrap();
    assert_eq!(editions::prune_missing(&tx, None).unwrap(), (1, 0));
    tx.execute("DELETE FROM tag_suggestions WHERE id=501", [])
        .unwrap();
    tx.commit().unwrap();
    let (a, b) = archive_split(&f, 2, 2);
    a.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_changes WHERE work=11 AND kind='pending' AND target=0 AND protected=1"),1);
        Ok(())
    }).unwrap();
    b.read(|c| {
        assert_eq!(number(c,"SELECT json_extract(counts,'$.valid') FROM local_items WHERE work=33 AND batch=1"),0);
        assert_eq!(number(c,"SELECT count(*) FROM local_changes WHERE work=33 AND target IN (3,503) AND protected=1"),2);
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence WHERE batch=2 AND work=33"),2);
        Ok(())
    }).unwrap();
}

#[test]
fn archived_pruned_source_still_protects_a_different_batch_on_the_surviving_work() {
    use benzi_core::db::repo::editions;
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    tx.execute("UPDATE editions SET status='missing' WHERE id=304", [])
        .unwrap();
    assert_eq!(editions::prune_missing(&tx, None).unwrap(), (1, 0));
    tx.commit().unwrap();
    let manifest = copy_manifest(&f);
    let dest = f.dir.path().join("pruned-copy");
    let preview = partition::preview_copy(&f.src, &manifest).unwrap();
    assert!(preview
        .impacts
        .iter()
        .any(|i| i.label.contains("原始备份包") && i.label.contains("证据") && i.count == 2));
    assert!(partition::prepare_copy(&f.src, &dest).is_err());
    let mut altered = preview.clone();
    altered.impacts.clear();
    assert!(partition::prepare_confirmed_copy(&f.src, &manifest, &altered, &dest).is_err());
    assert!(!dest.exists());
    let fresh = partition::prepare_confirmed_copy(&f.src, &manifest, &preview, &dest).unwrap();
    assert!(partition::prepare_confirmed_copy(&f.src, &manifest, &preview, &dest).is_err());
    let copy = LibraryDb::open(&dest).unwrap();
    assert_eq!(
        local_import::undo(&copy, &fresh.uid, 1, false)
            .unwrap()
            .protected,
        3
    );
    assert_clean(copy.path(), &["artist:other-shared", "artist:other-maybe"]);
    let (a, b) = archive_split(&f, 2, 2);
    for db in [&a, &b] {
        assert_clean(db.path(), &["artist:other-shared", "artist:other-maybe"]);
    }
    let plan = local_import::undo(&a, &f.binding.uid, 1, true).unwrap();
    assert_eq!((plan.removable, plan.protected), (2, 2));
    a.read(|c| {
        assert_eq!(
            number(c, "SELECT count(*) FROM work_tags WHERE work_id=33"),
            1
        );
        assert_eq!(
            number(c, "SELECT count(*) FROM tag_suggestions WHERE id=503"),
            1
        );
        Ok(())
    })
    .unwrap();
}

#[cfg(windows)]
#[test]
fn archived_last_edition_recycle_requires_confirmation_without_importing_orphans() {
    use benzi_core::db::repo::{recycle, EditionId};
    use benzi_platform::recycle::Recycle;
    struct Bin;
    impl Recycle for Bin {
        fn recycle(&self, path: &Path) -> std::io::Result<()> {
            assert!(path.ends_with(Path::new("bb").join("b")));
            Ok(())
        }
    }
    let f = fixture();
    let mount = tempdir().unwrap();
    let folder = mount.path().join("bb").join("b");
    std::fs::create_dir_all(&folder).unwrap();
    let tx = f.src.unchecked_transaction().unwrap();
    assert_eq!(
        recycle::trash(&tx, EditionId(202), |_| Some(mount.path().into()), &Bin).unwrap(),
        (WorkId(22), true)
    );
    tx.commit().unwrap();
    assert!(folder.is_dir());
    let (a, b) = archive_split(&f, 2, 7);
    for db in [&a, &b] {
        assert_clean(db.path(), &["artist:moved-only-marker", "observed-only"]);
        assert_eq!(
            db.read(|c| Ok(number(
                c,
                "SELECT count(*) FROM local_changes WHERE work=22"
            )))
            .unwrap(),
            0
        );
    }
}

#[test]
fn archived_removed_root_does_not_leave_an_executable_scope_or_invalid_restore_marker() {
    use benzi_core::db::repo::{roots, RootId};
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    assert!(roots::delete(&tx, RootId(2)).unwrap());
    tx.execute_batch(
        "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(3,1,'cc','C',1);
         INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(44,'丙','丙',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
           VALUES(401,44,3,'e','e','folder',1,1,1,1,1,0);",
    ).unwrap();
    tx.commit().unwrap();
    let (a, b) = archive_split(&f, 3, 9);
    for db in [&a, &b] {
        assert_eq!(
            db.read(|c| Ok(number(
                c,
                "SELECT count(*) FROM settings WHERE key='index.restore.2'"
            )))
            .unwrap(),
            0
        );
    }
    assert_eq!(
        local_import::undo(&a, &f.binding.uid, 1, false)
            .unwrap()
            .protected,
        2
    );
    assert!(local_import::status(&b).unwrap().batches.is_empty());
}

// 扫描重联只改位置，不会同时重写补标范围。先按指纹重联，再模拟日后指纹被重新计算或清空。
fn relocate(tx: &rusqlite::Transaction<'_>, id: i64, root: i64) {
    use benzi_core::db::repo::{
        editions::{self, Fingerprint, NewEdition},
        EditionId, RootId,
    };
    let id = EditionId(id);
    let before = editions::get(tx, id).unwrap().unwrap();
    let fp = Fingerprint {
        algorithm: 1,
        bytes: [7; 16],
    };
    editions::set_fingerprint(tx, id, Some(fp), 10).unwrap();
    tx.execute(
        "UPDATE editions SET status='missing',missing_since=11 WHERE id=?1",
        [id],
    )
    .unwrap();
    let mut new = NewEdition {
        location: before.location,
        format: before.format,
        file: before.file,
        fingerprint: Some(fp),
    };
    new.location.root_id = RootId(root);
    assert_eq!(editions::relink(tx, &new, 12).unwrap(), Some(id));
    let after = editions::get(tx, id).unwrap().unwrap();
    assert_eq!(after.work_id, before.work_id);
    assert_eq!(after.location.root_id, RootId(root));
    editions::set_fingerprint(tx, id, None, 13).unwrap();
}

fn relinked(remove_root: bool) -> Source {
    use benzi_core::db::repo::{roots, RootId};
    let f = fixture();
    let tx = f.src.unchecked_transaction().unwrap();
    // 第二批同时含有留在原根和迁往其他根的作品，且为第一批的关联提供撤销保护。
    tx.execute_batch(
        "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(3,1,'cc','C',1);
         INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(44,'丙','丙',1,1);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
           VALUES(401,44,3,'e','e','folder',1,1,1,1,1,0);
         INSERT INTO local_items(batch,work,state,counts) SELECT 2,22,'done',counts FROM local_items WHERE batch=2 AND work=33;
         UPDATE local_batches SET total=2,rules=json_object('rules',json(rules),'selection',
            json_object('libraryUid',uid,'rootId',2,'directory','former-folder-marker','recursive',json('true'),
                      'workIds',json_array(),'excludedRawTags',json_array('former-raw-marker'))) WHERE id=2;
         INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,active) VALUES
           (2,22,202,'bb',1,'local','artist:anchor-beta','author','beta',1),
           (2,22,202,'bb',1,'local','artist:anchor-other','author','other',1);
         UPDATE local_evidence SET raw_ns='artist',raw_norm=substr(raw,8) WHERE raw LIKE 'artist:anchor-%';
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(6,'author','other','other',1);
         INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed) VALUES(22,6,'rule',8,1);
         INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES(2,22,'author','other','auto',6,8);"
    ).unwrap();
    relocate(&tx, 304, 1);
    if remove_root {
        relocate(&tx, 202, 3);
        assert!(roots::delete(&tx, RootId(2)).unwrap());
    }
    tx.commit().unwrap();
    f
}

fn check_detached(db: &LibraryDb, works: &[i64], total: i64) {
    let status = local_import::status(db).unwrap();
    let uid = &status.library_uid;
    assert_clean(db.path(), &["former-folder-marker", "former-raw-marker"]);
    assert!(local_import::control(db, uid, 2, "retry").is_err());
    assert!(local_import::control(db, uid, 2, "resume").is_err());
    let undo = local_import::undo(db, uid, 2, true).unwrap();
    assert_eq!(
        (undo.removable, undo.protected),
        (0, i64::from(works.contains(&22)))
    );
    db.read(|c| {
        assert_eq!(number(c,"SELECT count(*) FROM local_batches b JOIN local_history h ON h.batch=b.id
            WHERE b.id=2 AND root_id IS NULL AND job_id IS NULL AND state='completed'"),1);
        let snapshot: Value=serde_json::from_str(&text(c,"SELECT rules FROM local_batches WHERE id=2")).unwrap();
        assert_eq!(snapshot["selection"],json!({"libraryUid":uid,"rootId":null,"directory":null,"recursive":true,
            "workIds":works,"excludedRawTags":[]}));
        assert_eq!(number(c,"SELECT count(*) FROM local_evidence WHERE batch=2 AND active=1"),total);
        assert_eq!(number(c,"SELECT count(*) FROM local_changes WHERE ((batch=1 AND norm IN ('shared','maybe','beta')) OR batch=2) AND protected=0"),0);
        assert_eq!(number(c,"SELECT count(*) FROM local_changes WHERE batch=2 AND target=6"),i64::from(works.contains(&22)));
        Ok(())
    }).unwrap();
}

#[test]
fn relinked_mixed_batch_requires_confirmation_and_keeps_only_its_current_edition_scope() {
    for removed in [false, true] {
        let f = relinked(removed);
        let moved = if removed { 3 } else { 2 };
        let preview = partition::preview(&f.src, &f.binding, &[moved]).unwrap();
        let detail = preview.details();
        let scope = detail
            .conflicts
            .iter()
            .find(|c| c.key == "history:scope")
            .unwrap();
        assert_eq!(scope.allowed, [Choice::AcknowledgeLoss]);
        assert_eq!(scope.count, if removed { 2 } else { 1 });
        assert!(detail
            .impacts
            .iter()
            .any(|i| i.label.contains("随当前版本保留") && i.count == if removed { 6 } else { 2 }));
        let mut choices = detail
            .conflicts
            .iter()
            .filter(|c| c.key != scope.key)
            .map(|c| Decision {
                key: c.key.clone(),
                choice: c.allowed[0],
            })
            .collect::<Vec<_>>();
        assert!(preview.check_decisions(&choices).is_err());
        choices.push(Decision {
            key: scope.key.clone(),
            choice: Choice::AcknowledgeLoss,
        });
        let staged =
            partition::stage(&f.src, &f.binding, &preview, &choices, f.dir.path()).unwrap();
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
        for (side, works, marker) in [
            ("retained", [33], "artist:anchor-beta"),
            ("moved", [22], "artist:other-shared"),
        ] {
            let path = op.join(side);
            let db = LibraryDb::open(&path).unwrap();
            check_detached(&db, &works, 2);
            assert_clean(db.path(), &[marker]);
            drop(db);
            check_detached(&LibraryDb::open(&path).unwrap(), &works, 2);
        }
        assert_eq!(number(&f.src, "SELECT count(*) FROM local_evidence"), 15);
        assert_eq!(
            number(&f.src, "SELECT root_id FROM local_batches WHERE id=2"),
            2
        );
    }
}

#[test]
fn relinked_backup_needs_explicit_scope_confirmation_and_never_widens_after_another_split() {
    let f = relinked(true);
    let manifest = copy_manifest(&f);
    let preview = partition::preview_copy(&f.src, &manifest).unwrap();
    assert!(preview
        .impacts
        .iter()
        .any(|i| i.label.contains("换根批次") && i.label.contains("原始备份包") && i.count == 2));
    let dest = f.dir.path().join("relinked-copy");
    assert!(partition::prepare_copy(&f.src, &dest).is_err());
    let copy = partition::prepare_confirmed_copy(&f.src, &manifest, &preview, &dest).unwrap();
    let db = LibraryDb::open(&dest).unwrap();
    check_detached(&db, &[22, 33], 4);
    drop(db);
    let copied = Connection::open(dest.join("library.db")).unwrap();
    let binding = Binding {
        uid: copy.uid,
        generation: 1,
        registry_revision: 2,
    };
    let split = partition::preview(&copied, &binding, &[3]).unwrap();
    assert!(split.details().conflicts.is_empty());
    let next = partition::stage(&copied, &binding, &split, &[], f.dir.path()).unwrap();
    let op = f.dir.path().join(next.operation_id);
    check_detached(&LibraryDb::open(op.join("retained")).unwrap(), &[33], 2);
    check_detached(&LibraryDb::open(op.join("moved")).unwrap(), &[22], 2);
}

#[test]
fn partly_relinked_shared_work_never_copies_an_unselected_key_from_a_sibling_edition() {
    let f = relinked(false);
    f.src.execute_batch(
        "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
          VALUES(305,33,2,'f','f','folder',1,1,1,1,1,0);
         INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,active)
          VALUES(2,33,305,'ff',1,'local','artist:one-side-raw','author','one-side-name',1);
         UPDATE local_evidence SET raw_ns='artist',raw_norm='one-side-raw' WHERE edition=305;
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(7,'author','one-side-name','one-side-name',1);
         INSERT INTO work_tags(work_id,tag_id,source,created_at,confirmed) VALUES(33,7,'rule',8,1);
         INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES(2,33,'author','one-side-name','auto',7,8);",
    ).unwrap();
    let preview = partition::preview(&f.src, &f.binding, &[2]).unwrap();
    let choices = preview
        .details()
        .conflicts
        .iter()
        .map(|c| Decision {
            key: c.key.clone(),
            choice: match c.key.as_str() {
                "work:33:tags" => Choice::Moved,
                "history:scope" => Choice::AcknowledgeLoss,
                _ => Choice::Both,
            },
        })
        .collect::<Vec<_>>();
    let staged = partition::stage(&f.src, &f.binding, &preview, &choices, f.dir.path()).unwrap();
    let op = f.dir.path().join(staged.operation_id);
    let a = LibraryDb::open(op.join("retained")).unwrap();
    let b = LibraryDb::open(op.join("moved")).unwrap();
    assert_clean(a.path(), &["one-side-name", "artist:one-side-raw"]);
    assert_clean(b.path(), &["artist:other-shared"]);
    for (db, edition, count) in [(&a, 304, 0), (&b, 305, 1)] {
        db.read(|c| {
            assert_eq!(number(c,"SELECT min(edition) FROM local_evidence WHERE batch=2 AND work=33"),edition);
            assert_eq!(number(c,"SELECT count(*) FROM local_changes WHERE batch=2 AND work=33 AND protected=1 AND target=7"),count);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn relink_does_not_excuse_a_conflicting_work_or_a_malformed_original_scope() {
    for change in [
        "UPDATE local_evidence SET edition=202 WHERE batch=2 AND work=33",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.rootId',1) WHERE id=2",
        "UPDATE local_batches SET root_id=999,rules=json_set(rules,'$.selection.rootId',999) WHERE id=2",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.directory','../invalid') WHERE id=2",
        "UPDATE local_batches SET rules=json_set(rules,'$.selection.libraryUid','different') WHERE id=2",
    ] {
        let f = relinked(true);
        f.src.execute_batch(change).unwrap();
        assert!(partition::preview(&f.src, &f.binding, &[3]).is_err(),"{change}");
        assert!(partition::preview_copy(&f.src, &copy_manifest(&f)).is_err(),"{change}");
    }
}

#[test]
fn reading_protection_follows_works_but_learning_and_receipts_do_not_follow() {
    let f = fixture();
    f.src.execute_batch("UPDATE reading_policy SET mode='curated',authorized=json_array('author');
       UPDATE reading_targets SET favorite=1 WHERE tag_id=2;
       UPDATE reading_targets SET silenced=1,next_prompt=44 WHERE tag_id=4;
       INSERT INTO reading_blocks VALUES(7,4,'author','blocked-here');
       INSERT INTO reading_block_keys VALUES(7,'author','blocked-here');
       INSERT INTO reading_choices VALUES(11,1,0),(22,2,0),(22,4,1),(33,3,1);
       INSERT INTO reading_keys VALUES(11,1,'author','retained-only-marker'),(22,4,'author','moved-only-marker'),(33,3,'artist','one');
       INSERT INTO reading_denials(work_id,namespace,key,tag_id) VALUES(22,'artist','moved-only-marker',NULL),(11,'artist','retained-only-marker',1);
       INSERT INTO reading_receipts VALUES('synthetic-session-marker',1,'selection',22,'req','evidence','result',0);").unwrap();
    let identity = text(
        &f.src,
        "SELECT identity FROM reading_targets WHERE tag_id=2",
    );
    let (kept, moved) = split(&f, Choice::Both);
    kept.read(|c|{
        assert_eq!(text(c,"SELECT identity FROM reading_targets WHERE tag_id=2"),identity);
        assert_eq!(number(c,"SELECT favorite FROM reading_targets WHERE tag_id=2"),1);
        assert_eq!(number(c,"SELECT next_prompt FROM reading_targets WHERE tag_id=4"),44);
        assert_eq!(number(c,"SELECT count(*) FROM reading_policy WHERE mode='curated' AND authorized=json_array('author')"),1);
        assert_eq!(number(c,"SELECT count(*) FROM reading_block_keys"),1);
        assert_eq!(number(c,"SELECT count(*) FROM reading_choices WHERE active=1"),1);
        assert_eq!(number(c,"SELECT count(*) FROM reading_denials WHERE work_id=11"),1);
        Ok(())
    }).unwrap();
    moved.read(|c|{
        assert_ne!(text(c,"SELECT identity FROM reading_targets WHERE tag_id=2"),identity);
        assert_eq!(number(c,"SELECT count(*) FROM reading_targets WHERE favorite OR silenced OR next_prompt<>0"),0);
        assert_eq!(number(c,"SELECT count(*) FROM reading_policy WHERE mode='learning' AND authorized='[]'"),1);
        assert_eq!(number(c,"SELECT count(*) FROM reading_choices WHERE active=-1"),2);
        assert_eq!(number(c,"SELECT count(*) FROM reading_denials WHERE work_id=22"),1);
        assert_eq!(number(c,"SELECT count(*) FROM reading_choices WHERE active=1"),0);
        Ok(())
    }).unwrap();
    assert_clean(moved.path(), &["blocked-here", &identity]);
    for db in [&kept, &moved] {
        let uid = db.read(registration::identity).unwrap();
        let plan = local_import::undo(db, &uid, 1, true).unwrap();
        assert_eq!(plan.removable, 1);
        db.read(|c| {
            assert_eq!(number(c, "SELECT count(*) FROM reading_receipts"), 0);
            assert_eq!(
                number(c, "SELECT count(*) FROM reading_choices WHERE active=0"),
                1
            );
            assert_eq!(number(c, "SELECT count(*) FROM reading_keys"), 2);
            assert_eq!(number(c, "SELECT count(*) FROM reading_denials"), 1);
            assert!(!c.prepare("PRAGMA foreign_key_check")?.exists([])?);
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn reading_tampering_blocks_staging_and_foreign_keys_are_checked() {
    for sql in [
        "UPDATE local_evidence SET raw_norm='forged' WHERE work=11",
        "DELETE FROM reading_targets WHERE tag_id=1",
        "DROP TRIGGER reading_target_added",
        "DELETE FROM reading_policy",
        "UPDATE reading_targets SET identity='forged' WHERE tag_id=2",
        "PRAGMA foreign_keys=OFF; INSERT INTO reading_denials(work_id,namespace,key,tag_id) VALUES(11,'artist','forged',999)",
    ]{
        let f=fixture();
        f.src.execute_batch(sql).unwrap();
        assert!(partition::preview(&f.src,&f.binding,&[2]).is_err(),"{sql}");
    }
}
