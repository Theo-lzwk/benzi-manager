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
