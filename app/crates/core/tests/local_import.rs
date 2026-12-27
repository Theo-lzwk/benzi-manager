//! 只在临时合成库走真实迁移、归属检查、队列、撤销和恢复。
use benzi_core::{
    db::{backup, migrate, LibraryDb},
    local_import::*,
};
use std::fs;
use tempfile::tempdir;

#[test]
fn upgrade_keeps_rejections_and_sequences_and_backup_keeps_uid() {
    let tmp = tempdir().unwrap();
    let mut old = rusqlite::Connection::open(tmp.path().join("library.db")).unwrap();
    migrate::apply_library(&mut old, tmp.path(), &migrate::library_migrations()[..21]).unwrap();
    old.execute_batch(
        "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'synthetic','synthetic',1,1);
 INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
 VALUES (3,1,'author','old','old',1,'title','rejected',1,1),(13,1,'author','removed','removed',1,'filename','pending',1,1);
 DELETE FROM tag_suggestions WHERE id=13;",
    )
    .unwrap();
    drop(old);
    let db = LibraryDb::open(tmp.path()).unwrap();
    let initial = status(&db).unwrap();
    assert!(!initial.enabled && !initial.on_scan && !initial.auto_confirmed);
    db.read(|c| {
        assert_eq!(
            c.query_row(
                "SELECT id FROM tag_suggestions WHERE state='rejected'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            3
        );
        assert_eq!(
            c.query_row(
                "SELECT seq FROM sqlite_sequence WHERE name='tag_suggestions'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            13
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read_dir(tmp.path().join("backups")).unwrap().count(), 1);
    drop(db);
    let db = LibraryDb::open(tmp.path()).unwrap();
    assert_eq!(status(&db).unwrap(), initial);
    let stage = tempdir().unwrap();
    let dest = tempdir().unwrap();
    let package = tmp.path().join("synthetic.bzbak");
    backup::create(
        &db,
        None,
        b"[]",
        b"{}",
        stage.path(),
        &mut fs::File::create(&package).unwrap(),
    )
    .unwrap();
    backup::prepare(&package, dest.path()).unwrap();
    assert_eq!(
        status(&LibraryDb::open(dest.path()).unwrap()).unwrap(),
        initial
    );
}

#[cfg(windows)]
mod integration {
    use super::*;
    use benzi_core::{
        db::repo::{
            settings, suggestions, tags, tags::TagNamespace as Ns, RootId, VolumeId, WorkId,
        },
        jobs::{
            Job, JobContext, JobError, JobHandler, JobOutcome, Scheduler, SchedulerConfig,
            VolumeState,
        },
        local_metadata::{Mode, Rules},
        online::Dictionary,
        scan::{run_scan, ScanMode, ScanRequest},
    };
    use std::{
        path::PathBuf,
        sync::{atomic::AtomicBool, Arc},
        thread,
        time::{Duration, Instant},
    };

    struct Handler(Arc<LibraryDb>);
    impl JobHandler for Handler {
        fn kind(&self) -> &'static str {
            "local_import"
        }
        fn run(&self, j: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
            run(&self.0, j, ctx, Arc::new(Dictionary::default()), |_| {})
        }
    }
    impl VolumeState for Handler {
        fn is_online(&self, _: VolumeId) -> bool {
            true
        }
        fn generation(&self, _: VolumeId) -> u64 {
            1
        }
        fn io_limit(&self, _: VolumeId) -> usize {
            1
        }
    }
    struct Fixture {
        db: Arc<LibraryDb>,
        uid: String,
        root: PathBuf,
        _tmp: tempfile::TempDir,
    }
    fn rules() -> Rules {
        Rules {
            author: Mode::Auto,
            ..Rules::default()
        }
    }
    impl Fixture {
        fn new() -> Self {
            let tmp = tempdir().unwrap();
            let db = Arc::new(LibraryDb::open(tmp.path().join("data")).unwrap());
            let uid = status(&db).unwrap().library_uid;
            let root = tmp.path().join("synthetic");
            fs::create_dir(&root).unwrap();
            let serial = benzi_platform::volume_of(&root).unwrap().serial;
            let (_, relative) = benzi_platform::split_volume_path(&root).unwrap();
            db.write(move |tx| {
                tx.execute("INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,?1,1)", [serial])?;
                tx.execute("INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,?1,'fixture',1)", [relative])?;
                Ok(())
            })
            .unwrap();
            Self {
                db,
                uid,
                root,
                _tmp: tmp,
            }
        }
        fn set(&self, index: i64, name: &str) {
            let dir = self.root.join(format!("work-{index}"));
            fs::create_dir_all(&dir).unwrap();
            if !dir.join("page.jpg").exists() {
                fs::write(dir.join("page.jpg"), b"fake").unwrap();
            }
            let json = serde_json::json!({"gmetadata":[{"gid":index,"filecount":"1","tags":[format!("artist:{name}"),"group:circle"]}]});
            fs::write(dir.join("metadata.json"), json.to_string()).unwrap();
        }
        fn scan(&self, mode: ScanMode) {
            run_scan(
                &self.db,
                &ScanRequest {
                    root_id: RootId(1),
                    root_path: self.root.clone(),
                    mode,
                    threads: 1,
                    subtree: None,
                    expected_serial: None,
                },
                &AtomicBool::new(false),
                &|_| {},
            )
            .unwrap();
        }
        fn enable(&self) {
            save(&self.db, &self.uid, true, true, rules(), true).unwrap();
        }
        fn sample(&self) -> Sample {
            preview(&self.db, &self.uid, None, &Dictionary::default()).unwrap()
        }
        fn start(&self, full: bool) -> i64 {
            start(
                &self.db,
                &self.uid,
                None,
                &self.sample().token,
                full,
                &Dictionary::default(),
            )
            .unwrap()
        }
        fn scheduler(&self) -> Scheduler {
            let h = Arc::new(Handler(self.db.clone()));
            Scheduler::start(
                self.db.clone(),
                vec![h.clone()],
                h,
                SchedulerConfig::default(),
                Box::new(|_| {}),
            )
            .unwrap()
        }
        fn wait(&self) -> Batch {
            let s = self.scheduler();
            s.wake();
            let until = Instant::now() + Duration::from_secs(30);
            loop {
                let batches = status(&self.db).unwrap().batches;
                if !batches
                    .iter()
                    .any(|b| matches!(b.state.as_str(), "queued" | "running"))
                {
                    s.shutdown(Duration::from_secs(3)).unwrap();
                    return batches[0].clone();
                }
                assert!(Instant::now() < until, "{batches:?}");
                thread::sleep(Duration::from_millis(10));
            }
        }
        fn value(&self, sql: &str) -> i64 {
            self.db
                .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
                .unwrap()
        }
    }

    fn change(
        f: &Fixture,
        id: i64,
        old: &str,
        old_ns: &str,
        new: &str,
        ns: &str,
        token: Option<&str>,
    ) -> Result<serde_json::Value, benzi_core::error::DbError> {
        use benzi_core::local_metadata::mapping;
        let req = serde_json::json!({"libraryUid":f.uid,"tagId":id,"oldName":old,"oldNamespace":old_ns,"name":new,"namespace":ns,"token":token});
        let result = mapping::change(
            &f.db,
            serde_json::from_value(req).unwrap(),
            Arc::new(Dictionary::default()),
        )?;
        Ok(serde_json::to_value(result.0).unwrap())
    }

    #[test]
    fn vocabulary_tracks_synonyms_ambiguity_and_per_raw_distinct_counts() {
        use benzi_core::local_metadata::mapping;
        let f = Fixture::new();
        f.set(1, "one");
        let folder = f.root.join("work-1");
        fs::write(folder.join("metadata.json"),r#"{"gmetadata":[{"gid":1,"filecount":"1","tags":["artist:one","artist:alternate","light"]}]}"#).unwrap();
        f.set(2, "one");
        f.scan(ScanMode::Full);
        f.enable();
        f.db.write(|tx| {
            tags::get_or_create(tx, Ns::Author, "light", 1)?;
            tags::get_or_create(tx, Ns::Content, "light", 1)?;
            Ok(())
        })
        .unwrap();
        let map = |raw: &str| mapping::Rule {
            raw_tag: raw.into(),
            action: mapping::Action::Map,
            namespace: Some(Ns::Author),
            name: Some("shared".into()),
        };
        mapping::save(
            &f.db,
            &f.uid,
            vec![
                map("artist:alternate"),
                map("artist:one"),
                map("artist:empty"),
            ],
        )
        .unwrap();
        let batch = f.start(true);
        let before = status(&f.db).unwrap();
        assert_eq!(before.cancellable_batch_ids, [batch]);
        assert!(mapping::save(&f.db, &f.uid, vec![map("another")]).is_err());
        assert_eq!(before, status(&f.db).unwrap());
        f.wait();
        let view = serde_json::to_value(
            mapping::vocabulary(&f.db, &f.uid, &Dictionary::default()).unwrap(),
        )
        .unwrap();
        let row = |raw: &str| {
            view["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["rawTag"] == raw)
                .unwrap()
        };
        assert_eq!(row("artist:one")["workCount"], 2);
        assert_eq!(row("artist:alternate")["workCount"], 1);
        assert_eq!(row("artist:empty")["workCount"], 0);
        assert_eq!(row("artist:empty")["target"]["workCount"], 2);
        assert_eq!(row("light")["status"], "ambiguous");
        assert_eq!(row("light")["workCount"], 1);
        assert_eq!(row("light")["candidates"].as_array().unwrap().len(), 2);
        let id = row("artist:one")["target"]["id"].as_i64().unwrap();
        let rename =
            |token: Option<&str>| change(&f, id, "shared", "author", "new", "circle", token);
        let first = rename(None).unwrap();
        assert_eq!(first["rawTags"].as_array().unwrap().len(), 3);
        let queued = f.start(true);
        assert!(rename(first["token"].as_str()).is_err());
        assert_eq!(status(&f.db).unwrap().cancellable_batch_ids, [queued]);
        let next = rename(None).unwrap();
        let saved = rename(next["token"].as_str()).unwrap();
        assert_eq!(saved["tag"]["workCount"], 2);
        assert_eq!(saved["tag"]["id"], id);
        assert!(status(&f.db).unwrap().cancellable_batch_ids.is_empty());
        assert!(mapping::list(&f.db, &f.uid)
            .unwrap()
            .iter()
            .all(|r| r.name.as_deref() == Some("new")));
        assert_eq!(f.sample().counts.added, 0);
        assert_eq!(undo(&f.db, &f.uid, batch, true).unwrap().protected, 2);
    }

    #[test]
    fn rename_repairs_only_proven_old_pending_and_auto_without_replaying_undo() {
        use benzi_core::local_metadata::mapping;
        let f = Fixture::new();
        f.set(1, "old");
        f.scan(ScanMode::Full);
        f.enable();
        let batch = f.start(true);
        f.wait();
        let target =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "shared", 3))
                .unwrap()
                .0;
        let map = |raw: &str| mapping::Rule {
            raw_tag: raw.into(),
            action: mapping::Action::Map,
            namespace: Some(Ns::Content),
            name: Some("shared".into()),
        };
        mapping::save(&f.db, &f.uid, vec![map("artist:old")]).unwrap();
        let rename =
            |token: Option<&str>| change(&f, target, "shared", "content", "final", "author", token);
        let first = rename(None).unwrap();
        assert_eq!(first["historyWorks"], 1);
        let changed = rename(first["token"].as_str()).unwrap();
        assert_eq!(changed["tag"]["workCount"], 1);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE ns='author' AND norm='final'"),
            1
        );
        assert_eq!(f.sample().counts.added, 0);
        let undo = undo(&f.db, &f.uid, batch, true).unwrap();
        assert_eq!((undo.removable, undo.protected), (1, 1));
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions"), 0);
        f.scan(ScanMode::Full);
        f.wait();
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions"), 0);
    }

    #[test]
    fn pending_history_and_conflicting_merge_are_rechecked() {
        use benzi_core::local_metadata::mapping;
        let f = Fixture::new();
        f.set(1, "old");
        f.scan(ScanMode::Full);
        f.enable();
        f.start(true);
        f.wait();
        let id =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "source", 3))
                .unwrap()
                .0;
        mapping::save(
            &f.db,
            &f.uid,
            vec![mapping::Rule {
                raw_tag: "group:circle".into(),
                action: mapping::Action::Map,
                namespace: Some(Ns::Content),
                name: Some("source".into()),
            }],
        )
        .unwrap();
        let rename =
            |token: Option<&str>| change(&f, id, "source", "content", "target", "ip", token);
        let stale = rename(None).unwrap();
        assert!(stale["conflict"].is_null());
        let dest =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Ip, "target", 4))
                .unwrap()
                .0;
        assert!(rename(stale["token"].as_str()).is_err());
        let plan = rename(None).unwrap();
        assert_eq!(plan["conflict"]["id"], dest);
        assert_eq!(plan["historyWorks"], 1);
        rename(plan["token"].as_str()).unwrap();
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions WHERE name='target' AND namespace='ip' AND origin='local' AND state='pending'"),1);
        assert_eq!(f.sample().counts.pending, 0);
    }

    #[test]
    fn destination_veto_rejects_the_entire_rename_and_keeps_original_links() {
        let f = Fixture::new();
        f.set(1, "old");
        f.scan(ScanMode::Full);
        f.enable();
        f.start(true);
        f.wait();
        let id = f.value("SELECT tag_id FROM work_tags");
        let rename = |token: Option<&str>| change(&f, id, "old", "author", "target", "ip", token);
        let plan = rename(None).unwrap();
        f.db.write(|tx|{
            let dest=tags::get_or_create(tx,Ns::Ip,"target",3)?;
            tx.execute("INSERT INTO tag_vetoes(work_id,tag_id,created_at) SELECT work_id,?1,1 FROM work_tags",[dest])?;
            Ok(())
        }).unwrap();
        assert!(rename(plan["token"].as_str())
            .unwrap_err()
            .to_string()
            .contains("保留原标签"));
        assert!(rename(None).is_err());
        assert_eq!(
            f.value(
                "SELECT count(*) FROM work_tags w JOIN tags t ON w.tag_id=t.id WHERE t.name='old'"
            ),
            1
        );
        assert_eq!(f.value("SELECT count(*) FROM tag_vetoes"), 1);
    }

    fn custom_words(words: &[&str]) -> Fixture {
        let f = Fixture::new();
        f.set(1, "placeholder");
        let json = serde_json::json!({"gmetadata":[{"gid":1,"filecount":"1","tags":words}]});
        fs::write(f.root.join("work-1/metadata.json"), json.to_string()).unwrap();
        f.scan(ScanMode::Full);
        f.enable();
        f
    }

    #[test]
    fn legacy_language_key_keeps_later_evidence_protected() {
        let f = custom_words(&["language:chinese"]);
        f.db.write(|tx| {
            tags::get_or_create(tx, Ns::Language, "汉语", 1)?;
            Ok(())
        })
        .unwrap();
        save(
            &f.db,
            &f.uid,
            true,
            true,
            Rules {
                language: Mode::Auto,
                ..rules()
            },
            true,
        )
        .unwrap();
        let first = f.start(true);
        f.wait();
        assert_eq!(
            f.value("SELECT count(*) FROM local_changes WHERE norm='汉语'"),
            1
        );
        f.set(2, "next");
        fs::copy(
            f.root.join("work-1/metadata.json"),
            f.root.join("work-2/metadata.json"),
        )
        .unwrap();
        f.db.write(|tx|{
            tx.execute("INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
             SELECT work_id,root_id,'work-2','work-2',format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id FROM editions WHERE id=1",[])?;
            Ok(())
        }).unwrap();
        f.start(true);
        f.wait();
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE norm='汉语'"),
            2
        );
        assert_eq!(undo(&f.db, &f.uid, first, true).unwrap().protected, 1);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
    }

    #[test]
    fn five_language_spellings_preview_and_import_one_existing_identity() {
        let f = custom_words(&["language:chinese", "Chinese", "汉语", "中文", "中国語"]);
        let id =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Language, "中文", 1))
                .unwrap();
        save(
            &f.db,
            &f.uid,
            true,
            true,
            Rules {
                language: Mode::Auto,
                ..rules()
            },
            true,
        )
        .unwrap();
        let sample = f.sample();
        assert_eq!(sample.works[0].tags.len(), 5);
        assert!(sample.works[0]
            .tags
            .iter()
            .all(|d| d.namespace == "language" && d.name == "中文"));
        assert_eq!(sample.counts.added, 1);
        f.start(true);
        assert_eq!(f.wait().counts.added, 1);
        assert_eq!(
            f.value("SELECT count(*) FROM tags WHERE namespace='language'"),
            1
        );
        assert_eq!(
            f.value("SELECT tag_id FROM work_tags WHERE work_id=1"),
            id.0
        );
        assert_eq!(f.sample().counts.added, 0);
        let view = serde_json::to_value(
            benzi_core::local_metadata::mapping::vocabulary(&f.db, &f.uid, &Dictionary::default())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(view["rows"].as_array().unwrap().len(), 5);
        assert!(view["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["target"]["id"] == id.0 && row["target"]["workCount"] == 1));
    }

    #[test]
    fn renamed_credit_needs_explicit_mapping_and_unrelated_veto_does_not_spread() {
        use benzi_core::local_metadata::mapping::{self, Action, Rule};
        for ns in ["author", "circle"] {
            let f = custom_words(&["dawn", "other:evening"]);
            let id =
                f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "dawn", 1))
                    .unwrap();
            let rename =
                |token: Option<&str>| change(&f, id.0, "dawn", "content", "newname", ns, token);
            let plan = rename(None).unwrap();
            rename(plan["token"].as_str()).unwrap();
            let sample = f.sample();
            let item = sample.works[0]
                .tags
                .iter()
                .find(|t| t.raw_tag == "dawn")
                .unwrap();
            assert_eq!((&*item.action, &*item.reason), ("skipped", "needs_mapping"));
            assert_eq!(item.namespace, ns);
            f.start(true);
            f.wait();
            assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
            let credit = if ns == "author" {
                Ns::Author
            } else {
                Ns::Circle
            };
            f.db.write(|tx| {
                let other = tags::get_or_create(tx, Ns::Character, "dawn", 1)?;
                tx.execute(
                    "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,?1,1)",
                    [other],
                )?;
                Ok(())
            })
            .unwrap();
            assert!(f.sample().works[0]
                .tags
                .iter()
                .any(|t| t.raw_tag == "dawn" && t.reason == "ambiguous"));
            mapping::save(
                &f.db,
                &f.uid,
                vec![Rule {
                    raw_tag: "dawn".into(),
                    action: Action::Map,
                    namespace: Some(credit),
                    name: Some("newname".into()),
                }],
            )
            .unwrap();
            let expected = if credit == Ns::Author {
                "auto"
            } else {
                "pending"
            };
            assert!(f.sample().works[0]
                .tags
                .iter()
                .any(|t| t.raw_tag == "dawn" && t.action == expected));
        }
    }

    #[test]
    fn coalesces_old_pending_evidence_and_prefers_confirmed_relationships() {
        use benzi_core::local_metadata::mapping::{self, Action, Rule};
        for (words, existing, expected_pending) in [
            (["group:a", "group:b"], false, 1),
            (["group:a", "artist:b"], false, 0),
            (["group:a", "group:b"], true, 0),
        ] {
            let f = custom_words(&words);
            let first = f.start(true);
            f.wait();
            let id =
                f.db.write(move |tx| {
                    let id = tags::get_or_create(tx, Ns::Content, "shared", 1)?;
                    if existing {
                        tags::add_manual(tx, WorkId(1), id, 2)?;
                    }
                    Ok(id)
                })
                .unwrap();
            let rules = words.map(|raw| Rule {
                raw_tag: raw.into(),
                action: Action::Map,
                namespace: Some(Ns::Content),
                name: Some("shared".into()),
            });
            mapping::save(&f.db, &f.uid, Vec::from(rules)).unwrap();
            let rename = |token: Option<&str>| {
                change(&f, id.0, "shared", "content", "final", "content", token)
            };
            let plan = rename(None).unwrap();
            assert_eq!(plan["historyWorks"], 1);
            let result = rename(plan["token"].as_str()).unwrap();
            assert_eq!(result["tag"]["workCount"], 1 - expected_pending);
            assert_eq!(
                f.value("SELECT count(*) FROM tag_suggestions"),
                expected_pending
            );
            assert_eq!(f.value("SELECT count(*) FROM local_evidence WHERE ns='content' AND norm='final' AND active=1"),1);
            assert_eq!(f.value("SELECT count(*) FROM local_evidence WHERE ns='' AND json_extract(norm,'$[1][1]')='final' AND active=1"),1);
            assert_eq!(
                f.value("SELECT count(*) FROM local_changes WHERE protected=1"),
                2
            );
            assert_eq!(undo(&f.db, &f.uid, first, false).unwrap().removable, 0);
            assert_eq!(f.sample().counts.pending, 0);
        }
    }

    #[test]
    fn undone_synonyms_and_normal_entries_cannot_replay_after_remapping() {
        use benzi_core::local_metadata::mapping::{self, Action, Rule};
        let f = custom_words(&["artist:a", "artist:b"]);
        let map = |raw: &str, name: &str| Rule {
            raw_tag: raw.into(),
            action: Action::Map,
            namespace: Some(Ns::Author),
            name: Some(name.into()),
        };
        mapping::save(
            &f.db,
            &f.uid,
            vec![map("artist:a", "shared"), map("artist:b", "shared")],
        )
        .unwrap();
        let first = f.start(true);
        f.wait();
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE ns=''"),
            1
        );
        assert_eq!(undo(&f.db, &f.uid, first, true).unwrap().removable, 1);
        mapping::save(
            &f.db,
            &f.uid,
            vec![map("artist:a", "left"), map("artist:b", "right")],
        )
        .unwrap();
        f.scan(ScanMode::Full);
        f.wait();
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE active=-1"),
            2
        );
        f.start(true);
        assert_eq!(f.wait().counts.added, 2);
    }

    #[test]
    fn shared_skip_clear_rejects_stale_local_restore_and_never_cancels_active_jobs() {
        use benzi_core::{
            local_metadata::mapping::{self, Action, Rule},
            online,
        };
        let f = custom_words(&["artist:x"]);
        let rule = |action: Action| Rule {
            raw_tag: "artist:x".into(),
            action,
            namespace: None,
            name: None,
        };
        let map = Rule {
            namespace: Some(Ns::Author),
            name: Some("custom".into()),
            ..rule(Action::Map)
        };
        mapping::save(&f.db, &f.uid, vec![map.clone()]).unwrap();
        mapping::save(&f.db, &f.uid, vec![rule(Action::Block)]).unwrap();
        let earlier = status(&f.db).unwrap();
        f.db.write(|tx| online::set(tx, "artist", " Ｘ ", "clear", None, 1))
            .unwrap();
        assert!(mapping::save_confirmed(
            &f.db,
            &f.uid,
            vec![rule(Action::Clear)],
            Confirmation {
                revision: Some(earlier.revision),
                cancel_batch_ids: vec![]
            }
        )
        .is_err());
        assert_eq!(mapping::list(&f.db, &f.uid).unwrap(), [map]);
        let batch = f.start(true);
        let before = status(&f.db).unwrap();
        assert!(f
            .db
            .write(|tx| online::set(tx, "artist", "X", "skip", None, 2))
            .is_err());
        assert_eq!(status(&f.db).unwrap(), before);
        assert_eq!(before.cancellable_batch_ids, [batch]);
        assert_eq!(f.wait().counts.added, 1);
    }

    #[test]
    fn preview_scope_state_and_cross_library_are_checked() {
        let f = Fixture::new();
        let other = Fixture::new();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        other.set(1, "other");
        other.scan(ScanMode::Full);
        assert!(save(&f.db, &f.uid, true, true, rules(), false).is_err());
        f.enable();
        other.enable();
        let sample = f.sample();
        assert_eq!(sample.counts.added, 1, "{sample:?}");
        assert_eq!(sample.counts.pending, 1);
        assert!(status(&f.db).unwrap().batches.is_empty());
        assert!(start(
            &f.db,
            &f.uid,
            Some(1),
            &sample.token,
            false,
            &Dictionary::default()
        )
        .is_err());
        f.set(1, "two");
        assert!(start(
            &f.db,
            &f.uid,
            None,
            &sample.token,
            false,
            &Dictionary::default()
        )
        .is_err());
        let latest = f.sample();
        save(&f.db, &f.uid, true, true, Rules::default(), false).unwrap();
        assert!(start(
            &f.db,
            &f.uid,
            None,
            &latest.token,
            false,
            &Dictionary::default()
        )
        .is_err());
        let a = f.start(false);
        let b = other.start(false);
        assert_eq!(a, b);
        assert!(control(&other.db, &f.uid, a, "cancel").is_err());
        assert!(undo(&other.db, &f.uid, a, true).is_err());
        control(&f.db, &f.uid, a, "pause").unwrap();
        assert_eq!(f.wait().state, "paused");
        control(&f.db, &f.uid, a, "resume").unwrap();
        assert_eq!(f.wait().counts.pending, 2);
        control(&other.db, &other.uid, b, "cancel").unwrap();
        assert_eq!(other.wait().state, "cancelled");
        assert_eq!(other.value("SELECT count(*) FROM work_tags"), 0);
    }

    #[test]
    fn scan_incremental_sidecar_only_rebuild_veto_and_undo() {
        let f = Fixture::new();
        f.set(1, "old");
        f.scan(ScanMode::Full);
        f.enable();
        f.scan(ScanMode::Incremental);
        f.scan(ScanMode::Incremental);
        assert_eq!(status(&f.db).unwrap().batches.len(), 1);
        assert_eq!(f.wait().total, 0);
        let first = f.start(false);
        let batch = f.wait();
        assert_eq!(batch.counts.added, 1, "{batch:?}");
        f.db.write(|tx| {
            let mut s = settings::get(tx)?;
            s.suggest_auto_accept = vec![Ns::Circle];
            settings::set(tx, &s, 2)
        })
        .unwrap();
        benzi_core::suggestions::generate(&f.db, &[], || false, |_| {}).unwrap();
        let items = f.db.read(|c| suggestions::for_work(c, WorkId(1))).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].origin.as_str(), "local");
        f.set(1, "second");
        f.scan(ScanMode::Incremental);
        let second = f.wait();
        assert_eq!(second.counts.added, 1, "{second:?}");
        f.db.write(move |tx| {
            let id = tags::get_or_create(tx, Ns::Author, "second", 3)?;
            assert!(tags::remove(tx, WorkId(1), id, 4)?);
            let tag = tags::get_or_create(tx, Ns::Author, "old", 3)?;
            tags::add_manual(tx, WorkId(1), tag, 5)?;
            suggestions::reject(tx, &[items[0].id], 6)?;
            Ok(())
        })
        .unwrap();
        assert_eq!(f.sample().counts.blocked, 2);
        let summary = undo(&f.db, &f.uid, first, false).unwrap();
        assert_eq!(summary.protected, 2);
        assert_eq!(summary, undo(&f.db, &f.uid, first, true).unwrap());
        assert_eq!(undo(&f.db, &f.uid, first, true).unwrap(), Undo::default());
        f.start(false);
        f.wait();
        assert_eq!(
            f.value("SELECT count(*) FROM work_tags WHERE source='manual'"),
            1
        );
        assert_eq!(
            f.value("SELECT count(*) FROM work_tags WHERE source<>'manual'"),
            0
        );
        assert_eq!(
            f.value("SELECT count(*) FROM tag_suggestions WHERE state='rejected'"),
            1
        );
        fs::remove_file(f.root.join("work-1/metadata.json")).unwrap();
        f.scan(ScanMode::Incremental);
        f.wait();
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE active=1"),
            0
        );
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
    }

    #[test]
    fn rollback_retry_new_work_and_do_not_replay_undo() {
        let f = Fixture::new();
        f.enable();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        f.db.write(|tx| {
            tx.execute_batch("CREATE TRIGGER synthetic_fail AFTER INSERT ON local_changes BEGIN SELECT RAISE(ABORT,'synthetic'); END;")?;
            Ok(())
        })
        .unwrap();
        let b = f.wait();
        assert_eq!(b.state, "partial", "{b:?}");
        assert_eq!(f.value("SELECT count(*) FROM local_changes"), 0);
        assert_eq!(f.value("SELECT count(*) FROM local_evidence"), 0);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
        f.db.write(|tx| {
            tx.execute_batch("DROP TRIGGER synthetic_fail")?;
            Ok(())
        })
        .unwrap();
        control(&f.db, &f.uid, b.id, "retry").unwrap();
        assert_eq!(f.wait().counts.added, 1);
        assert_eq!(undo(&f.db, &f.uid, b.id, true).unwrap().removable, 2);
        assert_eq!(f.value("SELECT count(*) FROM tag_vetoes"), 0);
        f.scan(ScanMode::Incremental);
        f.wait();
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions"), 0);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
        f.start(false);
        assert_eq!(f.wait().counts.added, 1);
    }

    #[test]
    fn recovered_job_overrides_neither_manual_data_nor_a_reassigned_edition() {
        let f = Fixture::new();
        f.set(1, "one");
        f.set(2, "two");
        f.scan(ScanMode::Full);
        f.enable();
        let batch = f.start(false);
        f.db.write(move |tx| {
            // 模拟在下一项之前退出，随后用户更改标签、版本改归别的作品。
            tx.execute("UPDATE jobs SET state='running' WHERE id=(SELECT job_id FROM local_batches WHERE id=?1)", [batch])?;
            tx.execute("UPDATE local_batches SET state='running' WHERE id=?1", [batch])?;
            let first = tx.query_row("SELECT work_id FROM editions WHERE rel_path='work-1'", [], |r| r.get::<_, WorkId>(0))?;
            let tag = tags::get_or_create(tx, Ns::Author, "one", 1)?;
            tags::add_manual(tx, first, tag, 1)?;
            tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(30,'new','new',0,0)", [])?;
            tx.execute("UPDATE editions SET work_id=30 WHERE rel_path='work-2'", [])?;
            Ok(())
        })
        .unwrap();
        let b = f.wait();
        assert_eq!(b.state, "partial");
        assert_eq!(b.counts.failed, 1);
        assert_eq!(b.counts.existing, 1);
        assert_eq!(
            f.value("SELECT count(*) FROM work_tags WHERE source='manual'"),
            1
        );
        assert_eq!(
            f.value("SELECT count(*) FROM work_tags WHERE source<>'manual'"),
            0
        );
        assert_eq!(
            f.value("SELECT count(*) FROM tag_suggestions WHERE work_id=30"),
            0
        );
        assert_eq!(undo(&f.db, &f.uid, batch, true).unwrap().removable, 1);
    }

    #[test]
    fn later_evidence_and_confirmed_suggestion_are_protected() {
        let f = Fixture::new();
        f.enable();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        let first = f.wait();
        f.db.write(|tx| {
            let id = suggestions::for_work(tx, WorkId(1))?[0].id;
            assert_eq!(suggestions::accept(tx, &[id], 5)?.count, 1);
            Ok(())
        })
        .unwrap();
        // 增加另一个版本留下独立证据，旧批撤销不能带走确认关系。
        f.set(2, "one");
        fs::copy(
            f.root.join("work-1/metadata.json"),
            f.root.join("work-2/metadata.json"),
        )
        .unwrap();
        f.db.write(|tx| {
            tx.execute(
                "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
             SELECT work_id,root_id,'work-2','work-2',format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id FROM editions WHERE id=1",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        f.start(false);
        f.wait();
        assert_eq!(undo(&f.db, &f.uid, first.id, true).unwrap().protected, 2);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 2);
    }

    #[test]
    fn translated_key_survives_reimport_case_and_veto() {
        let f = Fixture::new();
        f.enable();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        f.wait();
        f.db.write(|tx| {
            let tag = tags::get_or_create(tx, Ns::Author, "one", 3)?;
            assert!(tags::remove(tx, WorkId(1), tag, 4)?);
            let items = suggestions::for_work(tx, WorkId(1))?;
            suggestions::reject(tx, &[items[0].id], 5)?;
            Ok(())
        })
        .unwrap();
        f.set(1, "ONE");
        let dict = Dictionary::parse(
            serde_json::json!({"version":5,"data":[
          {"namespace":"artist","data":{"ONE":{"name":"译名变更"}}},
          {"namespace":"group","data":{"circle":{"name":"社团译名"}}}]})
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        let p = preview(&f.db, &f.uid, None, &dict).unwrap();
        assert_eq!(p.counts.blocked, 2, "{p:?}");
        assert_eq!(p.counts.added, 0);
        assert_eq!(p.counts.pending, 0);
    }

    #[test]
    fn filename_first_rebuild_preserves_approved_local_suggestion_and_its_id() {
        for mode in [Mode::Pending, Mode::Skip] {
            let f = Fixture::new();
            f.set(1, "one");
            f.scan(ScanMode::Full);
            f.db.write(|tx| {
                tx.execute(
                    "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
                  VALUES(1,'circle','circle','circle',0.8,'filename',1,1)",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
            let old = f.value("SELECT id FROM tag_suggestions");
            save(
                &f.db,
                &f.uid,
                true,
                true,
                Rules {
                    circle: mode,
                    ..rules()
                },
                true,
            )
            .unwrap();
            f.start(false);
            f.wait();
            benzi_core::suggestions::generate(&f.db, &[], || false, |_| {}).unwrap();
            if mode == Mode::Skip {
                assert_eq!(f.value("SELECT count(*) FROM tag_suggestions"), 0);
            } else {
                assert_eq!(
                    f.value("SELECT id FROM tag_suggestions WHERE origin='local'"),
                    old
                );
                f.scan(ScanMode::Incremental);
                f.wait();
                assert_eq!(
                    f.value("SELECT id FROM tag_suggestions WHERE origin='local'"),
                    old
                );
            }
        }
    }

    #[test]
    fn filename_evidence_appearing_after_local_protects_undo() {
        let f = Fixture::new();
        f.enable();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        let first = f.wait();
        f.db.write(|tx| {
            tx.execute(
                "UPDATE editions SET name='[circle (one)] synthetic' WHERE id=1",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        benzi_core::suggestions::generate(&f.db, &[], || false, |_| {}).unwrap();
        let u = undo(&f.db, &f.uid, first.id, true).unwrap();
        assert_eq!(u.protected, 2);
        assert_eq!(
            f.value("SELECT count(*) FROM tag_suggestions WHERE name='circle'"),
            1
        );
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
    }

    #[test]
    fn only_explicit_online_selection_protects_local_changes() {
        use benzi_core::online;
        let f = Fixture::new();
        f.enable();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        let raw = vec!["artist:one".to_owned(), "group:circle".to_owned()];
        let preview =
            f.db.read(|c| online::preview(c, WorkId(1), "eh", &raw, &Dictionary::default()))
                .unwrap();
        assert!(preview.iter().all(|d| d.default_selected));
        let first = f.wait();
        let commit = |tags: Vec<String>, defaults_only: bool| {
            f.db.write(move |tx| {
                let source = online::WorkOnlineRef {
                    provider: "eh".into(),
                    external_id: "1".into(),
                    extra_json: None,
                    fetched_at: 92,
                };
                assert_eq!(
                    online::apply(
                        tx,
                        WorkId(1),
                        &source,
                        &tags,
                        &Dictionary::default(),
                        defaults_only
                    )?
                    .0,
                    0
                );
                Ok(())
            })
            .unwrap()
        };
        commit(raw.clone(), true);
        commit(vec![], false);
        assert_eq!(undo(&f.db, &f.uid, first.id, false).unwrap().removable, 2);
        commit(raw[..1].to_vec(), false);
        assert_eq!(undo(&f.db, &f.uid, first.id, false).unwrap().protected, 1);
        commit(raw[1..].to_vec(), false);
        assert_eq!(undo(&f.db, &f.uid, first.id, true).unwrap().protected, 2);
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions WHERE origin='online' AND source_provider='eh'"), 1);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
    }

    #[test]
    fn retry_preserves_actual_changes_and_updates_same_batch_evidence() {
        let f = Fixture::new();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        f.enable();
        f.set(2, "one");
        let a = f.root.join("work-1/metadata.json");
        let b = f.root.join("work-2/metadata.json");
        fs::write(&b, "{").unwrap();
        f.db.write(|tx| {
            tx.execute(
                "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
              SELECT work_id,root_id,'work-2','work-2',format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id FROM editions WHERE id=1",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let id = f.start(false);
        let first = f.wait();
        assert_eq!(first.state, "partial");
        assert_eq!(first.counts.added, 1);
        assert_eq!(first.counts.pending, 1);
        let mut text = fs::read_to_string(&a).unwrap();
        text.push(' ');
        fs::write(&a, &text).unwrap();
        fs::write(&b, text).unwrap();
        control(&f.db, &f.uid, id, "retry").unwrap();
        let queued = status(&f.db).unwrap().batches.remove(0);
        assert_eq!(queued.counts.added, 1);
        assert_eq!(queued.counts.pending, 1);
        let last = f.wait();
        assert_eq!(last.state, "completed");
        assert_eq!(last.counts.checked, 1);
        assert_eq!(last.counts.added, 1);
        assert_eq!(last.counts.pending, 1);
        assert_eq!(last.counts.existing, 0);
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE active=1"),
            4
        );
        assert_eq!(
            f.value("SELECT count(DISTINCT revision) FROM local_evidence"),
            1
        );
        assert_eq!(undo(&f.db, &f.uid, id, true).unwrap().removable, 2);
    }

    fn scope(f: &Fixture) -> Selection {
        Selection {
            library_uid: f.uid.clone(),
            recursive: true,
            ..Selection::default()
        }
    }

    #[test]
    fn discovery_cancels_before_next_work_then_retries_read_only() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let f = Fixture::new();
        for n in 1..=4 {
            f.set(n, "one");
        }
        f.scan(ScanMode::Full);
        f.enable();
        let dict = Dictionary::default();
        let cancelled = AtomicBool::new(false);
        let result = discover_cancellable(
            &f.db,
            scope(&f),
            &dict,
            |checked, total| {
                assert_eq!(total, 4);
                assert!(checked <= 1);
                if checked == 1 {
                    cancelled.store(true, Ordering::Relaxed);
                }
            },
            &cancelled,
        );
        assert!(result.is_err());
        assert!(cancelled.load(Ordering::Relaxed));
        let (found, _) = discover(&f.db, scope(&f), &dict, |_, _| {}).unwrap();
        assert_eq!(found.valid_works, 4);
        assert!(status(&f.db).unwrap().batches.is_empty());
    }

    #[test]
    fn discovery_fills_sample_after_missing_and_tracks_progress() {
        let f = Fixture::new();
        for n in 1..=75 {
            if n <= 40 {
                let folder = f.root.join(format!("blank-{n}"));
                fs::create_dir_all(&folder).unwrap();
                fs::write(folder.join("page.jpg"), b"synthetic").unwrap();
            } else {
                f.set(n, "one");
            }
        }
        fs::write(f.root.join("work-41/metadata.json"), "{").unwrap();
        f.scan(ScanMode::Full);
        f.enable();
        let d = Dictionary::default();
        let steps = std::cell::Cell::new((-1, 0));
        let now = Instant::now();
        let (found, mut cache) = discover(&f.db, scope(&f), &d, |n, t| {
            assert_eq!(n, steps.get().0 + 1);
            steps.set((n, t));
        })
        .unwrap();
        let elapsed = now.elapsed();
        assert_eq!(steps.get(), (75, 75));
        assert_eq!(
            (
                found.sample.total,
                found.valid_works,
                found.missing,
                found.abnormal,
                found.skipped
            ),
            (75, 34, 40, 1, 0)
        );
        assert_eq!(found.issues.len(), 1);
        assert_eq!(found.sample.works.len(), 30);
        assert_eq!(found.sample.counts.checked, 30);
        assert_eq!(found.sample.counts.skipped, 0);
        let mut selection = scope(&f);
        selection.excluded_raw_tags.insert("artist:one".into());
        let now = Instant::now();
        let revised = recalculate(&f.db, &mut cache, selection.clone(), &d).unwrap();
        eprintln!(
            "75 works discovery {elapsed:?}, recalculation {:?}",
            now.elapsed()
        );
        assert_eq!(revised.sample.counts.added, 0);
        assert_eq!(revised.sample.counts.pending, 30);
        assert_eq!(revised.sample.counts.skipped, 0);
        assert!(revised
            .sample
            .works
            .iter()
            .zip(&found.sample.works)
            .all(|(a, b)| a.work_id == b.work_id));
        assert!(execute(
            &f.db,
            selection.clone(),
            &found.sample.token,
            false,
            &d,
            |_, _| {}
        )
        .is_err());
        let id = execute(
            &f.db,
            selection.clone(),
            &revised.sample.token,
            false,
            &d,
            |_, _| {},
        )
        .unwrap();
        let batch = f.wait();
        assert_eq!(
            (
                batch.id,
                batch.total,
                batch.counts.pending,
                batch.counts.added
            ),
            (id, 30, 30, 0)
        );
        assert_eq!(undo(&f.db, &f.uid, id, true).unwrap().removable, 30);
        let (all, _) = discover(&f.db, selection.clone(), &d, |_, _| {}).unwrap();
        let id = execute(&f.db, selection, &all.sample.token, true, &d, |_, _| {}).unwrap();
        let batch = f.wait();
        assert_eq!(
            (
                batch.id,
                batch.total,
                batch.counts.pending,
                batch.counts.added
            ),
            (id, 34, 34, 0)
        );
        assert_eq!(
            f.value("SELECT count(*) FROM local_evidence WHERE ns='author'"),
            0
        );
        assert_eq!(f.sample().counts.added, 30);
    }

    #[test]
    fn directory_and_shelf_exclude_unselected_editions() {
        let f = Fixture::new();
        for (n, dir) in [(1, "a"), (2, "a/nested"), (3, "aa"), (4, "a"), (5, "other")] {
            let folder = f.root.join(dir).join(format!("work-{n}"));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("page.jpg"), b"synthetic").unwrap();
            fs::write(
                folder.join("ComicInfo.xml"),
                format!(
                    "<ComicInfo><Tags>artist:name{n}</Tags><PageCount>1</PageCount></ComicInfo>"
                ),
            )
            .unwrap();
        }
        f.scan(ScanMode::Full);
        f.enable();
        f.db.write(|tx|{
            tx.execute("UPDATE editions SET work_id=(SELECT work_id FROM editions WHERE rel_path='a/work-4') WHERE rel_path='other/work-5'",[])?;
            Ok(())
        }).unwrap();
        assert_eq!(
            folders(&f.db, &f.uid, 1).unwrap(),
            ["a", "a/nested", "aa", "other"]
        );
        assert!(folders(&f.db, "other", 1).is_err());
        let dict = Dictionary::default();
        let mut selection = scope(&f);
        selection.root_id = Some(1);
        for bad in ["../a", "/a", "a//b", "C:/a", "a\\b", "a/./b"] {
            selection.directory = Some(bad.into());
            assert!(discover(&f.db, selection.clone(), &dict, |_, _| {}).is_err());
        }
        selection.directory = Some("a".into());
        let (recursive, _) = discover(&f.db, selection.clone(), &dict, |_, _| {}).unwrap();
        assert_eq!(
            (
                recursive.sample.total,
                recursive.valid_works,
                recursive.abnormal
            ),
            (3, 2, 1)
        );
        assert_eq!(recursive.issues[0].editions.len(), 1);
        assert_eq!(recursive.issues[0].editions[0].reason, "outside_scope");
        selection.recursive = false;
        let (local, mut cache) = discover(&f.db, selection.clone(), &dict, |_, _| {}).unwrap();
        assert_eq!((local.sample.total, local.valid_works), (2, 1));
        let mut shelf = scope(&f);
        shelf.work_ids.insert(local.sample.works[0].work_id);
        assert!(recalculate(&f.db, &mut cache, shelf.clone(), &dict).is_err());
        let (selected, _) = discover(&f.db, shelf.clone(), &dict, |_, _| {}).unwrap();
        assert_eq!((selected.sample.total, selected.valid_works), (1, 1));
        assert!(execute(
            &f.db,
            shelf.clone(),
            &local.sample.token,
            true,
            &dict,
            |_, _| {}
        )
        .is_err());
        shelf.work_ids.insert(999);
        assert!(discover(&f.db, shelf, &dict, |_, _| {}).is_err());
        execute(
            &f.db,
            selection,
            &local.sample.token,
            true,
            &dict,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(f.wait().counts.added, 1);
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 1);
    }

    #[test]
    fn scope_rechecks_sidecar_before_write_and_on_retry() {
        let f = Fixture::new();
        f.set(1, "one");
        f.scan(ScanMode::Full);
        f.enable();
        let dict = Dictionary::default();
        let mut selection = scope(&f);
        selection.excluded_raw_tags.insert("group:circle".into());
        let (found, mut cache) = discover(&f.db, selection.clone(), &dict, |_, _| {}).unwrap();
        let submit = || {
            execute(
                &f.db,
                selection.clone(),
                &found.sample.token,
                false,
                &dict,
                |_, _| {},
            )
        };
        f.set(1, "two");
        assert_eq!(
            recalculate(&f.db, &mut cache, selection.clone(), &dict).unwrap(),
            found
        );
        assert!(submit().is_err());
        assert!(status(&f.db).unwrap().batches.is_empty());
        f.set(1, "one");
        let id = submit().unwrap();
        f.set(1, "two");
        assert_eq!(f.wait().state, "partial");
        control(&f.db, &f.uid, id, "retry").unwrap();
        assert_eq!(f.wait().state, "partial");
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
        f.set(1, "one");
        control(&f.db, &f.uid, id, "retry").unwrap();
        let batch = f.wait();
        assert_eq!((batch.counts.added, batch.counts.pending), (1, 0));
        assert_eq!(
            f.value("SELECT count(*) FROM tag_suggestions WHERE origin='local'"),
            0
        );
        assert_eq!(undo(&f.db, &f.uid, id, true).unwrap().removable, 1);
        assert_eq!(f.sample().counts.pending, 1);
    }

    #[test]
    fn sample_limit_and_queue_throughput() {
        let f = Fixture::new();
        f.enable();
        for i in 1..=36 {
            f.set(i, "artist");
        }
        let t = Instant::now();
        f.scan(ScanMode::Full);
        let full = t.elapsed();
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 0);
        assert_eq!(f.sample().works.len(), 30);
        let t = Instant::now();
        let b = f.wait();
        let queue = t.elapsed();
        assert_eq!(b.counts.added, 36, "{b:?}");
        assert_eq!(b.counts.failed, 0);
        let t = Instant::now();
        f.scan(ScanMode::Incremental);
        let incremental = t.elapsed();
        let t = Instant::now();
        f.wait();
        let check = t.elapsed();
        assert_eq!(f.value("SELECT count(*) FROM work_tags"), 36);
        assert_eq!(f.value("SELECT count(*) FROM tag_suggestions"), 36);
        eprintln!("synthetic=36 full={full:?} queue={queue:?} incremental={incremental:?} recheck={check:?}");
        let id = f.start(true);
        let b = f.wait();
        assert_eq!(b.id, id);
        assert_eq!(b.total, 36);
        assert_eq!(b.counts.added, 0);
    }
}
