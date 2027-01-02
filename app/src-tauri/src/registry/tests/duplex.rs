//! 两个生产窗口、运行池与实际 SQLite 写连接。所有内容目录来自本次测试的临时目录。
use super::*;
use crate::{
    selection::{Request, WindowSelection, MAIN},
    state::Service,
};
use benzi_core::db::repo::RootId;
use benzi_ipc::{BackupPath, EditionId, PageCopyArgs, RestoreBackupArgs, RootDto, UiPreferences};
use std::{
    sync::{mpsc, Barrier},
    thread,
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(20);
const SECOND: &str = "second";

fn wait_for(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "后台任务未按时完成");
        thread::sleep(Duration::from_millis(10));
    }
}

struct Pair {
    host: AppState,
    second: WindowSelection,
    services: [Arc<Service>; 2],
}

impl Pair {
    fn open(dir: &Path) -> Self {
        let data = dir.join("data");
        let host = launch(&data);
        let catalog = host.catalog.as_ref().unwrap();
        let a = create(catalog);
        let b = create(catalog);
        drop(host);
        let host = launch(&data);
        host.start();
        let first = host.service().unwrap();
        assert_eq!(first.record.library_uid, a);
        wait_for(|| first.scheduler().is_ok());
        let second = WindowSelection::initial(SECOND, &host, &b).unwrap();
        let other = host.open_library(&b).unwrap();
        assert!(Arc::ptr_eq(&first.catalog, &other.catalog));
        assert_eq!(other.record.library_uid, b);
        assert!(!Arc::ptr_eq(&first.db, &other.db));
        Self {
            host,
            second,
            services: [first, other],
        }
    }

    fn request(&self, i: usize) -> Request {
        let (window, label) = if i == 0 {
            (self.host.desktop().unwrap(), MAIN)
        } else {
            (&self.second, SECOND)
        };
        let context = window.context(label).unwrap().unwrap();
        let request = window.request(label, &context, true).unwrap();
        assert!(Arc::ptr_eq(request.service(), &self.services[i]));
        request
    }

    fn pause(&self) {
        for service in &self.services {
            service.scheduler().unwrap().set_paused(true);
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        self.host.shutdown();
    }
}

fn add(service: &Service, path: &Path) -> Result<RootDto> {
    service.roots_add(AddRootArgs {
        path: paths::display_path(path),
    })
}

fn prefs() -> UiPreferences {
    UiPreferences {
        entries: Vec::new(),
    }
}

fn backup_dir(service: &Service, dir: &Path) -> Result<()> {
    let mut settings = service.backup_settings()?;
    settings.directory = paths::display_path(dir);
    service.backup_configure(settings).map(drop)
}

fn assert_count(service: &Service, count: usize) {
    assert_eq!(service.roots_list().unwrap().len(), count);
    let paths::RootPaths::Versioned {
        format_version: 1,
        roots: Some(entries),
    } = load(&service.data_dir.join("roots.json")).unwrap().unwrap()
    else {
        panic!("未落盘版本标记")
    };
    assert_eq!(entries.len(), count);
}

fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut entries = Vec::new();
    for item in fs::read_dir(dir).unwrap() {
        let path = item.unwrap().path();
        if path.is_dir() {
            entries.extend(tree(&path));
            entries.push((path, Vec::new()));
        } else {
            let bytes = fs::read(&path).unwrap();
            entries.push((path, bytes));
        }
    }
    entries.sort();
    entries
}

#[test]
fn simultaneous_claims_have_one_owner_and_removal_never_needs_the_other_gate() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("shared");
    let child = root.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("source"), b"unchanged").unwrap();
    let before = tree(&root);
    let pair = Pair::open(tmp.path());
    pair.pause();
    let catalog = &pair.services[0].catalog;
    let (reads, waited) = catalog.guard_stats();
    for round in 0..6 {
        let barrier = Arc::new(Barrier::new(2));
        let (done, results) = mpsc::channel();
        let workers = [round % 2, 1 - round % 2].map(|i| {
            let request = pair.request(i);
            let barrier = barrier.clone();
            let root = root.clone();
            let done = done.clone();
            thread::spawn(move || {
                barrier.wait();
                let start = Instant::now();
                let result = request.run(|s| add(s, &root));
                done.send((i, result, start.elapsed())).unwrap();
            })
        });
        let mut winner = None;
        for _ in 0..2 {
            let (i, result, elapsed) = results.recv_timeout(LIMIT).unwrap();
            eprintln!("交叉添加第 {round} 轮，窗口 {i} 含锁等待 {elapsed:?}");
            match result {
                Ok(root) => assert!(winner.replace((i, RootId(root.id.0))).is_none()),
                Err(e) => assert_eq!(e.code, Code::PathNotAllowed),
            }
        }
        for worker in workers {
            worker.join().unwrap();
        }
        let (i, id) = winner.unwrap();
        let owner = &pair.services[i];
        let other = &pair.services[1 - i];
        assert_count(owner, 1);
        assert_count(other, 0);
        // 故意让删除停在持有本库清单锁、未取登记锁处。对方此时仍应能判断归属。
        let request = pair.request(i);
        let (entered, waiting) = mpsc::channel();
        let (go, resume) = mpsc::channel();
        let removing = thread::spawn(move || {
            request.run(|s| {
                s.remove_root(id, || {
                    entered.send(()).unwrap();
                    resume.recv_timeout(LIMIT).unwrap();
                })
            })
        });
        waiting.recv_timeout(LIMIT).unwrap();
        assert_eq!(add(other, &child).unwrap_err().code, Code::PathNotAllowed);
        assert_eq!(
            backup_dir(other, &root).unwrap_err().code,
            Code::PathNotAllowed
        );
        go.send(()).unwrap();
        removing.join().unwrap().unwrap();
        assert_count(owner, 0);
        let transferred = add(other, &root).unwrap();
        other.remove_root(RootId(transferred.id.0), || {}).unwrap();
        assert_count(other, 0);
        assert_eq!(tree(&root), before);
    }
    let (total, elapsed) = catalog.guard_stats();
    eprintln!(
        "六轮双窗口读盘 {} 次，累计锁等待 {:?}",
        total - reads,
        Duration::from_nanos(elapsed - waited)
    );
}

#[test]
fn committed_roots_survive_manifest_failure_cancel_timeout_and_delete_rollback() {
    let tmp = tempdir().unwrap();
    let pair = Pair::open(tmp.path());
    pair.pause();
    let [a, b] = &pair.services;
    let root = tmp.path().join("book");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("source"), b"synthetic").unwrap();
    let before = tree(&root);
    let manifest = a.data_dir.join("roots.json");
    a.roots_gate.lock().unwrap().write_failures = 2;
    let id = RootId(add(a, &root).unwrap().id.0);
    assert_eq!(
        load(&manifest).unwrap(),
        Some(paths::RootPaths::Versioned {
            format_version: 1,
            roots: None
        })
    );
    assert_eq!(add(b, &root).unwrap_err().code, Code::PathNotAllowed);
    assert_eq!(backup_dir(b, &root).unwrap_err().code, Code::PathNotAllowed);
    assert!(a.backup_create(prefs()).unwrap().bytes > 0);
    assert_count(a, 1);
    a.db.write(move |tx| {
        let count = tx.execute(
            "UPDATE jobs SET state='running' WHERE kind='scan_full' AND target_id=?1",
            [id],
        )?;
        assert_eq!(count, 1);
        // 让取消请求暂时无法结束任务，走真实调度器的取消和超时路径。
        tx.execute_batch(
            "CREATE TRIGGER delay_cancel BEFORE UPDATE OF state ON jobs
             WHEN OLD.state='running' AND NEW.state='cancelled' BEGIN SELECT RAISE(IGNORE); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        a.remove_root_with_timeout(id, || {}, Duration::from_millis(25))
            .unwrap_err()
            .code,
        Code::Busy
    );
    assert_count(a, 1);
    assert!(!a.removing_roots.lock().unwrap().contains(&id));
    assert_eq!(add(b, &root).unwrap_err().code, Code::PathNotAllowed);
    a.db.write(|tx| {
        tx.execute_batch(
            "DROP TRIGGER delay_cancel;
             CREATE TRIGGER refuse_delete BEFORE DELETE ON roots
             BEGIN SELECT RAISE(ABORT, 'synthetic'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(a.remove_root(id, || {}).is_err());
    assert!(!a.removing_roots.lock().unwrap().contains(&id));
    assert_count(a, 1);
    assert_eq!(add(b, &root).unwrap_err().code, Code::PathNotAllowed);
    a.db.write(|tx| {
        tx.execute_batch("DROP TRIGGER refuse_delete;")?;
        Ok(())
    })
    .unwrap();
    a.roots_gate.lock().unwrap().write_failures = 2;
    a.remove_root(id, || {}).unwrap();
    assert_eq!(
        load(&manifest).unwrap(),
        Some(paths::RootPaths::Versioned {
            format_version: 1,
            roots: None
        })
    );
    add(b, &root).unwrap();
    assert_eq!(add(a, &root).unwrap_err().code, Code::PathNotAllowed);
    assert!(a.backup_create(prefs()).unwrap().bytes > 0);
    assert_count(a, 0);
    assert_count(b, 1);
    assert_eq!(tree(&root), before);
}

fn page(fill: u8) -> Vec<u8> {
    // 一个像素的 24 位 BMP。两个库使用相同的相对路径和不同的内容。
    let mut bytes = vec![0u8; 58];
    bytes[..2].copy_from_slice(b"BM");
    for (offset, value) in [(2, 58u32), (10, 54), (14, 40), (18, 1), (22, 1), (34, 4)] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[26] = 1;
    bytes[28] = 24;
    bytes[54..57].fill(fill);
    bytes
}

fn copy(service: &Service, dir: &Path) -> Result<Vec<u8>> {
    let file = service.pages_copy_to(PageCopyArgs {
        edition_id: EditionId(1),
        page: 0,
        dir: paths::display_path(dir),
    })?;
    Ok(fs::read(file.path).unwrap())
}

#[test]
fn opposite_page_copies_and_backups_recheck_the_destination_under_lock() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let roots = ["A", "B"].map(|name| dir.join(name));
    let output = dir.join("output");
    let configured = dir.join("configured");
    fs::create_dir(&output).unwrap();
    fs::create_dir(&configured).unwrap();
    for (i, root) in roots.iter().enumerate() {
        let book = root.join("book");
        fs::create_dir_all(&book).unwrap();
        fs::write(book.join("page.bmp"), page(i as u8 + 10)).unwrap();
    }
    assert!(std::process::Command::new("cmd.exe")
        .current_dir(dir)
        .args(["/d", "/c", "mklink", "/j", "alias", "B"])
        .output()
        .unwrap()
        .status
        .success());
    let snapshot = || [&roots[0], &roots[1], &configured].map(|dir| tree(dir));
    let before = snapshot();
    let pair = Pair::open(dir);
    // 设置保存时目标尚未登记。实际创建时即使设置未变，也必须重新验证对侧新根。
    for (i, service) in pair.services.iter().enumerate() {
        backup_dir(service, &roots[1 - i]).unwrap();
    }
    for (i, service) in pair.services.iter().enumerate() {
        add(service, &roots[i]).unwrap();
    }
    for service in &pair.services {
        wait_for(|| service.roots_list().unwrap()[0].last_full_scan_at.is_some());
        assert_eq!(
            service.backup_create(prefs()).unwrap_err().code,
            Code::PathNotAllowed
        );
        assert_eq!(
            copy(service, &configured).unwrap_err().code,
            Code::TargetInLibrary
        );
        assert_eq!(
            backup_dir(service, &configured).unwrap_err().code,
            Code::PathNotAllowed
        );
        backup_dir(service, &output).unwrap();
    }
    let alias = dir.join("alias");
    assert_eq!(
        add(&pair.services[0], &alias).unwrap_err().code,
        Code::PathNotAllowed
    );
    assert_eq!(
        copy(&pair.services[0], &alias).unwrap_err().code,
        Code::TargetInLibrary
    );
    for round in 0..3 {
        let barrier = Arc::new(Barrier::new(2));
        let (done, results) = mpsc::channel();
        let workers = [round % 2, 1 - round % 2].map(|i| {
            let request = pair.request(i);
            let barrier = barrier.clone();
            let denied = roots[1 - i].join("book");
            let output = output.clone();
            let done = done.clone();
            thread::spawn(move || {
                barrier.wait();
                request.run(|s| {
                    assert_eq!(copy(s, &denied).unwrap_err().code, Code::TargetInLibrary);
                    assert_eq!(
                        backup_dir(s, &denied).unwrap_err().code,
                        Code::PathNotAllowed
                    );
                    assert_eq!(copy(s, &output).unwrap(), page(i as u8 + 10));
                    let backup = s.backup_create(prefs()).unwrap();
                    let extracted = tempdir().unwrap();
                    let manifest =
                        benzi_core::db::backup::prepare(Path::new(&backup.path), extracted.path())
                            .unwrap();
                    assert_eq!(manifest.library_uid.as_ref(), Some(&s.record.library_uid));
                });
                done.send(()).unwrap();
            })
        });
        drop(done);
        for _ in 0..2 {
            results.recv_timeout(LIMIT).unwrap();
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(snapshot(), before);
    }
    assert_eq!(tree(&output).len(), 12);
}

#[test]
fn pending_restore_rejects_wrong_startup_and_unresolved_claims() {
    let tmp = tempdir().unwrap();
    let pair = Pair::open(tmp.path());
    pair.pause();
    let [a, b] = &pair.services;
    let root = tmp.path().join("source");
    fs::create_dir(&root).unwrap();
    let id = RootId(add(a, &root).unwrap().id.0);
    let preview = |s: &Service| {
        let file = s.backup_create(prefs()).unwrap();
        let token = s
            .backup_preview(BackupPath { path: file.path })
            .unwrap()
            .token;
        RestoreBackupArgs {
            token,
            preferences: prefs(),
        }
    };
    assert_eq!(
        b.fixture_legacy_pending(preview(b)).unwrap_err().code,
        Code::Conflict
    );
    assert!(!b.data_dir.join(crate::backup::PENDING).exists());
    let args = preview(a);
    a.remove_root(id, || {}).unwrap();
    let id = RootId(add(b, &root).unwrap().id.0);
    assert_eq!(
        a.fixture_legacy_pending(args.clone()).unwrap_err().code,
        Code::PathNotAllowed
    );
    assert!(!a.data_dir.join(crate::backup::PENDING).exists());
    b.remove_root(id, || {}).unwrap();
    a.fixture_legacy_pending(args).unwrap();
    assert!(a.data_dir.join(crate::backup::PENDING).exists());
    assert_eq!(add(b, &root).unwrap_err().code, Code::Busy);
    assert!(tree(&root).is_empty());
}

#[test]
fn prepare_stop_close_detach_and_changed_generation_cannot_lend_unknown_roots() {
    let tmp = tempdir().unwrap();
    let pair = Pair::open(tmp.path());
    let [a, b] = &pair.services;
    let catalog = &a.catalog;
    let uid = create(catalog);
    let root = tmp.path().join("configured");
    fs::create_dir(&root).unwrap();
    let db = catalog.data.join(MANAGED).join(&uid).join("library.db");
    let alias = root.join("alias");
    fs::hard_link(&db, &alias).unwrap();
    let bytes = fs::read(&alias).unwrap();
    assert_eq!(
        pair.host.open_library(&uid).err().unwrap().code,
        Code::PathNotAllowed
    );
    assert_eq!(add(a, &root).unwrap_err().code, Code::PathNotAllowed);
    assert!(fs::read(&alias).unwrap() == bytes);
    fs::remove_file(alias).unwrap();
    let (record, entries) = catalog.reserve(&uid).unwrap();
    let detach = || catalog.detach(catalog.revision().unwrap(), &uid, true);
    assert_eq!(detach().unwrap_err().code, Code::Busy);
    assert_eq!(add(a, &root).unwrap_err().code, Code::Busy);
    let marker = record
        .directory(&catalog.data)
        .unwrap()
        .join(crate::backup::PENDING);
    fs::write(&marker, b"pending").unwrap();
    assert_eq!(
        catalog.publish(&record, &entries).unwrap_err().code,
        Code::Busy
    );
    catalog.released(&record);
    assert_eq!(add(b, &root).unwrap_err().code, Code::Busy);
    fs::remove_file(marker).unwrap();
    // 使最后一个库仍有一个存活的连接，以真实回收流程停在尚未彻底释放的阶段。
    let held = pair.host.open_library(&uid).unwrap().db.clone();
    wait_for(|| {
        assert!(!pair.host.release_idle(&uid).unwrap());
        matches!(pair.host.open_library(&uid), Err(e) if e.code == Code::Busy)
    });
    assert_eq!(detach().unwrap_err().code, Code::Busy);
    assert_eq!(add(b, &root).unwrap_err().code, Code::Busy);
    drop(held);
    wait_for(|| pair.host.release_idle(&uid).unwrap());
    detach().unwrap();
    // 开库与解除无关库会提高登记修订，但合法的原运行对象仍然可以工作。
    add(a, &root).unwrap();
    assert_eq!(add(b, &root).unwrap_err().code, Code::PathNotAllowed);
    catalog
        .guard()
        .unwrap()
        .restored(
            &a.record.library_uid,
            a.record.data_generation + 1,
            &catalog.data,
        )
        .unwrap();
    assert_eq!(a.backup_create(prefs()).unwrap_err().code, Code::Conflict);
    assert_eq!(add(b, &root).unwrap_err().code, Code::Conflict);
    assert!(tree(&root).is_empty());
}

fn set_copy(service: &Service, enabled: bool) {
    let mut settings = service.settings_get().unwrap();
    settings.library_index_copy = Some(enabled);
    let actual = service.settings_set(settings, false).unwrap();
    assert_eq!(actual.library_index_copy, Some(enabled));
}

fn block_copy(service: &Service, root: &Path, locked: bool) -> mpsc::Sender<()> {
    let temp = root.join(".benzi/index.json.gz.tmp");
    let (entered, blocked) = mpsc::channel();
    let (resume, released) = mpsc::channel();
    let released = std::sync::Mutex::new(Some(released));
    assert!(service
        .copies
        .publish_hook
        .set(Box::new(move |has_gate| {
            // 已写完临时文件，但尚未替换正式副本。只阻塞本次发布。
            if locked == has_gate && temp.is_file() {
                if let Some(wait) = released.lock().unwrap().take() {
                    entered.send(()).unwrap();
                    wait.recv_timeout(LIMIT).unwrap();
                }
            }
        }))
        .is_ok());
    set_copy(service, true);
    blocked.recv_timeout(LIMIT).unwrap();
    resume
}

#[test]
fn index_copy_release_waits_for_publish_or_cancel_before_handoff() {
    for cancel in [false, true] {
        let tmp = tempdir().unwrap();
        let pair = Pair::open(tmp.path());
        pair.pause();
        let [a, b] = &pair.services;
        let root = tmp.path().join("content");
        fs::create_dir(&root).unwrap();
        let source = root.join("source");
        fs::write(&source, b"unchanged").unwrap();
        let id = RootId(add(a, &root).unwrap().id.0);
        let resume = block_copy(a, &root, !cancel);
        let (started, waiting) = mpsc::channel();
        let (inside, deleting) = mpsc::channel();
        let request = pair.request(0);
        let worker = thread::spawn(move || {
            request.run(|s| {
                started.send(()).unwrap();
                s.remove_root(id, || inside.send(()).unwrap())
            })
        });
        waiting.recv_timeout(LIMIT).unwrap();
        assert_eq!(
            deleting.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        assert_eq!(add(b, &root).unwrap_err().code, Code::PathNotAllowed);
        if cancel {
            // 移除已在等待，但关闭设置不能被它阻塞。
            set_copy(a, false);
        }
        resume.send(()).unwrap();
        deleting.recv_timeout(LIMIT).unwrap();
        worker.join().unwrap().unwrap();
        assert!(!root.join(".benzi/index.json.gz.tmp").exists());
        assert_eq!(root.join(".benzi/index.json.gz").is_file(), !cancel);
        let before = tree(&root);
        let claimed = add(b, &root).unwrap();
        assert_eq!(claimed.index_copy.is_some(), !cancel);
        // 旧库仍有删除根产生的脏标记，退出刷盘也不得改写新库目录。
        pair.host.shutdown();
        assert_eq!(tree(&root), before);
        assert_eq!(fs::read(&source).unwrap(), b"unchanged");
    }
}

#[test]
fn index_copy_shutdown_timeout_keeps_ownership_and_cancels_late_rename() {
    let tmp = tempdir().unwrap();
    let pair = Pair::open(tmp.path());
    pair.pause();
    let [a, b] = &pair.services;
    let root = tmp.path().join("content");
    fs::create_dir(&root).unwrap();
    let id = RootId(add(a, &root).unwrap().id.0);
    let resume = block_copy(a, &root, true);
    let temp = root.join(".benzi/index.json.gz.tmp");
    let index = root.join(".benzi/index.json.gz");
    assert_eq!(
        a.remove_root_with_timeout(id, || {}, Duration::from_millis(25))
            .unwrap_err()
            .code,
        Code::Busy
    );
    assert_count(a, 1);
    let request = pair.request(0);
    let (entered, waiting) = mpsc::channel();
    let removal = thread::spawn(move || {
        request.run(|s| {
            entered.send(()).unwrap();
            s.remove_root(id, || {})
        })
    });
    waiting.recv_timeout(LIMIT).unwrap();
    thread::scope(|scope| {
        let (done, stopped) = mpsc::channel();
        let host = &pair.host;
        scope.spawn(move || {
            host.shutdown();
            done.send(()).unwrap();
        });
        let completed = stopped.recv_timeout(Duration::from_secs(10));
        resume.send(()).unwrap();
        completed.unwrap();
    });
    assert_eq!(removal.join().unwrap().unwrap_err().code, Code::Cancelled);
    assert_count(a, 1);
    wait_for(|| !temp.exists());
    assert!(!index.exists());
    let catalog = &a.catalog;
    assert_eq!(
        catalog
            .detach(catalog.revision().unwrap(), &a.record.library_uid, true)
            .unwrap_err()
            .code,
        Code::Busy
    );
    assert_eq!(add(b, &root).unwrap_err().code, Code::Busy);
    assert!(tree(&root.join(".benzi")).is_empty());
}
