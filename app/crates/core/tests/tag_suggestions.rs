mod scan_support;

use benzi_core::{
    db::{
        repo::{
            jobs, suggestions as repo, tags, tags::TagNamespace as Ns, RootId, VolumeId, WorkId,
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
            vec![Arc::new(SuggestTagsHandler::new(self.db.clone(), || {}))],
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
