//! 真实双根归档后，预览、主动导入与扫描分别核对旧关系和本库选择。
#![cfg(windows)]

use benzi_core::{
    db::{
        partition::{self, Binding, Choice, Decision},
        repo::{suggestions, tags, tags::TagNamespace as Ns, RootId, VolumeId, WorkId},
        LibraryDb,
    },
    jobs::{
        Job, JobContext, JobError, JobHandler, JobOutcome, Scheduler, SchedulerConfig, VolumeState,
    },
    local_import::{self, Batch, Sample},
    local_metadata::{
        mapping::{self, Action, Rule},
        Mode, Rules,
    },
    online::Dictionary,
    scan::{run_scan, ScanMode, ScanRequest},
};
use rusqlite::Connection;
use std::{
    fs,
    sync::{atomic::AtomicBool, Arc},
    thread,
    time::{Duration, Instant},
};
use tempfile::{tempdir, TempDir};

struct Handler(Arc<LibraryDb>);
impl JobHandler for Handler {
    fn kind(&self) -> &'static str {
        "local_import"
    }
    fn run(&self, j: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        local_import::run(&self.0, j, ctx, Arc::new(Dictionary::default()), |_| {})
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

struct Library {
    db: Arc<LibraryDb>,
    uid: String,
}

impl Library {
    fn enable(db: LibraryDb) -> Self {
        let uid = local_import::status(&db).unwrap().library_uid;
        local_import::save(
            &db,
            &uid,
            true,
            true,
            Rules {
                author: Mode::Auto,
                ..Rules::default()
            },
            true,
        )
        .unwrap();
        Self {
            db: Arc::new(db),
            uid,
        }
    }

    fn sample(&self) -> Sample {
        local_import::preview(&self.db, &self.uid, None, &Dictionary::default()).unwrap()
    }

    fn import(&self) -> Batch {
        let id = local_import::start(
            &self.db,
            &self.uid,
            None,
            &self.sample().token,
            true,
            &Dictionary::default(),
        )
        .unwrap();
        let batch = self.wait();
        assert_eq!(batch.id, id);
        batch
    }

    fn wait(&self) -> Batch {
        let handler = Arc::new(Handler(self.db.clone()));
        let s = Scheduler::start(
            self.db.clone(),
            vec![handler.clone()],
            handler,
            SchedulerConfig::default(),
            Box::new(|_| {}),
        )
        .unwrap();
        s.wake();
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let batch = local_import::status(&self.db).unwrap().batches.remove(0);
            // 批次先提交 completed，调度器之后才提交 done。提前关闭会留下运行中的任务。
            let job = self
                .db
                .read(|c| {
                    Ok(c.query_row(
                        "SELECT j.state FROM jobs j JOIN local_batches b ON b.job_id=j.id
                         WHERE b.id=?1 AND j.kind='local_import'",
                        [batch.id],
                        |row| row.get::<_, String>(0),
                    )?)
                })
                .unwrap();
            if !matches!(batch.state.as_str(), "queued" | "running")
                && !matches!(job.as_str(), "queued" | "running")
            {
                s.shutdown(Duration::from_secs(3)).unwrap();
                assert_eq!(job, "done", "{batch:?}");
                assert_eq!(batch.state, "completed", "{batch:?}");
                assert_eq!(batch.total, 1);
                return batch;
            }
            assert!(Instant::now() < until, "{batch:?}, job={job}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn count(&self, sql: &str) -> i64 {
        self.db
            .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
            .unwrap()
    }

    fn remap(&self, rules: Vec<Rule>) {
        mapping::save(&self.db, &self.uid, rules).unwrap();
    }
}

fn map(raw: &str, name: &str) -> Rule {
    Rule {
        raw_tag: raw.into(),
        action: Action::Map,
        namespace: Some(Ns::Author),
        name: Some(name.into()),
    }
}

const RAW: &str = "artist:primary";
fn split(choice: Choice) -> (TempDir, Library) {
    split_after(choice, true, |_| {})
}

fn original(manual: bool) -> (TempDir, Library) {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("src");
    let db = LibraryDb::open(&data).unwrap();
    let serial = benzi_platform::volume_of(tmp.path()).unwrap().serial;
    for id in [1, 2] {
        let root = tmp.path().join(format!("root{id}"));
        let work = root.join("item");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("page.jpg"), b"synthetic").unwrap();
        fs::write(
            work.join("metadata.json"),
            serde_json::json!({"gmetadata":[{"gid":1,"filecount":"1",
            "tags":[RAW,"artist:removed","group:pending","group:refused"]}]})
            .to_string(),
        )
        .unwrap();
        let (_, relative) = benzi_platform::split_volume_path(&root).unwrap();
        db.write(move |tx| {
            tx.execute(
                "INSERT OR IGNORE INTO volumes(id,serial,last_seen_at) VALUES(1,?1,1)",
                [serial],
            )?;
            tx.execute(
                "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(?1,1,?2,?3,1)",
                rusqlite::params![id, relative, format!("root{id}")],
            )?;
            Ok(())
        })
        .unwrap();
    }
    db.write(|tx| {
        tx.execute_batch("INSERT INTO meta VALUES('data_generation','1');
        INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'shared','shared',1,1);
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        VALUES(1,1,1,'item','item','folder',1,1,1,1,1,0),(2,1,2,'item','item','folder',1,1,1,1,1,0);")?;
        Ok(())
    })
    .unwrap();
    let source = Library::enable(db);
    source.remap(vec![map(RAW, "原名")]);
    let first = source.import();
    assert_eq!(
        (first.counts.added, first.counts.pending),
        (2, 2),
        "{first:?}"
    );
    source
        .db
        .write(move |tx| {
            if manual {
                let tag = tags::get_or_create(tx, Ns::Author, "原名", 7)?;
                tags::add_manual(tx, WorkId(1), tag, 7)?;
            }
            let removed = tags::get_or_create(tx, Ns::Author, "removed", 8)?;
            assert!(tags::remove(tx, WorkId(1), removed, 8)?);
            let refused = suggestions::for_work(tx, WorkId(1))?
                .into_iter()
                .find(|i| i.name == "refused")
                .unwrap();
            suggestions::reject(tx, &[refused.id], 9)?;
            Ok(())
        })
        .unwrap();
    (tmp, source)
}

fn split_paths(
    choice: Choice,
    manual: bool,
    before: impl FnOnce(&Library),
) -> (TempDir, std::path::PathBuf) {
    let (tmp, source) = original(manual);
    let data = tmp.path().join("src");
    before(&source);
    let binding = Binding {
        uid: source.uid,
        generation: 1,
        registry_revision: 1,
    };
    drop(source.db);
    let src = Connection::open(data.join("library.db")).unwrap();
    let preview = partition::preview(&src, &binding, &[2]).unwrap();
    let decisions = preview
        .details()
        .conflicts
        .iter()
        .map(|c| Decision {
            key: c.key.clone(),
            choice: if c.key == "work:1:tags" {
                choice
            } else {
                Choice::Both
            },
        })
        .collect::<Vec<_>>();
    let staged = partition::stage(&src, &binding, &preview, &decisions, tmp.path()).unwrap();
    partition::verify(&src, &binding, &preview, &decisions, tmp.path(), &staged).unwrap();
    let path = tmp.path().join(staged.operation_id);
    (tmp, path)
}

fn split_after(choice: Choice, manual: bool, before: impl FnOnce(&Library)) -> (TempDir, Library) {
    let (tmp, path) = split_paths(choice, manual, before);
    let moved = Library::enable(LibraryDb::open(path.join("moved")).unwrap());
    assert_eq!(
        moved.count("SELECT count(*) FROM local_evidence JOIN local_history USING(batch)"),
        4
    );
    assert!(mapping::list(&moved.db, &moved.uid).unwrap().is_empty());
    (tmp, moved)
}

#[test]
fn explicit_mapping_after_split_is_previewed_and_committed_once() {
    let (_tmp, moved) = split(Choice::Retained);
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 0);
    let words = serde_json::json!({"version":6,"data":[
        {"namespace":"artist","data":{"primary":{"name":"新译名"}}}
    ]});
    let dict = Dictionary::parse(words.to_string().as_bytes()).unwrap();
    let before = local_import::preview(&moved.db, &moved.uid, None, &dict).unwrap();
    let old = before.works[0]
        .tags
        .iter()
        .find(|d| d.raw_tag == RAW)
        .unwrap();
    assert_eq!(old.reason, "mapping_changed", "{old:?}");
    moved.remap(vec![map(RAW, "本库指定")]);
    let p = moved.sample();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    assert_eq!(item.name, "本库指定");
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 0);
    moved.import();
    let added = moved.count(
        "SELECT count(*) FROM work_tags w JOIN tags t ON w.tag_id=t.id WHERE name='本库指定'",
    );
    assert_eq!((item.action.as_str(), added), ("auto", 1));
    assert_eq!(moved.import().counts.added, 0);
    assert_eq!(
        moved.count("SELECT count(*) FROM local_evidence WHERE norm='本库指定'"),
        1
    );
    // 已经有本库证据后，即使批量重算清掉了旧关联，也不允许套用归档例外。
    moved
        .db
        .write(|tx| tags::delete_source(tx, WorkId(1), tags::TagSource::Rule))
        .unwrap();
    moved.remap(vec![map(RAW, "另一个指定")]);
    let p = moved.sample();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    assert_eq!(item.reason, "mapping_changed");
    moved.import();
    assert_eq!(
        moved.count("SELECT count(*) FROM tags WHERE name='另一个指定'"),
        0
    );
}

#[test]
fn remapping_preserves_existing_manual_pending_veto_and_rejected() {
    let (_tmp, moved) = split(Choice::Both);
    moved.remap(vec![
        map(RAW, "new1"),
        map("artist:removed", "new2"),
        map("group:pending", "new3"),
        map("group:refused", "new4"),
    ]);
    let p = moved.sample();
    for (raw, action) in [
        (RAW, "existing"),
        ("artist:removed", "blocked"),
        ("group:pending", "suggested"),
        ("group:refused", "blocked"),
    ] {
        let d = p.works[0].tags.iter().find(|d| d.raw_tag == raw).unwrap();
        assert_eq!(d.action, action, "{d:?}");
    }
    assert_eq!(moved.import().counts.added, 0);
    assert_eq!(
        moved.count("SELECT count(*) FROM work_tags WHERE source='manual'"),
        1
    );
    assert_eq!(moved.count("SELECT count(*) FROM tag_vetoes"), 1);
    assert_eq!(
        moved.count("SELECT count(*) FROM tag_suggestions WHERE state='rejected'"),
        1
    );
    assert_eq!(
        moved.count("SELECT count(*) FROM tag_suggestions WHERE state='pending'"),
        1
    );
}

// 同一分类的旧名再次分给别作，再改名会覆盖全库的 local.renamed 单值。
fn reuse_old(tx: &rusqlite::Transaction<'_>, before_split: bool) {
    tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(2,'other','other',1,1)", []).unwrap();
    if before_split {
        tx.execute("INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
            VALUES(3,2,1,'other','other','folder',1,1,1,1,1,0)", []).unwrap();
    }
    let other = tags::get_or_create(tx, Ns::Author, "原名", 15).unwrap();
    tags::add_manual(tx, WorkId(2), other, 16).unwrap();
    tags::rename(tx, other, "别作新名").unwrap();
}

#[test]
fn renamed_before_split_is_protected_without_copying_personal_rules() {
    let (_tmp, moved) = split_after(Choice::Both, true, |source| {
        source
            .db
            .write(|tx| {
                let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
                tags::rename(tx, id, "拆分前手改名")?;
                reuse_old(tx, true);
                let pending = tags::get_or_create(tx, Ns::Circle, "pending", 13)?;
                tags::rename(tx, pending, "改后待选")?;
                let refused = tags::get_or_create(tx, Ns::Circle, "refused", 14)?;
                tags::rename(tx, refused, "改后拒绝")?;
                let job = tx.query_row(
                    "SELECT id FROM jobs WHERE dedupe_key='suggest_tags:all'",
                    [],
                    |row| row.get(0),
                )?;
                assert!(benzi_core::db::repo::jobs::cancel_active(tx, job, 14)?);
                Ok(())
            })
            .unwrap();
    });
    assert_eq!(
        moved.count("SELECT count(*) FROM settings WHERE key GLOB 'local.renamed.*'"),
        0
    );
    moved.remap(vec![
        map(RAW, "本库指定"),
        map("group:pending", "再次指定"),
        map("group:refused", "拒绝后指定"),
    ]);
    let p = moved.sample();
    let batch = moved.import();
    assert_eq!(batch.counts.added, 0, "{p:?}");
    for (raw, action) in [
        (RAW, "existing"),
        ("group:pending", "suggested"),
        ("group:refused", "blocked"),
    ] {
        let item = p.works[0].tags.iter().find(|d| d.raw_tag == raw).unwrap();
        assert_eq!(item.action, action);
    }
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 1);
}

#[test]
fn merged_veto_before_split_only_protects_the_side_with_the_decision() {
    for choice in [Choice::Both, Choice::Retained] {
        let (_tmp, moved) = split_after(choice, false, |source| {
            source
                .db
                .write(|tx| {
                    let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
                    let merged = tags::get_or_create(tx, Ns::Content, "旧库合并", 11)?;
                    tags::merge(tx, id, merged)?;
                    reuse_old(tx, true);
                    assert!(tags::remove(tx, WorkId(1), merged, 12)?);
                    assert!(tags::is_vetoed(tx, WorkId(1), merged)?);
                    let job = tx.query_row(
                        "SELECT id FROM jobs WHERE dedupe_key='suggest_tags:all'",
                        [],
                        |row| row.get(0),
                    )?;
                    assert!(benzi_core::db::repo::jobs::cancel_active(tx, job, 14)?);
                    Ok(())
                })
                .unwrap();
        });
        let protected = choice == Choice::Both;
        assert_eq!(
            moved.count("SELECT count(*) FROM local_history_targets WHERE target_norm='旧库合并'"),
            i64::from(protected)
        );
        moved.remap(vec![map(RAW, "本库指定")]);
        let p = moved.sample();
        let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
        assert_eq!(item.action, if protected { "blocked" } else { "auto" });
        moved.import();
        assert_eq!(
            moved.count("SELECT count(*) FROM tags WHERE name='本库指定'"),
            i64::from(!protected)
        );
    }
}

fn twice_renamed() -> (TempDir, Library) {
    let (tmp, moved) = split(Choice::Both);
    moved
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
            tags::rename(tx, id, "手改名")?;
            Ok(())
        })
        .unwrap();
    moved.remap(vec![map(RAW, "本库指定")]);
    let p = moved.sample();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    let batch = moved.import();
    assert_eq!((item.action.as_str(), batch.counts.added), ("existing", 0));
    assert_eq!(item.name, "手改名");
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 1);
    let undo = local_import::undo(&moved.db, &moved.uid, batch.id, true).unwrap();
    assert_eq!(undo.removable, 0);
    moved
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "手改名", 11)?;
            tags::rename(tx, id, "第二次改名")?;
            Ok(())
        })
        .unwrap();
    (tmp, moved)
}

#[test]
fn renamed_manual_tag_is_still_protected_after_a_new_mapping() {
    let (_tmp, moved) = twice_renamed();
    moved.remap(vec![map(RAW, "本库再次指定")]);
    assert_eq!(moved.import().counts.added, 0);
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 1);
}

fn clear(library: &Library) {
    library.remap(vec![Rule {
        raw_tag: RAW.into(),
        action: Action::Clear,
        namespace: None,
        name: None,
    }]);
}

#[test]
fn after_undo_clear_and_translation_changes_preserve_renamed_manual_tag() {
    let (_tmp, moved) = twice_renamed();
    clear(&moved);
    moved.remap(vec![Rule {
        raw_tag: RAW.into(),
        action: Action::Block,
        namespace: None,
        name: None,
    }]);
    assert!(moved.sample().works[0]
        .tags
        .iter()
        .any(|d| d.raw_tag == RAW && d.action == "blocked"));
    clear(&moved);
    assert!(mapping::list(&moved.db, &moved.uid).unwrap().is_empty());
    let words = serde_json::json!({"version":6,"data":[
        {"namespace":"artist","data":{"primary":{"name":"全新译名"}}}
    ]});
    let dict = Dictionary::parse(words.to_string().as_bytes()).unwrap();
    let p = local_import::preview(&moved.db, &moved.uid, None, &dict).unwrap();
    let batch = moved.import();
    assert_eq!(batch.counts.added, 0, "{p:?}");
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    assert_eq!(item.action, "existing");
    assert_eq!(item.name, "第二次改名");
}

#[test]
fn after_undo_scan_of_changed_metadata_preserves_renamed_manual_tag() {
    let (tmp, moved) = twice_renamed();
    moved.remap(vec![map(RAW, "再次指定")]);
    let file = tmp.path().join("root2/item/metadata.json");
    fs::write(&file, fs::read_to_string(&file).unwrap() + " ").unwrap();
    let batch = scan(&tmp, &moved);
    assert_eq!(batch.counts.added, 0);
    assert_eq!(moved.count("SELECT count(*) FROM work_tags"), 1);
}

fn check_original(library: &Library) {
    assert_eq!(library.count("SELECT count(*) FROM local_history"), 0);
    let batch = local_import::status(&library.db).unwrap().batches.remove(0);
    local_import::undo(&library.db, &library.uid, batch.id, true).unwrap();
    assert!(library.count("SELECT count(*) FROM local_evidence WHERE active=-1") > 0);
    library
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
            tags::rename(tx, id, "本作手改")?;
            Ok(())
        })
        .unwrap();
    clear(library);
    assert_eq!(library.import().counts.added, 0);
    assert_eq!(library.count("SELECT count(*) FROM work_tags"), 1);
}

#[test]
fn after_undo_same_revision_only_explicit_import_restores_unclaimed_tag() {
    let (tmp, library) = original(false);
    let batch = local_import::status(&library.db).unwrap().batches.remove(0);
    let undo = local_import::undo(&library.db, &library.uid, batch.id, true).unwrap();
    assert!(undo.removable > 0);
    assert_eq!(library.count("SELECT count(*) FROM work_tags"), 0);
    library.remap(vec![map(RAW, "重导指定")]);
    assert_eq!(scan(&tmp, &library).counts.added, 0);
    assert_eq!(library.count("SELECT count(*) FROM work_tags"), 0);
    assert_eq!(library.import().counts.added, 1);
    assert_eq!(library.count("SELECT count(*) FROM work_tags"), 1);
}

#[test]
fn after_undo_later_observation_does_not_hide_an_earlier_manual_tag() {
    let (_tmp, library) = original(true);
    let second = library
        .db
        .write(|tx| {
            let tag = tags::get_or_create(tx, Ns::Author, "另一已有项", 10)?;
            tags::add_manual(tx, WorkId(1), tag, 11)?;
            Ok(tag)
        })
        .unwrap();
    library.remap(vec![map(RAW, "另一已有项")]);
    let batch = library.import();
    assert_eq!(batch.counts.added, 0);
    assert!(library.count("SELECT count(*) FROM local_evidence WHERE norm='另一已有项'") > 0);
    local_import::undo(&library.db, &library.uid, batch.id, true).unwrap();
    library
        .db
        .write(move |tx| {
            assert!(tags::remove(tx, WorkId(1), second, 12)?);
            Ok(())
        })
        .unwrap();
    library.remap(vec![map(RAW, "新指定")]);
    assert_eq!(library.import().counts.added, 0);
    assert_eq!(library.count("SELECT count(*) FROM work_tags"), 1);
}

#[test]
fn after_undo_unpartitioned_rename_stays_protected() {
    let (_tmp, library) = original(true);
    check_original(&library);
}

#[test]
fn after_undo_retained_rename_stays_protected() {
    let (_tmp, path) = split_paths(Choice::Both, true, |_| {});
    let library = Library::enable(LibraryDb::open(path.join("retained")).unwrap());
    check_original(&library);
}

#[test]
fn unbound_legacy_change_with_reused_name_is_not_reassigned_by_id() {
    let (_tmp, library) = original(true);
    let batch = local_import::status(&library.db).unwrap().batches.remove(0);
    local_import::undo(&library.db, &library.uid, batch.id, true).unwrap();
    library
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
            tags::rename(tx, id, "用户手改")?;
            reuse_old(tx, false);
            // 旧版从未记录逐作改名，保留原批次和被别作覆盖的全局记录。
            tx.execute("DELETE FROM local_history_targets", [])?;
            Ok(())
        })
        .unwrap();
    clear(&library);
    let p = library.sample();
    let batch = library.import();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    assert_eq!((item.action.as_str(), batch.counts.added), ("conflict", 0));
}

#[test]
fn reused_old_name_after_split_protects_only_the_bound_work() {
    let (_tmp, moved) = split(Choice::Both);
    moved
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
            tags::rename(tx, id, "手改名")?;
            reuse_old(tx, false);
            Ok(())
        })
        .unwrap();
    moved.remap(vec![map(RAW, "本库指定")]);
    let p = moved.sample();
    let batch = moved.import();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    assert_eq!((item.action.as_str(), batch.counts.added), ("existing", 0));
    assert_eq!(item.name, "手改名");
    assert_eq!(
        moved.count("SELECT count(*) FROM work_tags WHERE work_id=1"),
        1
    );
}

#[test]
fn another_works_merge_into_a_shared_tag_does_not_claim_unbound_evidence() {
    let (_tmp, moved) = split(Choice::Retained);
    moved.db.write(|tx| {
        tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(2,'other','other',1,1)", [])?;
        let shared = tags::get_or_create(tx, Ns::Author, "另有标签", 10)?;
        tags::add_manual(tx, WorkId(1), shared, 11)?;
        let other = tags::get_or_create(tx, Ns::Author, "原名", 12)?;
        tags::add_manual(tx, WorkId(2), other, 13)?;
        tags::merge(tx, other, shared)?;
        Ok(())
    }).unwrap();
    moved.remap(vec![map(RAW, "本库指定")]);
    let p = moved.sample();
    moved.import();
    let item = p.works[0].tags.iter().find(|d| d.raw_tag == RAW).unwrap();
    let count = moved.count(
        "SELECT count(*) FROM work_tags w JOIN tags t ON t.id=w.tag_id
         WHERE w.work_id=1 AND t.name='本库指定'",
    );
    assert_eq!((item.action.as_str(), count), ("auto", 1));
}

#[test]
fn unrelated_renames_do_not_block_a_new_mapping() {
    let (_tmp, moved) = split(Choice::Retained);
    moved
        .db
        .write(|tx| {
            reuse_old(tx, false);
            let different = tags::get_or_create(tx, Ns::Content, "原名", 12)?;
            tags::add_manual(tx, WorkId(1), different, 13)?;
            tags::rename(tx, different, "不同分类")?;
            Ok(())
        })
        .unwrap();
    moved.remap(vec![map(RAW, "本作可用")]);
    moved.import();
    let added = moved.count(
        "SELECT count(*) FROM work_tags w JOIN tags t ON w.tag_id=t.id
         WHERE w.work_id=1 AND t.name='本作可用'",
    );
    assert_eq!(added, 1);
}

#[test]
fn renamed_pending_and_merged_then_removed_tags_resist_remapping() {
    let (_tmp, moved) = split_after(Choice::Both, false, |_| {});
    moved
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "原名", 10)?;
            let merged = tags::get_or_create(tx, Ns::Content, "合并后", 11)?;
            tags::merge(tx, id, merged)?;
            reuse_old(tx, false);
            assert!(tags::remove(tx, WorkId(1), merged, 12)?);
            assert!(tags::is_vetoed(tx, WorkId(1), merged)?);
            let pending = tags::get_or_create(tx, Ns::Circle, "pending", 13)?;
            tags::rename(tx, pending, "改后待选")?;
            Ok(())
        })
        .unwrap();
    moved.remap(vec![map(RAW, "本库指定"), map("group:pending", "再次指定")]);
    let p = moved.sample();
    let batch = moved.import();
    assert_eq!(batch.counts.added, 0, "{p:?}");
    for (raw, action) in [(RAW, "blocked"), ("group:pending", "suggested")] {
        let item = p.works[0].tags.iter().find(|d| d.raw_tag == raw).unwrap();
        assert_eq!(item.action, action);
    }
    assert_eq!(
        moved.count("SELECT count(*) FROM work_tags WHERE work_id=1"),
        0
    );
    assert_eq!(moved.count("SELECT count(*) FROM tag_vetoes"), 2);
}

#[test]
fn blocked_then_remapped_does_not_authorize_a_scan() {
    let (tmp, moved) = split(Choice::Retained);
    moved.remap(vec![Rule {
        raw_tag: RAW.into(),
        action: Action::Block,
        namespace: None,
        name: None,
    }]);
    assert_eq!(moved.import().counts.blocked, 1);
    clear(&moved);
    moved.remap(vec![map(RAW, "禁止扫描重加")]);
    let batch = scan(&tmp, &moved);
    assert_eq!(batch.counts.conflicts, 1);
    assert_eq!(batch.counts.added, 0);
    assert_eq!(
        moved.count("SELECT count(*) FROM tags WHERE name='禁止扫描重加'"),
        0
    );
}

fn scan(tmp: &TempDir, moved: &Library) -> Batch {
    run_scan(
        &moved.db,
        &ScanRequest {
            root_id: RootId(2),
            root_path: tmp.path().join("root2"),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    let batch = moved.wait();
    assert_eq!(batch.scope, "scan");
    batch
}
