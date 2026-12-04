#![cfg(windows)]

use benzi_core::{
    db::{repo::RootId, LibraryDb},
    scan::{run_scan, ScanMode, ScanRequest},
    watch::{RootWatcher, WatchBatch, WatchScope},
};
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

const QUIET: Duration = Duration::from_millis(300);
const WAIT: Duration = Duration::from_secs(10);
const ROOT: RootId = RootId(1);

fn watch(
    root: &Path,
    db: Option<Arc<LibraryDb>>,
) -> (RootWatcher, Receiver<(Instant, WatchBatch)>) {
    let (tx, rx) = mpsc::channel();
    let callback = Box::new(move |batch| {
        let _ = tx.send((Instant::now(), batch));
    });
    let guard = match db {
        Some(db) => RootWatcher::start_with_db(ROOT, root.to_owned(), db, Some(QUIET), callback),
        None => RootWatcher::start(ROOT, root.to_owned(), QUIET, callback),
    }
    .unwrap();
    (guard, rx)
}

fn expect_paths(rx: &Receiver<(Instant, WatchBatch)>, names: &[&str]) {
    let expected: BTreeSet<_> = names.iter().map(|s| s.to_string()).collect();
    let mut found = BTreeSet::new();
    let start = Instant::now();
    while found.len() < expected.len() {
        let (_, batch) = rx
            .recv_timeout(WAIT.saturating_sub(start.elapsed()))
            .unwrap_or_else(|_| {
                panic!("监控未收到 {} 个目录", expected.difference(&found).count())
            });
        assert_eq!(batch.root_id, ROOT);
        let WatchScope::Directories(paths) = batch.scope else {
            panic!("收到意外的全根检查")
        };
        for path in paths {
            assert!(expected.contains(&path), "意外目录 {path}");
            assert!(found.insert(path), "重复目录通知");
        }
    }
    assert_eq!(rx.recv_timeout(QUIET * 2), Err(RecvTimeoutError::Timeout));
}

fn write_page(root: &Path, name: &str, page: usize) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{page:03}.jpg")), [page as u8]).unwrap();
}

fn settle_fixture_writes() {
    // 预置文件关闭后，Windows 仍可能延迟发出目录写入通知。
    thread::sleep(QUIET * 2);
}

#[test]
fn fifty_pages_wait_for_quiet_after_the_final_write() {
    let root = tempdir().unwrap();
    let (mut watcher, rx) = watch(root.path(), None);
    for page in 0..50 {
        if page > 0 {
            thread::sleep(Duration::from_millis(20));
        }
        write_page(root.path(), "合成册", page);
        assert!(rx.try_recv().is_err(), "写入过程中发出了扫描请求");
    }
    let last_write = Instant::now();
    let (ready, batch) = rx.recv_timeout(WAIT).unwrap();
    assert!(ready.duration_since(last_write) >= QUIET);
    assert_eq!(batch.scope, WatchScope::Directories(vec!["合成册".into()]));
    assert_eq!(rx.recv_timeout(QUIET * 2), Err(RecvTimeoutError::Timeout));
    let stop_at = Instant::now();
    watcher.stop();
    assert!(stop_at.elapsed() < Duration::from_secs(1));
}

#[test]
fn three_interleaved_books_each_emit_one_candidate() {
    let root = tempdir().unwrap();
    let (_watcher, rx) = watch(root.path(), None);
    for page in 0..5 {
        for name in ["first", "second", "third"] {
            write_page(root.path(), name, page);
        }
    }
    expect_paths(&rx, &["first", "second", "third"]);
}

#[test]
fn quiet_book_is_delivered_while_another_book_keeps_changing() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::create_dir(root.join("busy")).unwrap();
    settle_fixture_writes();
    let (_watcher, rx) = watch(root, None);
    let (started, first_write) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let writer_stop = stop.clone();
    let busy = root.join("busy/001.jpg");
    let writer = thread::spawn(move || {
        fs::write(&busy, b"first").unwrap();
        started.send(()).unwrap();
        let mut writes = 1;
        while !writer_stop.load(Ordering::Relaxed) {
            fs::write(&busy, [writes as u8]).unwrap();
            writes += 1;
            thread::sleep(Duration::from_millis(5));
        }
        writes
    });
    let observed = (|| {
        first_write.recv_timeout(WAIT).ok()?;
        write_page(root, "quiet", 0);
        let finished = Instant::now();
        let limit = QUIET + Duration::from_millis(500);
        while let Ok((at, batch)) = rx.recv_timeout(limit.saturating_sub(finished.elapsed())) {
            let WatchScope::Directories(paths) = batch.scope else {
                return None;
            };
            if paths.iter().any(|path| path == "quiet") {
                return Some(at.saturating_duration_since(finished));
            }
        }
        None
    })();
    stop.store(true, Ordering::Relaxed);
    assert!(writer.join().unwrap() > 1);
    assert!(observed.is_some_and(|delay| delay <= QUIET + Duration::from_millis(500)));
}

#[test]
fn stop_and_drop_discard_pending_and_later_filesystem_events() {
    for explicit_stop in [true, false] {
        let root = tempdir().unwrap();
        let (mut watcher, rx) = watch(root.path(), None);
        write_page(root.path(), "first", 0);
        rx.recv_timeout(WAIT).unwrap();

        write_page(root.path(), "pending", 0);
        if explicit_stop {
            watcher.stop();
        } else {
            drop(watcher);
        }
        write_page(root.path(), "after-stop", 0);
        assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
    }
}

#[test]
fn removing_the_watched_directory_terminates_monitoring() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    fs::create_dir(&root).unwrap();
    settle_fixture_writes();
    let (_watcher, rx) = watch(&root, None);
    fs::remove_dir(&root).unwrap();
    let (_, batch) = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(batch.scope, WatchScope::Terminated);
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn one_hundred_consecutive_books_are_all_reported_once() {
    let root = tempdir().unwrap();
    let (_watcher, rx) = watch(root.path(), None);
    let names: Vec<_> = (0..100).map(|n| format!("book-{n:03}")).collect();
    for name in &names {
        write_page(root.path(), name, 0);
    }
    expect_paths(&rx, &names.iter().map(String::as_str).collect::<Vec<_>>());
}

fn database(path: &Path) -> Arc<LibraryDb> {
    let db = Arc::new(LibraryDb::open(path).unwrap());
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'','测试',0);",
        )?;
        Ok(())
    }).unwrap();
    db
}

#[test]
fn directory_delete_and_rename_check_the_parent() {
    let tmp = tempdir().unwrap();
    let db = database(&tmp.path().join("db"));
    let root = tmp.path().join("root");
    write_page(&root, "group/old", 0);
    write_page(&root, "group/other", 0);
    run_scan(
        &db,
        &ScanRequest {
            root_id: ROOT,
            root_path: root.clone(),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    settle_fixture_writes();
    let (_watcher, rx) = watch(&root, Some(db));

    write_page(&root, "group/other", 1);
    expect_paths(&rx, &["group/other"]);
    fs::remove_dir_all(root.join("group/old")).unwrap();
    expect_paths(&rx, &["group"]);
    fs::rename(root.join("group/other"), root.join("group/new")).unwrap();
    expect_paths(&rx, &["group"]);
}

#[test]
fn deleting_a_file_in_an_unknown_directory_checks_the_known_multivolume() {
    let tmp = tempdir().unwrap();
    let db = database(&tmp.path().join("db"));
    let root = tmp.path().join("root");
    write_page(&root, "series", 0);
    write_page(&root, "series/volume", 0);
    run_scan(
        &db,
        &ScanRequest {
            root_id: ROOT,
            root_path: root.clone(),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    write_page(&root, "series/unknown", 0);
    settle_fixture_writes();
    let (_watcher, rx) = watch(&root, Some(db));

    fs::remove_file(root.join("series/unknown/000.jpg")).unwrap();
    expect_paths(&rx, &["series"]);
}

#[test]
fn copy_is_ingested_only_after_quiet_and_only_for_its_subtree() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("root");
    let db = database(&tmp.path().join("db"));
    write_page(&root, "untouched", 0);
    let (tx, rx) = mpsc::channel();
    let (enqueue, queued) = mpsc::channel::<WatchBatch>();
    let serial = benzi_platform::volume_of(&root).unwrap().serial;
    settle_fixture_writes();
    let scan_root = root.clone();
    let scan_db = db.clone();
    let scanner = thread::spawn(move || {
        for batch in queued {
            for req in batch.into_scan_requests(scan_root.clone(), 2, Some(serial)) {
                let result = run_scan(&scan_db, &req, &AtomicBool::new(false), &|_| {});
                let _ = tx.send((req.subtree, result));
            }
        }
    });
    let watcher = RootWatcher::start_with_db(
        ROOT,
        root.clone(),
        db.clone(),
        Some(QUIET),
        Box::new(move |batch| {
            let _ = enqueue.send(batch);
        }),
    )
    .unwrap();
    for i in 0..25 {
        if i > 0 {
            thread::sleep(Duration::from_millis(20));
        }
        write_page(&root, "incoming", i);
        let count: i64 = db
            .read(|conn| Ok(conn.query_row("SELECT count(*) FROM editions", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(count, 0);
    }
    let (subtree, result) = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(subtree.as_deref(), Some("incoming"));
    assert_eq!(result.unwrap().stats.editions_added, 1);
    let editions = db
        .read(|conn| {
            let mut stmt =
                conn.prepare("SELECT rel_path,page_count FROM editions ORDER BY rel_path")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    assert_eq!(editions, [("incoming".into(), 25)]);
    drop(watcher);
    scanner.join().unwrap();
}
