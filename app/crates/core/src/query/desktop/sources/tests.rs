use super::*;
use crate::query::{desktop::confirmed_readers, mapped};
use crate::{
    db::repo::RootId,
    query::{DesktopIndex, LibraryQuery, SortKey, StatusFilter},
};
use std::{
    cell::Cell,
    fs,
    io::{Cursor, Write},
    sync::{mpsc, Barrier},
    thread,
};
use tempfile::TempDir;

mod budget_checks;

const N: usize = 180;

fn pack(tag: &str) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer.start_file("1.jpg", options).unwrap();
    writer.write_all(b"x").unwrap();
    writer.start_file("ComicInfo.xml", options).unwrap();
    write!(
        writer,
        "<ComicInfo><Tags>other:{tag}</Tags><PageCount>1</PageCount></ComicInfo>"
    )
    .unwrap();
    writer.finish().unwrap().into_inner()
}

struct Fixture {
    index: DesktopIndex,
    root: TempDir,
    uid: String,
    real: Option<(u32, PathBuf)>,
}

impl Fixture {
    fn new() -> Self {
        Self::sized(N)
    }

    fn sized(count: usize) -> Self {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(LibraryDb::open(root.path().join("db")).unwrap());
        let uid=db.write(move |tx|{
            tx.execute_batch("INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,0);
                INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'root','测试',0);")?;
            for i in 1..=count {
                tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(?1,'书','书',0,0)",[i])?;
                tx.execute("INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                    VALUES(?1,?1,1,printf('%d/版本.zip',?1),'版本','zip',0,1,1,1,1,1)",[i])?;
            }
            registration::identity(tx)
        }).unwrap();
        let bytes = pack("初始");
        for i in 1..=count {
            let folder = root.path().join("root").join(i.to_string());
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("版本.zip"), &bytes).unwrap();
        }
        let index = DesktopIndex::new(db);
        let obj = Self {
            index,
            root,
            uid,
            real: None,
        };
        obj.enable(true);
        obj
    }

    fn enable(&self, active: bool) {
        local_import::save(
            &self.index.db,
            &self.uid,
            active,
            false,
            Rules {
                archives: true,
                ..Default::default()
            },
            false,
        )
        .unwrap();
    }
    fn volumes(&self) -> Vec<(u32, PathBuf)> {
        vec![self
            .real
            .clone()
            .unwrap_or_else(|| (1, self.root.path().into()))]
    }
    fn serial(&self, path: &Path) -> Option<u32> {
        if self.real.is_some() {
            return benzi_platform::volume_of(path).ok().map(|v| v.serial);
        }
        (path == self.root.path()).then_some(1)
    }
    fn count(&self, word: &str) -> usize {
        self.try_count(word).unwrap()
    }
    fn try_count(&self, word: &str) -> Result<usize, DbError> {
        let q = LibraryQuery {
            text: Some(word),
            root: None,
            include: &[],
            exclude: &[],
            rating_min: None,
            rating_max: None,
            unrated: false,
            formats: &[],
            series_id: None,
            status: StatusFilter::Ok,
            sort: SortKey::Title,
            descending: false,
            seed: 0,
        };
        self.index.read(
            [word],
            || self.volumes(),
            |p| self.serial(p),
            || false,
            |v| Ok(v.list(&q, true)?.len()),
        )
    }
    fn stats(&self) -> (usize, usize) {
        let cache = self.index.cache.lock().unwrap();
        (cache.reads, cache.probes)
    }
}

#[test]
fn only_matching_reader_generations_survive_a_write_or_a_stale_transaction() {
    let f = Fixture::new();
    let db = &f.index.db;
    assert_eq!(f.count("初始"), N);
    {
        let cache = f.index.cache.lock().unwrap();
        assert_eq!(cache.plan.as_ref().unwrap().readers.len(), 4);
        assert_eq!(cache.fields.as_ref().unwrap().readers.len(), 4);
    }
    let (anchor, dict) = db.read(mapped::desktop_epoch).unwrap();
    assert_eq!(confirmed_readers(db, &anchor, &dict).unwrap().len(), 4);
    // 模拟在两次检查中间撤权。另一条连接碰巧具有相同的数值也不算证据。
    f.enable(false);
    assert!(confirmed_readers(db, &anchor, &dict).unwrap().is_empty());
    assert_eq!(f.count("初始"), 0);
    f.enable(true);
    assert_eq!(f.count("初始"), N);
    let (anchor, dict) = db.read(mapped::desktop_epoch).unwrap();
    db.set_search_dictionary(Arc::new(Dictionary::default()));
    assert!(confirmed_readers(db, &anchor, &dict).unwrap().is_empty());
    // 已开始的读事务保留旧快照，不能把该连接原来的标记转到当前查询。
    thread::scope(|scope| {
        let (started, read) = mpsc::channel();
        let (resume, finish) = mpsc::channel();
        let held = scope.spawn(move || {
            db.read(|c| {
                let tx = c.unchecked_transaction()?;
                let (token, _) = mapped::desktop_epoch(&tx)?;
                assert!(Plan::load(&tx, Budget::default())?.rules.is_some());
                started.send(()).unwrap();
                finish.recv_timeout(Duration::from_secs(10)).unwrap();
                assert!(Plan::load(&tx, Budget::default())?.rules.is_some());
                drop(tx);
                let (fresh, _) = mapped::desktop_epoch(c)?;
                assert!(!Arc::ptr_eq(&token, &fresh));
                Ok(())
            })
        });
        read.recv_timeout(Duration::from_secs(10)).unwrap();
        f.enable(false);
        let count = f.count("初始");
        resume.send(()).unwrap();
        held.join().unwrap().unwrap();
        assert_eq!(count, 0);
    });
    for _ in 0..5 {
        assert_eq!(f.count("初始"), 0);
    }
    f.enable(true);
    assert_eq!(f.count("初始"), N);
}

#[test]
fn cold_concurrent_reads_incremental_probes_missed_events_and_rebuild() {
    let f = Fixture::new();
    let gate = Barrier::new(8);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                gate.wait();
                assert_eq!(f.count("初始"), N);
            });
        }
    });
    assert_eq!(f.stats().0, N);
    assert_eq!(f.index.cache.lock().unwrap().words.len(), 1);
    let before = f.stats().1;
    assert_eq!(f.count("改变"), 0);
    assert_eq!(f.stats(), (N, before + PROBES));
    f.index.cache.lock().unwrap().last_interval = Some(Instant::now() - VERIFY);
    let before = f.stats().1;
    assert_eq!(f.count("初始"), N);
    assert_eq!(f.stats(), (N, before + INTERVAL_PROBES));

    fs::write(f.root.path().join("root/137/版本.zip"), pack("改变后的词")).unwrap();
    f.index.changed(&WatchBatch {
        root_id: RootId(1),
        scope: WatchScope::Directories(vec!["137".into()]),
    });
    assert_eq!(f.count("改变"), 1);
    assert_eq!(f.stats().0, N + 1);
    // 丢掉一次通知仍须恢复，独立核滚动复查和过期兜底。
    fs::write(
        f.root.path().join("root/117/版本.zip"),
        pack("无通知也更新"),
    )
    .unwrap();
    for _ in 0..N.div_ceil(PROBES) {
        if f.count("无通知") == 1 {
            break;
        }
    }
    assert_eq!(f.count("无通知"), 1);
    fs::write(
        f.root.path().join("root/151/版本.zip"),
        pack("过期复核新词"),
    )
    .unwrap();
    f.index.cache.lock().unwrap().checked = Some(Instant::now() - SWEEP);
    assert_eq!(f.count("过期"), 1);
    assert_eq!(f.stats().0, N + 3);

    f.index
        .db
        .write(|tx| {
            tx.execute(
                "UPDATE editions SET fp=zeroblob(16),fp_algo=1 WHERE id=1",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let before = f.stats().1;
    f.index.cache.lock().unwrap().last_interval = Some(Instant::now());
    assert_eq!(f.count("初始"), N - 3);
    assert_eq!(f.stats().0, N + 4);
    assert!(f.stats().1 - before <= PROBES + 1);
    f.index.changed(&WatchBatch {
        root_id: RootId(1),
        scope: WatchScope::Overflow,
    });
    assert_eq!(f.count("改变"), 1);
    assert_eq!(f.stats().0, N + 4);
    f.index.volume_changed(VolumeId(1));
    assert_eq!(f.count("改变"), 1);
    assert_eq!(f.stats().0, 2 * N + 4);
    f.enable(false);
    assert_eq!(f.count("改变"), 0);
    let cache = f.index.cache.lock().unwrap();
    assert!(cache.files.is_empty() && cache.words.is_empty());
    drop(cache);
    f.enable(true);
    assert_eq!(f.count("改变"), 1);
    assert_eq!(f.stats().0, 3 * N + 4);
}

#[test]
#[ignore = "模拟距上次全量核验 60 秒；只探测文件状态，不重复解包"]
fn desktop_expired_benchmark() {
    println!("BENCH_PID={}", std::process::id());
    for count in [1200, 25000] {
        let mut f = Fixture::sized(count);
        let (mount, rel) =
            benzi_platform::split_volume_path(&f.root.path().join("root").canonicalize().unwrap())
                .unwrap();
        let serial = benzi_platform::volume_of(&mount).unwrap().serial;
        f.index
            .db
            .write(move |tx| {
                tx.execute("UPDATE volumes SET serial=?1 WHERE id=1", [serial])?;
                tx.execute("UPDATE roots SET rel_path=?1 WHERE id=1", [rel])?;
                Ok(())
            })
            .unwrap();
        f.real = Some((serial, mount));
        assert_eq!(f.count("初始"), count);
        let mut sweep = Vec::new();
        let mut after = Vec::new();
        for _ in 0..5 {
            let before = f.stats();
            {
                let mut cache = f.index.cache.lock().unwrap();
                cache.checked = Some(Instant::now() - SWEEP);
                cache.last_interval = Some(Instant::now() - VERIFY);
            }
            let now = Instant::now();
            assert_eq!(f.count("初始"), count);
            sweep.push(now.elapsed().as_secs_f64() * 1000.);
            assert_eq!(f.stats(), (before.0, before.1 + count));
            let now = Instant::now();
            assert_eq!(f.count("初始"), count);
            after.push(now.elapsed().as_secs_f64() * 1000.);
            assert_eq!(f.stats(), (before.0, before.1 + count + PROBES));
        }
        let metrics = std::collections::BTreeMap::from([
            (format!("sweep_{count}"), sweep),
            (format!("after_{count}"), after),
        ]);
        println!("BENCH_METRICS={}", serde_json::to_string(&metrics).unwrap());
    }
}

#[test]
fn temporarily_missing_sources_use_bounded_retries_and_can_recover() {
    let f = Fixture::new();
    let path = f.root.path().join("root");
    fs::rename(&path, f.root.path().join("saved")).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(f.count("初始"), 0);
    assert_eq!(f.stats(), (N, N));
    assert_eq!(f.count("初始"), 0);
    assert_eq!(f.stats(), (N + PROBES, N + PROBES));
    fs::remove_dir(&path).unwrap();
    fs::rename(f.root.path().join("saved"), &path).unwrap();
    f.index.changed(&WatchBatch {
        root_id: RootId(1),
        scope: WatchScope::Overflow,
    });
    assert_eq!(f.count("初始"), N);
    assert_eq!(f.stats().0, 2 * N + PROBES);
}

#[test]
fn volume_replacement_event_or_long_batch_discard_partial_and_inflight_results() {
    let f = Fixture::new();
    let probes = Cell::new(0);
    let verify = |path: &Path| {
        probes.set(probes.get() + 1);
        if probes.get() == 3 {
            Some(2)
        } else {
            f.serial(path)
        }
    };
    // 挂载列表仍给出原路径且没有任何卷事件。第三个版本前实测发现盘符已属于别卷。
    let replaced = f.index.read(
        ["初始"],
        || f.volumes(),
        verify,
        || false,
        |_| panic!("不准返回旧结果"),
    );
    assert!(matches!(replaced, Err::<(), _>(DbError::Conflict(_))));
    assert_eq!(probes.get(), 3);
    assert_eq!(f.stats().0, 2);
    assert!(f.index.cache.lock().unwrap().words.is_empty());
    assert_eq!(f.count("初始"), N);
    assert_eq!(f.stats().0, N + 2);
    // 另一路查询已经取得热结果，此时新读取发现盘符失效，即使监视漏报也要使旧结果失效。
    let old = f.index.read(
        ["初始"],
        || f.volumes(),
        |_| panic!("热态不应重开"),
        || false,
        |_| {
            thread::scope(|scope| {
                scope
                    .spawn(|| {
                        fs::write(f.root.path().join("root/1/版本.zip"), pack("变化后的标签"))
                            .unwrap();
                        f.index.changed(&WatchBatch {
                            root_id: RootId(1),
                            scope: WatchScope::Overflow,
                        });
                        let failed =
                            f.index
                                .read(["变化"], || f.volumes(), |_| None, || false, |_| Ok(()));
                        assert!(matches!(failed, Err(DbError::Conflict(_))));
                    })
                    .join()
                    .unwrap()
            });
            Ok(())
        },
    );
    assert!(matches!(old, Err(DbError::Conflict(_))));
    assert!(f.index.cache.lock().unwrap().words.is_empty());
    let first = Cell::new(true);
    let event = f.index.read(
        ["变化"],
        || f.volumes(),
        |p| {
            if first.replace(false) {
                f.index.volume_changed(VolumeId(1))
            }
            f.serial(p)
        },
        || false,
        |_| Ok(()),
    );
    assert!(matches!(event, Err(DbError::Conflict(_))));
    assert_eq!(f.stats().0, N + 2);
    // 一次缓慢系统调用之后还要刷新挂载列表，不能只在整批结束时发现根已经移除。
    let calls = Cell::new(0);
    let slow = f.index.read(
        ["变化"],
        || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                f.volumes()
            } else {
                vec![]
            }
        },
        |p| {
            thread::sleep(RECHECK_MOUNTS + Duration::from_millis(30));
            f.serial(p)
        },
        || false,
        |_| Ok(()),
    );
    assert!(matches!(slow, Err(DbError::Conflict(_))));
    assert_eq!(calls.get(), 2);
    assert_eq!(f.stats().0, N + 3);
    assert!(f.index.cache.lock().unwrap().words.is_empty());
    assert_eq!(f.count("变化"), 1);
    assert_eq!(f.stats().0, 2 * N + 3);
    // 监视未报、另一条查询先发现整卷离线。它可以继续查笔记，旧查询不能交出离线卷结果。
    let late = f.index.read(
        ["变化"],
        || f.volumes(),
        |p| f.serial(p),
        || false,
        |_| {
            thread::scope(|s| {
                s.spawn(|| {
                    f.index.read(
                        ["变化"],
                        Vec::new,
                        |_| panic!("离线卷不应读取"),
                        || false,
                        |_| Ok(()),
                    )
                })
                .join()
                .unwrap()
            })
        },
    );
    assert!(matches!(late, Err(DbError::Conflict(_))));
    assert!(f.index.cache.lock().unwrap().words.is_empty());
}

#[test]
fn cancellation_revocation_and_read_pool_remain_available_during_file_checks() {
    let f = Fixture::new();
    let steps = Cell::new(0);
    let interrupted = f.index.read(
        ["初始"],
        || f.volumes(),
        |p| f.serial(p),
        || {
            steps.set(steps.get() + 1);
            steps.get() > 8
        },
        |_| Ok(()),
    );
    assert!(matches!(interrupted, Err(DbError::Closed)));
    let partial = f.stats().0;
    assert!((1..N).contains(&partial));
    let revoked = f.index.read(
        ["初始"],
        || {
            f.enable(false);
            f.volumes()
        },
        |p| f.serial(p),
        || false,
        |_| Ok(()),
    );
    assert!(matches!(revoked, Err(DbError::Conflict(_))));
    assert_eq!(f.stats().0, partial);
    assert_eq!(f.count("初始"), 0);
    f.enable(true);
    let first = Cell::new(true);
    f.index
        .read(
            ["初始"],
            || {
                if first.replace(false) {
                    // 给四个并发读者分别保留连接，直至全部到齐。首建不得持有任何读连接。
                    thread::scope(|s| {
                        let (ready, receiver) = mpsc::channel();
                        let mut releases = Vec::new();
                        for _ in 0..4 {
                            let (release, rx) = mpsc::channel();
                            releases.push(release);
                            let ready = ready.clone();
                            let db = &f.index.db;
                            s.spawn(move || {
                                db.read(|_| {
                                    ready.send(()).unwrap();
                                    rx.recv_timeout(Duration::from_secs(15)).unwrap();
                                    Ok(())
                                })
                                .unwrap()
                            });
                        }
                        for _ in 0..4 {
                            receiver.recv_timeout(Duration::from_secs(10)).unwrap()
                        }
                        for sender in releases {
                            sender.send(()).unwrap()
                        }
                    });
                }
                f.volumes()
            },
            |p| f.serial(p),
            || false,
            |_| Ok(()),
        )
        .unwrap();
    assert_eq!(f.count("初始"), N);
}
