mod scan_support;

use benzi_core::{
    db::{
        repo::{
            jobs, settings, suggestions as repo, tag_aliases, tags, tags::TagNamespace as Ns,
            RootId, VolumeId, WorkId,
        },
        LibraryDb,
    },
    error::ErrorCode,
    jobs::{JobKind, JobResource, Scheduler, SchedulerConfig, VolumeState},
    naming::{self, Origin},
    scan::{run_scan, ScanMode, ScanRequest},
    suggestions::{generate, SuggestTagsHandler},
};
use rusqlite::OptionalExtension;
use std::{
    cell::Cell,
    fs,
    sync::{atomic::AtomicBool, Arc},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct Fixture {
    db: Arc<LibraryDb>,
    tmp: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(LibraryDb::open(tmp.path().join("data")).unwrap());
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES (1,1,'','合成根目录',0);",
            )?;
            Ok(())
        })
        .unwrap();
        Self { db, tmp }
    }

    fn seed(&self, count: i64, name: &'static str) {
        self.db
            .write(move |tx| {
                tx.execute(
                "WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id<?1)
                 INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 SELECT id,printf('合成 %d',id),printf('合成 %d',id),0,0 FROM ids",
                [count],
            )?;
                tx.execute(
                    "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                      page_count,added_at,updated_at,seen_scan_id)
                 SELECT id,1,printf('synthetic-%d',id),?1,'zip',100,20,4,0,0,1 FROM works",
                    [name],
                )?;
                Ok(())
            })
            .unwrap();
    }

    fn start(&self) -> Scheduler {
        Scheduler::start(
            self.db.clone(),
            vec![Arc::new(SuggestTagsHandler::new(self.db.clone(), |_| {}))],
            Arc::new(Online),
            SchedulerConfig::default(),
            Box::new(|_| {}),
        )
        .unwrap()
    }

    fn set_version(&self, version: u32) {
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT OR REPLACE INTO meta VALUES ('suggest.dict_version',?1)",
                    [version.to_string()],
                )?;
                Ok(())
            })
            .unwrap();
    }

    fn version(&self) -> Option<String> {
        self.db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT value FROM meta WHERE key='suggest.dict_version'",
                    [],
                    |row| row.get(0),
                )
                .optional()?)
            })
            .unwrap()
    }

    fn job_counts(&self) -> (i64, i64) {
        self.db.read(|conn| Ok(conn.query_row(
            "SELECT count(*),count(*) FILTER (WHERE state='done') FROM jobs WHERE kind='suggest_tags'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)).unwrap()
    }

    fn wait_for_jobs(&self, scheduler: &Scheduler, done: i64) {
        scheduler.wake();
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.job_counts().1 < done {
            assert!(Instant::now() < deadline, "{:?}", self.job_counts());
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn items(&self, id: i64) -> Vec<repo::Item> {
        self.db
            .read(|conn| repo::for_work(conn, WorkId(id)))
            .unwrap()
    }
}

struct Online;

#[test]
fn automatic_acceptance_checks_existing_pending_tags_rejections_and_vetoes() {
    let f = Fixture::new();
    f.seed(6, "[量规作者] 合成标题 (Blue Archive) [AI生成]");
    generate(&f.db, &[WorkId(2), WorkId(3)], || false, |_| {}).unwrap();
    let pending = f
        .items(2)
        .into_iter()
        .find(|item| item.namespace == Ns::Ip)
        .unwrap();
    let reject = f
        .items(3)
        .into_iter()
        .find(|item| item.namespace == Ns::Ip)
        .unwrap();
    f.db.write(move |tx| {
        repo::reject(tx, &[reject.id], 1)?;
        let japanese = tags::get_or_create(tx, Ns::Ip, "ブルーアーカイブ", 1)?;
        tx.execute("INSERT INTO tag_vetoes VALUES (4,?1,1)", [japanese])?;
        tags::add_manual(tx, WorkId(5), japanese, 1)?;
        let old_ai = tags::get_or_create(tx, Ns::Attribute, "ＡＩ 生成", 1)?;
        tags::add_manual(tx, WorkId(5), old_ai, 1)?;
        // 验证从旧字典留存的拒绝也会阻止规范名。
        tx.execute(
            "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
             VALUES (6,'ip','蔚蓝档案','蔚蓝档案',0.5,'filename','rejected',1,1)",
            [],
        )?;
        settings::set(tx, &settings::Settings {
            suggest_auto_accept: vec![Ns::Ip],
            ..settings::Settings::default()
        }, 1)
    }).unwrap();
    generate(&f.db, &[], || false, |_| {}).unwrap();
    let items = f.items(1);
    assert!(items.iter().any(|item| item.namespace == Ns::Author));
    assert!(items.iter().any(|item| item.namespace == Ns::Attribute));
    assert!(items.iter().all(|item| item.namespace != Ns::Ip));
    assert!(f.items(2).iter().any(|item| item.id == pending.id));
    for work in [3, 4, 5, 6] {
        assert!(f.items(work).iter().all(|item| item.namespace != Ns::Ip));
    }
    assert!(f
        .items(5)
        .iter()
        .all(|item| item.namespace != Ns::Attribute));
    f.db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT work_id,t.name,wt.source,wt.confirmed,wt.confidence
             FROM work_tags wt JOIN tags t ON t.id=wt.tag_id WHERE t.namespace='ip' ORDER BY work_id",
        )?;
        let rows = stmt.query_map([], |row| Ok((
            row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, tags::TagSource>(2)?,
            row.get::<_, bool>(3)?, row.get::<_, f64>(4)?,
        )))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(rows, [
            (1, "Blue Archive".to_owned(), tags::TagSource::Filename, true, 0.8),
            (5, "ブルーアーカイブ".to_owned(), tags::TagSource::Manual, true, 1.0),
        ]);
        Ok(())
    }).unwrap();
}

#[test]
fn builtin_variant_veto_and_rejection_block_the_user_alias_target() {
    let f = Fixture::new();
    f.seed(3, "[合成作者] 合成标题 (ブルアカ)");
    f.db.write(|tx| {
        let variant = tags::get_or_create(tx, Ns::Ip, "ブルーアーカイブ", 1)?;
        tx.execute("INSERT INTO tag_vetoes VALUES (1,?1,1)", [variant])?;
        tx.execute(
            "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
             VALUES (2,'ip','蔚蓝档案','蔚蓝档案',0.5,'filename','rejected',1,1)",
            [],
        )?;
        tag_aliases::upsert(tx, None, "Blue Archive", Some((Ns::Personal, "合成目标")), 1)?;
        settings::set(tx, &settings::Settings {
            suggest_auto_accept: vec![Ns::Personal],
            ..settings::Settings::default()
        }, 1)
    }).unwrap();
    generate(&f.db, &[], || false, |_| {}).unwrap();
    f.db.read(|conn| {
        let mut stmt = conn.prepare("SELECT work_id FROM work_tags ORDER BY work_id")?;
        let accepted = stmt
            .query_map([], |row| row.get::<_, WorkId>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(accepted, [WorkId(3)]);
        let page = tags::usage(conn, Some(Ns::Ip), None, None, 10)?;
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].alias_of.as_deref(), Some("合成目标"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn online_mapping_changes_filename_suggestions() {
    let f = Fixture::new();
    f.seed(1, "[synthetic blue] 合成标题");
    f.db.write(|tx| {
        benzi_core::online::set(
            tx,
            "artist",
            "synthetic blue",
            "map",
            Some((Ns::Author, "新作者")),
            1,
        )
    })
    .unwrap();
    generate(&f.db, &[], || false, |_| {}).unwrap();
    assert!(f
        .items(1)
        .iter()
        .any(|s| s.namespace == Ns::Author && s.name == "新作者"));
}

#[test]
fn user_alias_changes_rebuild_all_works_and_respect_raw_fields_and_whole_values() {
    let f = Fixture::new();
    f.seed(1, "[合成蓝图] 合成蓝图エルフ (蓝图%3A月) [AI生成]");
    generate(&f.db, &[], || false, |_| {}).unwrap();
    assert!(f.items(1).iter().any(|item| item.name == "AI generated"));
    let ip =
        f.db.write(|tx| {
            let ip =
                tag_aliases::upsert(tx, None, " 蓝图%3A月 ", Some((Ns::Ip, "Blue Archive")), 1)?;
            tag_aliases::upsert(tx, None, "ＡＩ生成", None, 2)?;
            Ok(ip)
        })
        .unwrap();
    assert_eq!(f.job_counts(), (1, 0));
    assert_eq!(
        f.db.write(|tx| tag_aliases::upsert(tx, None, " ai生成 ", None, 3))
            .unwrap_err()
            .code(),
        ErrorCode::Conflict
    );
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    assert_eq!(
        f.version(),
        Some(format!("{}:2", naming::dictionary_version()))
    );
    let items = f.items(1);
    assert!(items.iter().any(|item| item.namespace == Ns::Ip
        && item.name == "Blue Archive"
        && item.confidence == 0.9));
    assert!(items
        .iter()
        .any(|item| item.namespace == Ns::Author && item.name == "合成蓝图"));
    assert!(items
        .iter()
        .any(|item| item.namespace == Ns::Content && item.origin == Origin::Title));
    assert!(items
        .iter()
        .all(|item| item.name != "蓝图:月" && item.namespace != Ns::Attribute));

    f.db.write(move |tx| {
        tx.execute(
            "UPDATE editions SET name='[甲] 合成标题 (ブルーアーカイブ)'",
            [],
        )?;
        tag_aliases::upsert(
            tx,
            Some(ip.id),
            "ブルーアーカイブ",
            Some((Ns::Character, "合成人物")),
            4,
        )
    })
    .unwrap();
    f.wait_for_jobs(&scheduler, 2);
    assert_eq!(
        f.version(),
        Some(format!("{}:3", naming::dictionary_version()))
    );
    let items = f.items(1);
    assert!(items.iter().any(|item| item.name == "合成人物"
        && item.namespace == Ns::Character
        && item.confidence == 0.9));
    assert!(items.iter().all(|item| item.namespace != Ns::Ip));
    f.db.write(move |tx| tag_aliases::delete(tx, ip.id, 5))
        .unwrap();
    f.wait_for_jobs(&scheduler, 3);
    assert_eq!(
        f.version(),
        Some(format!("{}:4", naming::dictionary_version()))
    );
    let items = f.items(1);
    assert!(items
        .iter()
        .any(|item| item.name == "Blue Archive" && item.confidence == 0.8));
    assert!(items.iter().all(|item| item.namespace != Ns::Character));
}

#[test]
fn alias_change_during_generation_supersedes_the_old_snapshot_between_batches() {
    let f = Fixture::new();
    f.seed(501, "[甲] 合成标题 (合成旧原作)");
    let batches = Cell::new(0);
    generate(
        &f.db,
        &[],
        || false,
        |_| {
            batches.set(batches.get() + 1);
            f.db.write(|tx| {
                tag_aliases::upsert(tx, None, "合成旧原作", Some((Ns::Ip, "合成新原作")), 1)
            })
            .unwrap();
        },
    )
    .unwrap();
    assert_eq!(batches.get(), 1);
    assert!(f.version().is_none());
    assert!(f.items(501).is_empty());
    assert_eq!(f.job_counts(), (1, 0));
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    for work in [1, 500, 501] {
        let items = f.items(work);
        assert!(items.iter().any(|item| item.name == "合成新原作"));
        assert!(items.iter().all(|item| item.name != "合成旧原作"));
    }
}

#[test]
fn changed_editions_skip_writes_and_requeue_only_affected_works() {
    let f = Fixture::new();
    f.seed(3, "[甲] 合成标题 (合成旧原作)");
    f.db.write(|tx| {
        let mut opts = settings::get(tx)?;
        opts.suggest_auto_accept = vec![Ns::Ip];
        settings::set(tx, &opts, 1)?;
        Ok(())
    })
    .unwrap();
    let checks = Cell::new(0);
    generate(
        &f.db,
        &[WorkId(1), WorkId(2), WorkId(3)],
        || {
            checks.set(checks.get() + 1);
            if checks.get() == 2 {
                // 第二次取消检查在读取并解析版本快照之后、写事务之前。
                f.db.write(|tx| {
                    tx.execute(
                        "UPDATE editions SET name='[甲] 合成标题 (合成新原作)' WHERE work_id=1",
                        [],
                    )?;
                    tx.execute("UPDATE editions SET status='missing' WHERE work_id=2", [])?;
                    Ok(())
                })
                .unwrap();
            }
            false
        },
        |_| {},
    )
    .unwrap();
    let accepted = || {
        f.db.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT work_id,name FROM work_tags JOIN tags ON tags.id=tag_id ORDER BY work_id",
            )?;
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<(i64, String)>>>()?)
        })
        .unwrap()
    };
    assert_eq!(accepted(), vec![(3, "合成旧原作".into())]);
    assert!(f.items(1).is_empty() && f.items(2).is_empty());
    let payload: String =
        f.db.read(|conn| {
            Ok(conn.query_row(
                "SELECT payload FROM jobs WHERE kind='suggest_tags' AND state='queued'",
                [],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(payload, "[1,2]");
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    assert_eq!(
        accepted(),
        vec![(1, "合成新原作".into()), (3, "合成旧原作".into())]
    );
}

#[test]
fn merge_and_rename_keep_old_names_out_of_new_suggestions_and_accepted_tags() {
    let f = Fixture::new();
    f.seed(2, "[甲] 合成标题 (ブルアカ)");
    f.set_version(naming::dictionary_version());
    let kept =
        f.db.write(|tx| {
            let from = tags::get_or_create(tx, Ns::Ip, "Blue Archive", 1)?;
            let to = tags::get_or_create(tx, Ns::Personal, "合成新标签", 1)?;
            let alias = tag_aliases::upsert(tx, None, "ＢＬＵＥ ＡＲＣＨＩＶＥ", None, 1)?;
            tags::merge(tx, from, to)?;
            assert_eq!(
                tag_aliases::list(tx)?,
                vec![tag_aliases::TagAlias {
                    id: alias.id,
                    pattern: "Blue Archive".into(),
                    target: Some((Ns::Personal, "合成新标签".into())),
                }]
            );
            let (renamed, _) = tags::rename(tx, to, "Synthetic Label")?;
            let (renamed, _) = tags::rename(tx, renamed.id, "SYNTHETIC LABEL")?;
            assert_eq!(tag_aliases::list(tx)?.len(), 2);
            let revision: String = tx.query_row(
                "SELECT value FROM meta WHERE key='suggest.alias_rev'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(revision, "3");
            Ok(renamed.id)
        })
        .unwrap();
    generate(&f.db, &[WorkId(1)], || false, |_| {}).unwrap();
    let pending = f.items(1);
    assert_eq!(
        pending
            .iter()
            .filter(|item| item.namespace != Ns::Author)
            .count(),
        1
    );
    assert!(pending
        .iter()
        .any(|item| item.namespace == Ns::Personal
            && item.name.eq_ignore_ascii_case("Synthetic Label")));
    f.db.write(|tx| {
        let mut opts = settings::get(tx)?;
        opts.suggest_auto_accept = vec![Ns::Ip, Ns::Personal];
        settings::set(tx, &opts, 1)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(f.job_counts(), (1, 0));
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    f.db.read(move |conn| {
        let tags = tags::list(conn, None, None, 10)?;
        assert_eq!(tags.len(), 1);
        assert_eq!((tags[0].id, tags[0].work_count), (kept, 1));
        let accepted_work: WorkId = conn.query_row(
            "SELECT work_id FROM work_tags WHERE tag_id=?1",
            [kept],
            |row| row.get(0),
        )?;
        assert_eq!(accepted_work, WorkId(2));
        Ok(())
    })
    .unwrap();
    assert!(f.items(2).iter().all(|item| item.namespace == Ns::Author));
}

#[test]
fn cross_namespace_merge_with_same_name_remembers_old_namespace() {
    let f = Fixture::new();
    f.seed(1, "合成标题");
    f.db.write(|tx| {
        let from = tags::get_or_create(tx, Ns::Circle, "合成甲", 1)?;
        let to = tags::get_or_create(tx, Ns::Author, "合成甲", 1)?;
        tags::merge(tx, from, to)?;
        let aliases = tag_aliases::list(tx)?;
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].pattern, "合成甲");
        assert_eq!(aliases[0].target, Some((Ns::Author, "合成甲".into())));
        // 同一命名空间里只改大小写，不加别名
        let to_upper = tags::get_or_create(tx, Ns::Author, "Synthetic B", 1)?;
        tags::rename(tx, to_upper, "SYNTHETIC B")?;
        assert_eq!(tag_aliases::list(tx)?.len(), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn tag_merge_moves_all_records_with_priority_and_rename_merges_on_collision() {
    let f = Fixture::new();
    f.seed(5, "合成标题");
    f.db.write(|tx| {
        let from = tags::get_or_create(tx, Ns::Attribute, "官方中文", 1)?;
        let to = tags::get_or_create(tx, Ns::Language, "中文", 1)?;
        for (work, id, source, confidence, confirmed) in [
            (1, from, tags::TagSource::Manual, 0.7, false),
            (1, to, tags::TagSource::Rule, 0.6, true),
            (2, from, tags::TagSource::Folder, 0.9, true),
            (2, to, tags::TagSource::Plugin, 0.8, false),
            (3, from, tags::TagSource::Filename, 0.5, true),
        ] {
            tags::add(tx, tags::WorkTag {
                work_id: WorkId(work), tag_id: id, source, confidence, confirmed, created_at: 1,
            })?;
        }
        tx.execute("INSERT INTO tag_vetoes VALUES (4,?1,1),(4,?2,2)", [from, to])?;
        tx.execute_batch(
            "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
             VALUES (3,'attribute','官方中文','官方中文',0.8,'filename','rejected',1,1),
                    (3,'language','中文','中文',0.9,'filename','pending',1,1),
                    (5,'attribute','官方中文','官方中文',0.9,'filename','pending',1,1);",
        )?;
        assert_eq!(tags::merge(tx, from, to)?, (1..=5).map(WorkId).collect::<Vec<_>>());
        assert_eq!(tags::get(tx, from).unwrap_err().code(), ErrorCode::NotFound);
        for (work, source, confidence) in [
            (1, tags::TagSource::Manual, 0.7),
            (2, tags::TagSource::Plugin, 0.8),
            (3, tags::TagSource::Filename, 0.5),
        ] {
            let stored = tx.query_row(
                "SELECT source,confidence,confirmed FROM work_tags WHERE work_id=?1 AND tag_id=?2",
                rusqlite::params![work, to], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(stored, (source, confidence, true));
        }
        assert!(tags::is_vetoed(tx, WorkId(4), to)?);
        assert!(repo::for_work(tx, WorkId(3))?.is_empty());
        assert_eq!(repo::for_work(tx, WorkId(5))?[0].name, "中文");
        let (renamed, _) = tags::rename(tx, to, "合成译文")?;
        assert_eq!((renamed.id, renamed.name.as_str()), (to, "合成译文"));
        let search_key: String = tx.query_row(
            "SELECT search_key FROM tags WHERE id=?1",
            [to],
            |row| row.get(0),
        )?;
        assert_eq!(search_key, "合成译文");
        let other = tags::get_or_create(tx, Ns::Language, "目标", 2)?;
        let (renamed, affected) = tags::rename(tx, to, "目标")?;
        assert_eq!((renamed.id, renamed.work_count), (other, 3));
        assert_eq!(affected.len(), 5);
        assert!(tags::is_vetoed(tx, WorkId(4), other)?);
        assert_eq!(repo::for_work(tx, WorkId(5))?[0].name, "目标");
        let rejected: String = tx.query_row(
            "SELECT name FROM tag_suggestions WHERE work_id=3 AND state='rejected'", [],
            |row| row.get(0),
        )?;
        assert_eq!(rejected, "目标");
        Ok(())
    }).unwrap();
}

#[test]
fn merge_hint_requires_a_separate_formal_tag_in_the_target_namespace() {
    let f = Fixture::new();
    let source =
        f.db.write(|tx| {
            let source = tags::get_or_create(tx, Ns::Ip, "明日方舟", 1)?;
            tags::get_or_create(tx, Ns::Author, "arknights", 1)?;
            Ok(source)
        })
        .unwrap();
    let hint = || {
        f.db.read(|conn| {
            let page = tags::usage(conn, Some(Ns::Ip), None, None, 1)?;
            assert_eq!(page.items[0].tag.id, source);
            Ok(page.items[0].alias_of.clone())
        })
        .unwrap()
    };
    assert_eq!(hint(), None);
    f.db.write(|tx| tags::get_or_create(tx, Ns::Ip, "Arknights", 1))
        .unwrap();
    assert_eq!(hint().as_deref(), Some("Arknights"));
}

#[test]
fn tag_usage_pages_by_count_with_stable_ties_and_reports_aliases() {
    let f = Fixture::new();
    f.seed(2, "合成标题");
    let ids =
        f.db.write(|tx| {
            let ip = tags::get_or_create(tx, Ns::Ip, "ブルーアーカイブ", 1)?;
            let author = tags::get_or_create(tx, Ns::Author, "合成署名", 1)?;
            let canonical = tags::get_or_create(tx, Ns::Ip, "Blue Archive", 1)?;
            let ai = tags::get_or_create(tx, Ns::Attribute, "AI 生成", 1)?;
            tags::add_manual(tx, WorkId(1), author, 1)?;
            tags::add_manual(tx, WorkId(1), ip, 1)?;
            tags::add_manual(tx, WorkId(2), ip, 1)?;
            tags::add_manual(tx, WorkId(2), canonical, 1)?;
            tag_aliases::upsert(tx, None, "合成署名", Some((Ns::Group, "合成小组")), 1)?;
            Ok([ip, author, canonical, ai])
        })
        .unwrap();
    f.db.read(|conn| {
        let mut cursor = None;
        for ((id, works), alias) in
            ids.into_iter()
                .zip([2, 1, 1, 0])
                .zip([Some("Blue Archive"), None, None, None])
        {
            let page = tags::usage(conn, None, None, cursor, 1)?;
            assert_eq!(page.items.len(), 1);
            let item = &page.items[0];
            assert_eq!(
                (item.tag.id, item.tag.work_count, item.alias_of.as_deref()),
                (id, works, alias)
            );
            cursor = page.next;
        }
        assert!(cursor.is_none());
        assert_eq!(
            tags::usage(conn, Some(Ns::Ip), Some("archive"), None, 200)?.items[0]
                .tag
                .id,
            ids[2]
        );
        Ok(())
    })
    .unwrap();
}

impl VolumeState for Online {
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

#[test]
fn scans_enqueue_rename_cleanup_and_keep_rejections() {
    let f = Fixture::new();
    f.set_version(naming::dictionary_version());
    let component = "合成テスト".repeat(14);
    let root = (0..4).fold(f.tmp.path().to_path_buf(), |path, _| path.join(&component));
    fs::create_dir_all(&root).unwrap();
    let root = fs::canonicalize(root).unwrap();
    assert!(root.to_string_lossy().encode_utf16().count() > 260);
    let old = root.join("(Ｃ１２３４) [仿制社 (量规作者)] 样本エルフ [English].cbz");
    fs::write(
        &old,
        scan_support::archive(&[(b"page.jpg", b"fake")], false),
    )
    .unwrap();
    let scan = |mode| {
        run_scan(
            &f.db,
            &ScanRequest {
                root_id: RootId(1),
                root_path: root.clone(),
                mode,
                threads: 1,
                subtree: None,
                expected_serial: None,
            },
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap()
    };
    assert_eq!(scan(ScanMode::Full).stats.editions_added, 1);
    assert_eq!(f.job_counts(), (1, 0));
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    let items = f.items(1);
    for (namespace, name, confidence, origin) in [
        (Ns::Source, "C1234", 0.9, Origin::Filename),
        (Ns::Author, "量规作者", 0.8, Origin::Filename),
        (Ns::Language, "英文", 0.9, Origin::Filename),
        (Ns::Content, "精灵", 0.7, Origin::Title),
    ] {
        assert!(
            items.iter().any(|item| (
                item.namespace,
                item.name.as_str(),
                item.confidence,
                item.origin
            ) == (namespace, name, confidence, origin)),
            "{items:?}"
        );
    }
    let rejected = items
        .iter()
        .find(|item| item.namespace == Ns::Source)
        .unwrap()
        .id;
    assert_eq!(
        f.db.write(move |tx| repo::reject(tx, &[rejected, rejected, -1], 1))
            .unwrap(),
        1
    );
    let new = root.join("[替补作者] 无关键词的试册.cbz");
    fs::rename(old, new).unwrap();
    assert_eq!(scan(ScanMode::Incremental).stats.editions_relinked, 1);
    f.wait_for_jobs(&scheduler, 2);
    let renamed = f.items(1);
    assert_eq!(renamed.len(), 1);
    assert_eq!(&renamed[0].name, "替补作者");
    f.db.read(|conn| {
        assert_eq!(
            conn.query_row(
                "SELECT state FROM tag_suggestions WHERE id=?1",
                [rejected],
                |row| row.get::<_, String>(0)
            )?,
            "rejected"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn merges_live_editions_with_highest_confidence_and_respects_tag_blocks() {
    let f = Fixture::new();
    f.seed(1, "[仿制社(甲工匠)] 合成标题 (纸_月-图) [Digital]");
    f.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id) VALUES
             (1,1,'standard','[仿制社 (甲工匠)] 合成标题 (纸月 图) [Digital]','zip',100,0,1,'ok',0,0,1),
             (1,1,'absent','[另一个作者] 合成标题 [English]','zip',100,0,1,'missing',0,0,1);",
        )?;
        tags::get_or_create(tx, Ns::Ip, "纸・月图", 0)?;
        let circle = tags::get_or_create(tx, Ns::Circle, "仿制社", 0)?;
        let digital = tags::get_or_create(tx, Ns::Attribute, "DL版", 0)?;
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(1,?1,'folder',0)", [circle])?;
        tx.execute("INSERT INTO tag_vetoes VALUES(1,?1,0)", [digital])?;
        Ok(())
    }).unwrap();
    generate(&f.db, &[WorkId(1)], || false, |_| {}).unwrap();
    let items = f.items(1);
    assert_eq!(
        items
            .iter()
            .map(|i| (i.namespace, i.name.as_str(), i.confidence))
            .collect::<Vec<_>>(),
        [(Ns::Author, "甲工匠", 0.8), (Ns::Ip, "纸・月图", 0.5)]
    );
    let rejected = items[1].id;
    f.db.write(move |tx| repo::reject(tx, &[rejected], 1))
        .unwrap();
    generate(&f.db, &[], || false, |_| {}).unwrap();
    assert_eq!(f.items(1), items[..1]);
}

#[test]
fn pending_suggestion_refreshes_confidence_without_changing_id() {
    let f = Fixture::new();
    let work = WorkId(1);
    f.seed(1, "[试验社(合成工匠)] 合成标题");
    let author = || {
        f.items(work.0)
            .into_iter()
            .find(|item| item.namespace == Ns::Author)
            .unwrap()
    };
    generate(&f.db, &[work], || false, |_| {}).unwrap();
    let first = author();
    assert_eq!(first.confidence, 0.48);
    f.db.write(move |tx| {
        tx.execute(
            "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,added_at,updated_at,seen_scan_id)
             VALUES (?1,1,'standard','[试验社 (合成工匠)] 合成标题','zip',100,0,1,0,0,1)",
            [work],
        )?;
        Ok(())
    })
    .unwrap();

    let high_only = || {
        f.db.read(|conn| {
            repo::list(
                conn,
                repo::Filter {
                    namespace: Some(Ns::Author),
                    high_only: true,
                },
                None,
                10,
            )
        })
        .unwrap()
    };
    generate(&f.db, &[work], || false, |_| {}).unwrap();
    let refreshed = author();
    assert_eq!((refreshed.id, refreshed.confidence), (first.id, 0.8));
    assert_eq!(high_only().works[0].items, [refreshed]);

    f.db.write(|tx| {
        tx.execute(
            "UPDATE editions SET status='missing' WHERE rel_path='standard'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    generate(&f.db, &[work], || false, |_| {}).unwrap();
    assert_eq!(author(), first);
    assert!(high_only().works.is_empty());
}

#[test]
fn pending_ip_suggestion_adopts_a_later_canonical_name() {
    let f = Fixture::new();
    f.seed(1, "[合成作者] 合成标题 (纸_月-图)");
    let ip = || {
        f.items(1)
            .into_iter()
            .find(|item| item.namespace == Ns::Ip)
            .unwrap()
    };
    generate(&f.db, &[WorkId(1)], || false, |_| {}).unwrap();
    let first = ip();
    assert_eq!(first.name, "纸_月-图");
    f.db.write(|tx| tags::get_or_create(tx, Ns::Ip, "纸・月图", 1))
        .unwrap();
    generate(
        &f.db,
        &[WorkId(1)],
        || false,
        |changed| assert_eq!(changed, 1),
    )
    .unwrap();
    let refreshed = ip();
    assert_eq!(
        (refreshed.id, refreshed.name.as_str(), refreshed.confidence),
        (first.id, "纸・月图", first.confidence)
    );
    f.db.read(|conn| {
        let normalized: String = conn.query_row(
            "SELECT name_norm FROM tag_suggestions WHERE id=?1",
            [first.id],
            |row| row.get(0),
        )?;
        assert_eq!(normalized, "纸・月图");
        Ok(())
    })
    .unwrap();
    generate(
        &f.db,
        &[WorkId(1)],
        || false,
        |changed| assert_eq!(changed, 0),
    )
    .unwrap();
}

#[test]
fn acceptance_confirms_higher_priority_tags_with_the_maximum_confidence() {
    let f = Fixture::new();
    f.seed(2, "[合成作者] 合成标题");
    generate(&f.db, &[], || false, |_| {}).unwrap();
    let ids = [f.items(1)[0].id, f.items(2)[0].id];
    let tag =
        f.db.write(move |tx| {
            let tag = tags::get_or_create(tx, Ns::Author, "合成作者", 1)?;
            for (work, confidence) in [(WorkId(1), 0.2), (WorkId(2), 0.9)] {
                assert!(tags::add(
                    tx,
                    tags::WorkTag {
                        work_id: work,
                        tag_id: tag,
                        source: tags::TagSource::Plugin,
                        confidence,
                        confirmed: false,
                        created_at: 1,
                    }
                )?);
                tx.execute(
                    "INSERT INTO tag_vetoes VALUES (?1,?2,1)",
                    rusqlite::params![work, tag],
                )?;
            }
            let accepted = repo::accept(tx, &ids, 2)?;
            assert_eq!(
                (accepted.count, accepted.works),
                (2, vec![WorkId(1), WorkId(2)])
            );
            assert_eq!(repo::accept(tx, &ids, 3)?.count, 0);
            Ok(tag)
        })
        .unwrap();
    f.db.read(|conn| {
        for (work, confidence) in [(WorkId(1), 0.8), (WorkId(2), 0.9)] {
            let stored = conn.query_row(
                "SELECT source,confidence,confirmed,created_at FROM work_tags WHERE work_id=?1 AND tag_id=?2",
                rusqlite::params![work, tag],
                |row| Ok((row.get::<_, tags::TagSource>(0)?, row.get::<_, f64>(1)?, row.get::<_, bool>(2)?, row.get::<_, i64>(3)?)),
            )?;
            assert_eq!(stored, (tags::TagSource::Plugin, confidence, true, 1));
            assert!(!tags::is_vetoed(conn, work, tag)?);
        }
        for id in ids {
            assert!(!conn.query_row("SELECT EXISTS(SELECT 1 FROM tag_suggestions WHERE id=?1)", [id], |row| row.get::<_, bool>(0))?);
        }
        Ok(())
    }).unwrap();
}

#[test]
fn bulk_actions_clear_vetoes_and_ignore_stale_ids() {
    let f = Fixture::new();
    f.seed(3, "(C21) [试验社 (标记工匠)] エルフ (薄纸月) [English]");
    generate(&f.db, &[], || false, |_| {}).unwrap();
    let items = f.items(1);
    let suggestion = items.iter().find(|i| i.namespace == Ns::Ip).unwrap();
    let id = suggestion.id;
    let tag =
        f.db.write(move |tx| {
            let tag = tags::get_or_create(tx, Ns::Ip, "薄纸月", 0)?;
            tx.execute("INSERT INTO tag_vetoes VALUES (1,?1,0)", [tag])?;
            let accepted = repo::accept(tx, &[id, id, -1], 1)?;
            assert_eq!(accepted.count, 1);
            assert_eq!(accepted.works, [WorkId(1)]);
            assert_eq!(repo::accept(tx, &[id], 1)?.count, 0);
            Ok(tag)
        })
        .unwrap();
    f.db.read(|conn| {
        let state = conn.query_row(
            "SELECT source,confidence,confirmed FROM work_tags WHERE tag_id=?1",
            [tag],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, f64>(1)?,
                    row.get::<_, bool>(2)?,
                ))
            },
        )?;
        assert_eq!(state, ("filename".to_owned(), 0.5, true));
        assert!(!tags::is_vetoed(conn, WorkId(1), tag)?);
        assert!(!repo::for_work(conn, WorkId(1))?
            .iter()
            .any(|item| item.id == id));
        Ok(())
    })
    .unwrap();
    let accepted =
        f.db.write(|tx| {
            repo::accept_where(
                tx,
                repo::Filter {
                    namespace: Some(Ns::Author),
                    high_only: true,
                },
                2,
            )
        })
        .unwrap();
    assert_eq!(accepted.count, 3);
    let low =
        f.db.write(|tx| {
            repo::accept_where(
                tx,
                repo::Filter {
                    namespace: Some(Ns::Content),
                    high_only: true,
                },
                2,
            )
        })
        .unwrap();
    assert_eq!(low.count, 0);
    f.db.write(move |tx| {
        assert!(tags::remove(tx, WorkId(1), tag, 3)?);
        assert!(tags::is_vetoed(tx, WorkId(1), tag)?);
        Ok(())
    })
    .unwrap();
    generate(&f.db, &[WorkId(1)], || false, |_| {}).unwrap();
    assert!(!f
        .items(1)
        .iter()
        .any(|item| matches!(item.namespace, Ns::Author | Ns::Ip)));
}

#[test]
fn pages_have_complete_disjoint_groups_and_agree_with_summary() {
    let f = Fixture::new();
    f.seed(103, "(C28) [合成作者] エルフ [Digital]");
    generate(&f.db, &[], || false, |_| {}).unwrap();
    f.db.read(|conn| {
        let summary = repo::summary(conn)?;
        let first = repo::list(conn, repo::Filter::default(), None, 125)?;
        let next = repo::list(conn, repo::Filter::default(), first.next, 100)?;
        assert_eq!(
            (first.works.len(), next.works.len(), next.next),
            (100, 3, None)
        );
        let works: Vec<_> = first.works.iter().chain(&next.works).collect();
        assert_eq!(
            works.iter().map(|work| work.work_id.0).collect::<Vec<_>>(),
            (1..=103).rev().collect::<Vec<_>>()
        );
        assert_eq!(works.len() as u64, summary.works);
        assert_eq!(
            works
                .iter()
                .map(|work| work.items.len() as u64)
                .sum::<u64>(),
            summary.total
        );
        assert!(works
            .iter()
            .all(|work| work.cover_rev.is_some() && work.edition_id.is_some()));
        for bucket in summary.by_namespace {
            let filtered = repo::Filter {
                namespace: Some(bucket.namespace),
                high_only: true,
            };
            let a = repo::list(conn, filtered, None, 100)?;
            let b = if a.next.is_some() {
                repo::list(conn, filtered, a.next, 100)?.works
            } else {
                Vec::new()
            };
            assert_eq!(
                a.works
                    .iter()
                    .chain(&b)
                    .map(|work| work.items.len() as u64)
                    .sum::<u64>(),
                bucket.high
            );
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn dictionary_change_rebuilds_once_across_restarts() {
    let f = Fixture::new();
    f.seed(1, "[试纸作者] 合成");
    f.set_version(0);
    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    assert_eq!(f.version(), Some(naming::dictionary_version().to_string()));
    assert_eq!(f.items(1).len(), 1);
    let payload =
        f.db.read(|conn| {
            Ok(conn.query_row(
                "SELECT payload FROM jobs WHERE kind='suggest_tags'",
                [],
                |row| row.get::<_, String>(0),
            )?)
        })
        .unwrap();
    assert_eq!(payload, "[]");
    drop(scheduler);
    let _restarted = f.start();
    assert_eq!(f.job_counts(), (1, 1));
}

#[test]
fn dictionary_change_removes_obsolete_pending_lover_suggestion_and_keeps_rejection() {
    let f = Fixture::new();
    f.seed(2, "[合成作者] 彼女が作る紙の時計");
    f.set_version(3);
    f.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO tag_suggestions
                 (id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
             VALUES
                 (1,1,'content','恋人','恋人',0.4,'title','pending',1,1),
                 (2,2,'content','恋人','恋人',0.4,'title','rejected',1,2);",
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(f.items(1)[0].name, "恋人");

    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);

    assert_eq!(f.version(), Some(naming::dictionary_version().to_string()));
    f.db.read(|conn| {
        let counts: (i64, i64) = conn.query_row(
            "SELECT count(*), count(*) FILTER (WHERE id=2 AND work_id=2 AND state='rejected'
                 AND name_norm='恋人' AND confidence=0.4 AND origin='title'
                 AND created_at=1 AND updated_at=2)
             FROM tag_suggestions WHERE namespace='content' AND name='恋人'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(counts, (1, 1));
        Ok(())
    })
    .unwrap();
}

#[test]
fn cancelled_queued_rebuild_stays_cancelled_across_restarts() {
    let f = Fixture::new();
    f.seed(1, "[合成作者] 合成");
    f.db.write(|tx| {
        let id = jobs::enqueue_suggestions(tx, &[], 1)?;
        assert!(jobs::cancel_active(tx, id, 2)?);
        Ok(())
    })
    .unwrap();

    let scheduler = f.start();
    assert!(f
        .db
        .read(|conn| jobs::active_id(conn, "suggest_tags:all"))
        .unwrap()
        .is_none());
    assert!(f.items(1).is_empty());
    assert_eq!(f.version(), None);

    f.db.write(|tx| jobs::enqueue_suggestions(tx, &[], 3))
        .unwrap();
    f.wait_for_jobs(&scheduler, 1);
    assert_eq!(f.items(1).len(), 1);
    assert_eq!(f.version(), Some(naming::dictionary_version().to_string()));
}

#[test]
fn scan_changes_coalesce_without_losing_changes_during_run() {
    let f = Fixture::new();
    f.db.write(|tx| {
        let id = jobs::enqueue_suggestions(tx, &[WorkId(1), WorkId(2)], 1)?;
        assert_eq!(jobs::enqueue_suggestions(tx, &[WorkId(2)], 2)?, id);
        let job = jobs::take_next(tx, &[JobResource::Cpu], 2)?.unwrap();
        assert_eq!(
            (job.id, job.task.kind, job.task.priority),
            (id, JobKind::SuggestTags, 3)
        );
        assert_eq!(job.task.payload, Some(serde_json::json!([1, 2])));
        assert_eq!(
            jobs::enqueue_suggestions(tx, &[WorkId(2), WorkId(3)], 3)?,
            id
        );
        assert!(jobs::take_next(tx, &[JobResource::Cpu], 3)?.is_none());
        assert!(!jobs::complete(tx, id, 4)?);
        let job = jobs::take_next(tx, &[JobResource::Cpu], 4)?.unwrap();
        assert_eq!(
            (job.id, job.task.payload),
            (id, Some(serde_json::json!([2, 3])))
        );
        assert!(jobs::complete(tx, id, 5)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(f.job_counts(), (1, 1));
}

#[test]
fn terminal_failure_keeps_new_scan_changes_queued() {
    let f = Fixture::new();
    f.db.write(|tx| {
        let failed = jobs::enqueue_suggestions(tx, &[WorkId(1)], 1)?;
        tx.execute("UPDATE jobs SET max_attempts=1 WHERE id=?1", [failed])?;
        assert_eq!(
            jobs::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id,
            failed
        );
        jobs::enqueue_suggestions(tx, &[WorkId(2)], 2)?;
        assert_eq!(
            jobs::fail(tx, failed, ErrorCode::Internal, 2)?,
            Some(jobs::JobState::Failed)
        );
        let followup = jobs::take_next(tx, &[JobResource::Cpu], 2)?.unwrap();
        assert_ne!(followup.id, failed);
        assert_eq!(followup.task.payload, Some(serde_json::json!([2])));
        Ok(())
    })
    .unwrap();
}

#[test]
fn cancelling_suggestions_requeues_only_scan_changes_after_the_request() {
    let f = Fixture::new();
    f.db.write(|tx| {
        let id = jobs::enqueue_suggestions(tx, &[WorkId(1)], 1)?;
        assert_eq!(jobs::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id, id);
        jobs::enqueue_suggestions(tx, &[WorkId(2)], 2)?;
        jobs::request_cancel(tx, id, 3)?;
        jobs::enqueue_suggestions(tx, &[WorkId(3), WorkId(4)], 4)?;
        jobs::request_cancel(tx, id, 5)?;
        jobs::enqueue_suggestions(tx, &[WorkId(3)], 6)?;
        assert!(jobs::take_next(tx, &[JobResource::Cpu], 6)?.is_none());
        assert!(jobs::cancel_active(tx, id, 7)?);
        assert!(!jobs::cancel_active(tx, id, 7)?);
        assert_eq!(jobs::get(tx, id)?.unwrap().state, jobs::JobState::Cancelled);
        let next = jobs::take_next(tx, &[JobResource::Cpu], 7)?.unwrap();
        assert_ne!(next.id, id);
        assert_eq!(next.task.payload, Some(serde_json::json!([3, 4])));
        assert_eq!(next.checkpoint, None);
        Ok(())
    })
    .unwrap();
    assert_eq!(f.job_counts(), (2, 0));
}

#[test]
fn scheduler_recovery_keeps_scan_changes_after_a_cancelled_rebuild() {
    let f = Fixture::new();
    f.seed(3, "[合成作者] 合成");
    let id =
        f.db.write(|tx| {
            let id = jobs::enqueue_suggestions(tx, &[], 1)?;
            assert_eq!(jobs::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id, id);
            jobs::enqueue_suggestions(tx, &[WorkId(2)], 2)?;
            jobs::request_cancel(tx, id, 3)?;
            jobs::enqueue_suggestions(tx, &[WorkId(3)], 4)?;
            Ok(id)
        })
        .unwrap();

    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    f.db.read(|conn| {
        assert_eq!(
            jobs::get(conn, id)?.unwrap().state,
            jobs::JobState::Cancelled
        );
        let payload: String = conn.query_row(
            "SELECT payload FROM jobs WHERE kind='suggest_tags' AND state='done'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(payload, "[2,3]");
        Ok(())
    })
    .unwrap();
    assert_eq!(f.job_counts(), (2, 1));
    assert!(f.items(1).is_empty());
    assert_eq!(f.items(2).len(), 1);
    assert_eq!(f.items(3).len(), 1);
    assert_eq!(f.version(), None);

    drop(scheduler);
    let scheduler = f.start();
    assert_eq!(f.job_counts(), (2, 1));
    f.db.write(|tx| jobs::enqueue_suggestions(tx, &[], 5))
        .unwrap();
    f.wait_for_jobs(&scheduler, 2);
    assert_eq!(f.db.read(repo::total).unwrap(), 3);
    assert_eq!(f.version(), Some(naming::dictionary_version().to_string()));
}

#[test]
fn cancelling_a_replacement_rebuild_keeps_scan_changes_before_and_after_replacement() {
    let f = Fixture::new();
    f.seed(3, "[合成作者] 合成");
    f.db.write(|tx| {
        let old = jobs::enqueue_suggestions(tx, &[], 1)?;
        assert_eq!(
            jobs::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id,
            old
        );
        jobs::request_cancel(tx, old, 2)?;
        // 模拟旧版本把取消后到达的扫描范围写到全量任务的检查点。
        assert!(jobs::set_checkpoint(
            tx,
            old,
            Some(&serde_json::json!([2])),
            3
        )?);

        let replacement = jobs::enqueue_suggestions(tx, &[], 4)?;
        assert_ne!(replacement, old);
        let local = jobs::enqueue_suggestions(tx, &[WorkId(3)], 5)?;
        assert_ne!(local, replacement);
        assert!(jobs::cancel_active(tx, replacement, 6)?);
        assert!(jobs::cancel_active(tx, old, 7)?);
        for id in [old, replacement] {
            assert_eq!(jobs::get(tx, id)?.unwrap().state, jobs::JobState::Cancelled);
        }
        let local = jobs::get(tx, local)?.unwrap();
        assert_eq!(local.state, jobs::JobState::Queued);
        assert_eq!(local.task.payload, Some(serde_json::json!([2, 3])));
        Ok(())
    })
    .unwrap();
    assert_eq!(f.job_counts(), (3, 0));

    let scheduler = f.start();
    f.wait_for_jobs(&scheduler, 1);
    f.db.read(|conn| {
        let payload: String = conn.query_row(
            "SELECT payload FROM jobs WHERE kind='suggest_tags' AND state='done'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(payload, "[2,3]");
        Ok(())
    })
    .unwrap();
    assert!(f.items(1).is_empty());
    assert_eq!(f.items(2).len(), 1);
    assert_eq!(f.items(3).len(), 1);
}

#[test]
fn scan_changes_enqueue_a_local_job_during_a_running_rebuild() {
    let f = Fixture::new();
    f.db.write(|tx| {
        let rebuild = jobs::enqueue_suggestions(tx, &[], 1)?;
        assert_eq!(
            jobs::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id,
            rebuild
        );
        let local = jobs::enqueue_suggestions(tx, &[WorkId(2)], 2)?;
        assert_ne!(local, rebuild);
        assert_eq!(jobs::get(tx, rebuild)?.unwrap().checkpoint, None);
        assert!(jobs::complete(tx, rebuild, 3)?);
        let local = jobs::get(tx, local)?.unwrap();
        assert_eq!(local.state, jobs::JobState::Queued);
        assert_eq!(local.task.payload, Some(serde_json::json!([2])));
        Ok(())
    })
    .unwrap();
}

#[test]
fn cancellation_preserves_only_finished_batches_and_leaves_version_stale() {
    let f = Fixture::new();
    f.seed(501, "[合成作者] 合成");
    let cancelled = Cell::new(false);
    let error = generate(
        &f.db,
        &[],
        || cancelled.get(),
        |count| {
            assert_eq!(count, 500);
            cancelled.set(true);
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::Cancelled);
    assert_eq!(f.db.read(repo::total).unwrap(), 500);
    assert_eq!(f.version(), None);
}

#[test]
fn merge_hides_redundant_local_pending_only_for_already_linked_works() {
    let f = Fixture::new();
    f.seed(4, "合成标题");
    f.db.write(|tx|{
        let from=tags::get_or_create(tx,Ns::Content,"old",1)?;
        let to=tags::get_or_create(tx,Ns::Author,"new",1)?;
        for id in [1,2]{
            tags::add_manual(tx,WorkId(id),to,1)?;
        }
        tx.execute_batch("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
                VALUES (1,'content','old','old',0.9,'local','pending',1,1),
                       (2,'content','old','old',0.9,'online','pending',1,1),
                       (3,'content','old','old',0.9,'local','pending',1,1),
                       (4,'content','old','old',0.9,'local','rejected',1,1)")?;
        tags::merge(tx,from,to)?;
        let mut query=tx.prepare("SELECT work_id,origin,state FROM tag_suggestions WHERE namespace='author' AND name='new' ORDER BY work_id")?;
        let rows=query.query_map([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(rows,vec![(2,"online".into(),"pending".into()),(3,"local".into(),"pending".into()),(4,"local".into(),"rejected".into())]);
        assert_eq!(tags::get(tx,to)?.work_count,2);
        Ok(())
    }).unwrap();
}
