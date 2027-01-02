//! 只替换卷查询，在真实冷开、监控和任务调度流程中制造可控竞争。
use super::*;
use benzi_core::volumes::VolumeProbe;
use benzi_platform::{MountedVolumes, PlatformError, VolumeInfo};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Barrier, Mutex,
    },
    time::Duration,
};
use tauri::webview::PageLoadEvent::{Finished, Started};

const LIMIT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Probe {
    starts: AtomicUsize,
    next: Mutex<Option<ProbeAction>>,
}

enum ProbeAction {
    Fail,
    Block(mpsc::Sender<()>, mpsc::Receiver<()>),
}

impl VolumeProbe for Probe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        if thread::current().name() == Some("benzi-supervisor") {
            self.starts.fetch_add(1, Ordering::Relaxed);
            let action = self.next.lock().unwrap().take();
            match action {
                Some(ProbeAction::Fail) => return Err(PlatformError::PermissionDenied),
                Some(ProbeAction::Block(entered, resume)) => {
                    entered.send(()).unwrap();
                    resume.recv_timeout(LIMIT).unwrap();
                }
                None => {}
            }
        }
        Ok(MountedVolumes::default())
    }

    fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
        Err(PlatformError::NotFound)
    }
}

fn fixture(root: &Path) -> (AppState, String, Arc<Probe>) {
    let data = root.join("data");
    drop(LibraryDb::open(&data).unwrap());
    let probe = Arc::new(Probe::default());
    let state = AppState::open_for_window(
        info(&data),
        |_| {},
        probe.clone(),
        Instant::now(),
        |_| {},
        |_, _| {},
    );
    let catalog = state.catalog.as_ref().unwrap();
    let uid = catalog
        .create(
            catalog.revision().unwrap(),
            "合成".into(),
            Preset::Manga,
            "book".into(),
            None,
        )
        .unwrap();
    (state, uid, probe)
}

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !ready() {
        assert!(Instant::now() < deadline, "等待宿主释放超时");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn concurrent_open_and_reopen_share_one_monitor_and_preserve_rows() {
    let root = tempdir().unwrap();
    let (state, uid, probe) = fixture(root.path());
    let start = Barrier::new(8);
    let timing = Instant::now();
    let services = thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    state.open_library(&uid).unwrap()
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    let cold = timing.elapsed();
    let b = &services[0];
    assert_eq!(probe.starts.load(Ordering::Acquire), 1);
    for s in &services {
        assert!(Arc::ptr_eq(b, s));
        assert!(Arc::ptr_eq(&b.monitor().unwrap(), &s.monitor().unwrap()));
        assert!(Arc::ptr_eq(
            &b.scheduler().unwrap(),
            &s.scheduler().unwrap()
        ));
    }
    let hot = Instant::now();
    for _ in 0..10 {
        assert!(Arc::ptr_eq(b, &state.open_library(&uid).unwrap()));
    }
    let hot = hot.elapsed();
    b.db.write(|tx| {
        tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'kept','kept',0,0)", [])?;
        Ok(())
    }).unwrap();
    let generation = b.record.data_generation;
    let monitor = Arc::downgrade(&b.monitor().unwrap());
    assert!(!state.release_idle(&uid).unwrap());
    drop(services);
    let stop = Instant::now();
    until(|| state.release_idle(&uid).unwrap());
    let stop = stop.elapsed();
    assert!(monitor.upgrade().is_none());
    let reopen = Instant::now();
    let reopened = state.open_library(&uid).unwrap();
    eprintln!(
        "双库 8 个并发冷开 {cold:?}，10 次热开 {hot:?}，回收 {stop:?}，重开 {:?}",
        reopen.elapsed()
    );
    assert_eq!(reopened.record.library_uid, uid);
    assert_eq!(reopened.record.data_generation, generation);
    assert_eq!(title(&reopened), "kept");
    assert_eq!(probe.starts.load(Ordering::Acquire), 2);
    state.shutdown();
    assert!(reopened.is_stopping());
}

#[test]
fn failed_monitor_retries_and_cancelled_window_cannot_publish_late() {
    let root = tempdir().unwrap();
    let (state, uid, probe) = fixture(root.path());
    let window = state.desktop().unwrap();
    let old = context(window);
    let catalog = state.catalog.as_ref().unwrap();
    let begin = || window.begin(MAIN, Some(&old), &uid).unwrap();
    *probe.next.lock().unwrap() = Some(ProbeAction::Fail);
    let failed = begin();
    fails(window.prepare(MAIN, failed, &state), Code::PermissionDenied);
    fails(window.commit(MAIN, failed), Code::Conflict);
    assert_eq!(context(window), old);
    drop(window.request(MAIN, &old, true).unwrap());
    let (started, entered) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    *probe.next.lock().unwrap() = Some(ProbeAction::Block(started, wait));
    let cancelled = begin();
    thread::scope(|scope| {
        let preparing = scope.spawn(|| window.prepare(MAIN, cancelled, &state));
        entered.recv_timeout(LIMIT).unwrap();
        window.cancel(MAIN, cancelled).unwrap();
        assert!(!state.release_idle(&uid).unwrap());
        fails(
            catalog.detach(catalog.revision().unwrap(), &uid, true),
            Code::Busy,
        );
        drop(window.request(MAIN, &old, true).unwrap());
        let latest = begin();
        resume.send(()).unwrap();
        fails(preparing.join().unwrap(), Code::Conflict);
        assert_eq!(context(window), old);
        window.prepare(MAIN, latest, &state).unwrap();
        assert!(!state.release_idle(&uid).unwrap());
        assert_eq!(window.commit(MAIN, latest).unwrap().library_uid, uid);
    });
    assert_eq!(probe.starts.load(Ordering::Acquire), 2);
    assert_eq!(state.service().unwrap().record.library_uid, old.library_uid);
    state.shutdown();
}

#[test]
fn pending_restore_and_wrong_generation_reject_cold_and_prepared_selection() {
    let root = tempdir().unwrap();
    let (state, uid, probe) = fixture(root.path());
    let catalog = state.catalog.as_ref().unwrap();
    let record = catalog.guard().unwrap().find(&uid).unwrap().clone();
    let dir = record.directory(&catalog.data).unwrap();
    let window = state.desktop().unwrap();
    let old = context(window);
    let begin = || window.begin(MAIN, Some(&old), &uid).unwrap();
    for marker in [crate::backup::PENDING, crate::libraries::JOURNAL] {
        let path = dir.join(marker);
        fs::write(&path, b"synthetic").unwrap();
        fails(window.prepare(MAIN, begin(), &state), Code::Busy);
        assert_eq!(fs::read(&path).unwrap(), b"synthetic");
        fs::remove_file(path).unwrap();
    }
    let set_generation = |generation| {
        crate::libraries::set_generation(&LibraryDb::open(&dir).unwrap(), generation).unwrap();
    };
    set_generation(2);
    fails(window.prepare(MAIN, begin(), &state), Code::Database);
    assert_eq!(probe.starts.load(Ordering::Acquire), 0);
    set_generation(1);
    let ready = begin();
    window.prepare(MAIN, ready, &state).unwrap();
    let marker = dir.join(crate::backup::PENDING);
    fs::write(&marker, b"synthetic").unwrap();
    fails(state.open_library(&uid), Code::Busy);
    fails(window.commit(MAIN, ready), Code::Busy);
    assert_eq!(context(window), old);
    drop(window.request(MAIN, &old, true).unwrap());
    fs::remove_file(marker).unwrap();
    fails(window.commit(MAIN, ready), Code::Conflict);
    assert_eq!(state.open_library(&uid).unwrap().record, record);
    state.shutdown();
}

// 在真实 SQLite 事务的 UPDATE 之后、COMMIT 之前卡住。外层异步任务已取消，
// 阻塞线程仍持有 Request，直至数据库回传提交结果并执行完后续操作。
struct BlockedWrite {
    resume: mpsc::Sender<()>,
    committed: mpsc::Receiver<()>,
    finish: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
}

impl BlockedWrite {
    fn start(request: crate::selection::Request) -> Self {
        let (entered, wait) = mpsc::channel();
        let (resume, start) = mpsc::channel();
        let (saved, committed) = mpsc::channel();
        let (finish, leave) = mpsc::channel();
        let (exited, done) = mpsc::channel();
        let outer = tauri::async_runtime::spawn(async move {
            tauri::async_runtime::spawn_blocking(move || {
                request.run(|service| {
                    service
                        .db
                        .write(move |tx| {
                            assert_eq!(
                                tx.execute("UPDATE works SET title='saved' WHERE id=1", [])?,
                                1
                            );
                            entered.send(()).unwrap();
                            start.recv_timeout(LIMIT).unwrap();
                            Ok(())
                        })
                        .unwrap();
                    saved.send(()).unwrap();
                    leave.recv_timeout(LIMIT).unwrap();
                });
                exited.send(()).unwrap();
            })
            .await
            .unwrap();
        });
        wait.recv_timeout(LIMIT).unwrap();
        outer.abort();
        assert!(tauri::async_runtime::block_on(outer).is_err());
        Self {
            resume,
            committed,
            finish,
            done,
        }
    }

    fn commit(&self) {
        self.resume.send(()).unwrap();
        self.committed.recv_timeout(LIMIT).unwrap();
    }

    fn exit(self) {
        self.finish.send(()).unwrap();
        self.done.recv_timeout(LIMIT).unwrap();
    }
}

#[test]
fn cancelling_async_wait_never_publishes_while_blocking_worker_is_active() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let a = context(window);
    let uid = b.record.library_uid.clone();
    let id = window.begin(MAIN, Some(&a), &uid).unwrap();
    window.prepare(MAIN, id, &state).unwrap();
    let selected = window.commit(MAIN, id).unwrap();
    let write = BlockedWrite::start(window.request(MAIN, &selected, true).unwrap());
    let back = window.begin(MAIN, Some(&selected), &a.library_uid).unwrap();
    window.prepare(MAIN, back, &state).unwrap();
    fails(window.commit(MAIN, back), Code::Busy);
    assert_eq!(title(&b), "B");
    write.commit();
    assert_eq!(title(&b), "saved");
    fails(window.commit(MAIN, back), Code::Busy);
    let read = window.request(MAIN, &selected, false).unwrap();
    drop(b);
    write.exit();
    let returned = window.commit(MAIN, back).unwrap();
    assert_ne!(a.selection_epoch, returned.selection_epoch);
    assert_eq!(title(&state.service().unwrap()), "A");
    assert_eq!(title(read.service()), "saved");
    assert!(!state.release_idle(&uid).unwrap());
    drop(read);
    until(|| state.release_idle(&uid).unwrap());
    assert_eq!(title(&state.open_library(&uid).unwrap()), "saved");
    state.shutdown();
}

/// 复用已登录的真实回环监听。B 的事务仍持写连接，A 先停收请求但不撤掉根快照。
pub(super) fn shutdown_during_managed_write(
    state: &AppState,
    port: u16,
    disconnected: impl FnOnce(),
) {
    use benzi_ipc::{RemoteBindMode, RemoteSettingsArgs};
    let desktop = state.desktop().unwrap();
    let b = desktop.request(MAIN, &context(desktop), true).unwrap();
    let managed = b.service().clone();
    let a = state.legacy_service().unwrap();
    assert_ne!(a.record.library_uid, managed.record.library_uid);
    let settings = {
        let other = WindowSelection::initial("other", state, &a.record.library_uid).unwrap();
        let old = other.context("other").unwrap().unwrap();
        other.request("other", &old, true).unwrap()
    };
    let writing = BlockedWrite::start(b);
    thread::scope(|scope| {
        let stopping = scope.spawn(|| state.shutdown());
        until(|| a.is_stopping() && !a.remote.manager.lock().unwrap().running());
        disconnected();
        settings.run(|service| {
            service.remote.start();
            fails(
                service.remote_settings_set(RemoteSettingsArgs {
                    enabled: true,
                    bind_mode: RemoteBindMode::Loopback,
                    port,
                    external_url: None,
                    trust_proxy: false,
                    server_name: "合成".into(),
                    guest_enabled: None,
                    guest_password: None,
                    new_password: None,
                    revoke_sessions_on_password_change: false,
                }),
                Code::Cancelled,
            );
            assert!(!service.remote.manager.lock().unwrap().running());
        });
        assert!(!stopping.is_finished());
        {
            let index = managed.catalog.guard().unwrap();
            index.running(&a.record).unwrap();
            index.protected_roots(&managed.record).unwrap();
        }
        writing.commit();
        assert!(!stopping.is_finished());
        writing.exit();
        stopping.join().unwrap();
    });
    assert_eq!(title(&managed), "saved");
}

#[test]
fn closing_two_windows_does_not_drain_their_writes_or_detach_the_library() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let uid = b.record.library_uid.clone();
    let catalog = b.catalog.clone();
    let revision = catalog.revision().unwrap();
    let w1 = WindowSelection::initial("first", &state, &uid).unwrap();
    let w2 = WindowSelection::initial("second", &state, &uid).unwrap();
    let first = w1
        .request("first", &w1.context("first").unwrap().unwrap(), true)
        .unwrap();
    let second = w2
        .request("second", &w2.context("second").unwrap().unwrap(), true)
        .unwrap();
    drop((b, w1, w2));
    let write = BlockedWrite::start(first);
    assert!(!state.release_idle(&uid).unwrap());
    fails(catalog.detach(revision, &uid, true), Code::Busy);
    thread::scope(|scope| {
        let stopped = scope.spawn(|| state.shutdown());
        until(|| second.service().is_stopping());
        fails(state.open_library(&uid), Code::Cancelled);
        assert!(!stopped.is_finished());
        write.commit();
        assert!(!stopped.is_finished());
        write.exit();
        assert!(!stopped.is_finished());
        // 已受理的最后一个窗口仍可核验归属并保存，不能先撤下这份根快照。
        second.run(|s| {
            catalog.guard().unwrap().running(&s.record).unwrap();
            assert_eq!(title(s), "saved");
            s.db.write(|tx| {
                tx.execute("UPDATE works SET title='both' WHERE id=1", [])?;
                Ok(())
            })
            .unwrap();
        });
        stopped.join().unwrap();
    });
    drop(catalog);
    drop(state);
    let reopened = launch(&root.path().join("data"));
    assert_eq!(title(&reopened.open_library(&uid).unwrap()), "both");
    assert_eq!(title(&reopened.service().unwrap()), "A");
    reopened.shutdown();
}

#[test]
fn queue_and_outstanding_db_reference_delay_reuse_and_detachment() {
    let root = tempdir().unwrap();
    let (state, uid, _) = fixture(root.path());
    let catalog = state.catalog.as_ref().unwrap();
    let b = state.open_library(&uid).unwrap();
    let scheduler = b.scheduler().unwrap();
    scheduler.set_paused(true);
    let id = scheduler.enqueue(crate::jobs::gc_job()).unwrap();
    let db = b.db.clone();
    let old = Arc::downgrade(&b);
    drop((b, scheduler));
    assert!(!state.release_idle(&uid).unwrap());
    let live = state.open_library(&uid).unwrap();
    assert!(Arc::ptr_eq(&old.upgrade().unwrap(), &live));
    assert!(live.scheduler().unwrap().cancel_id(id).unwrap());
    drop(live);
    until(|| {
        assert!(!state.release_idle(&uid).unwrap());
        old.upgrade().is_none()
    });
    fails(state.open_library(&uid), Code::Busy);
    let revision = catalog.revision().unwrap();
    fails(catalog.detach(revision, &uid, true), Code::Busy);
    drop(db);
    until(|| state.release_idle(&uid).unwrap());
    catalog.detach(revision, &uid, true).unwrap();
    fails(state.open_library(&uid), Code::NotFound);
    state.shutdown();
}

#[test]
fn reload_during_open_unblocks_startup_and_late_completion_cannot_replace_new_ticket() {
    let root = tempdir().unwrap();
    let (host, uid, probe) = fixture(root.path());
    let window = host.desktop().unwrap();
    let old = context(window);
    let writing = window.request(MAIN, &old, true).unwrap();
    let first = window.begin(MAIN, Some(&old), &uid).unwrap();
    let (started, entered) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    *probe.next.lock().unwrap() = Some(ProbeAction::Block(started, wait));
    thread::scope(|scope| {
        let opening = scope.spawn(|| window.prepare(MAIN, first, &host));
        entered.recv_timeout(LIMIT).unwrap();
        fails(window.request(MAIN, &old, true), Code::Busy);
        host.page_load(MAIN, Started);
        let next = context(window);
        assert_eq!(next.library_uid, old.library_uid);
        assert_eq!(next.data_generation, old.data_generation);
        assert_ne!(next.selection_epoch, old.selection_epoch);
        fails(window.request(MAIN, &old, false), Code::Conflict);
        let startup = window
            .request(MAIN, &next, true)
            .unwrap()
            .run(|s| s.backup_startup())
            .unwrap();
        assert!(!startup.failed);
        let latest = window.begin(MAIN, Some(&next), &uid).unwrap();
        fails(window.begin(MAIN, Some(&old), &uid), Code::Conflict);
        resume.send(()).unwrap();
        fails(opening.join().unwrap(), Code::Conflict);
        window.prepare(MAIN, latest, &host).unwrap();
        host.page_load(MAIN, Finished);
        fails(window.commit(MAIN, first), Code::Conflict);
        fails(window.cancel(MAIN, first), Code::Conflict);
        fails(window.commit(MAIN, latest), Code::Busy);
        drop(writing);
        let committed = window.commit(MAIN, latest).unwrap();
        host.page_load(MAIN, Started);
        let loaded = context(window);
        assert_eq!(loaded.library_uid, uid);
        assert_ne!(committed.selection_epoch, loaded.selection_epoch);
        fails(window.request(MAIN, &committed, true), Code::Conflict);
        drop(window.request(MAIN, &loaded, true).unwrap());
    });
    host.shutdown();
}

#[test]
fn only_main_document_start_retires_a_ready_selection() {
    let root = tempdir().unwrap();
    let (host, uid, _) = fixture(root.path());
    let window = host.desktop().unwrap();
    let old = context(window);
    let revision = host.catalog.as_ref().unwrap().revision().unwrap();
    let ticket = window.begin(MAIN, Some(&old), &uid).unwrap();
    window.prepare(MAIN, ticket, &host).unwrap();
    host.page_load("other", Started);
    host.page_load(MAIN, Finished);
    let entry = crate::management::bootstrap(&host, MAIN);
    assert_eq!(entry.context, Some((&old).into()));
    fails(window.request(MAIN, &old, true), Code::Busy);
    assert!(!host.release_idle(&uid).unwrap());
    host.page_load(MAIN, Started);
    let loaded = context(window);
    assert_eq!(loaded.library_uid, old.library_uid);
    assert_ne!(loaded.selection_epoch, old.selection_epoch);
    fails(window.commit(MAIN, ticket), Code::Conflict);
    drop(window.request(MAIN, &loaded, true).unwrap());
    until(|| host.release_idle(&uid).unwrap());
    assert_eq!(host.catalog.as_ref().unwrap().revision().unwrap(), revision);
    host.shutdown();
}

#[test]
fn first_managed_library_is_selectable_without_inventing_an_old_service() {
    let root = tempdir().unwrap();
    let state = launch(&root.path().join("empty"));
    let catalog = state.catalog.as_ref().unwrap();
    let uid = catalog
        .create(
            catalog.revision().unwrap(),
            "新库".into(),
            Preset::Ebook,
            "book".into(),
            None,
        )
        .unwrap();
    let window = state.desktop().unwrap();
    assert!(window.context(MAIN).unwrap().is_none());
    let old = window.begin(MAIN, None, &uid).unwrap();
    window.prepare(MAIN, old, &state).unwrap();
    state.page_load(MAIN, Started);
    assert_eq!(window.context(MAIN).unwrap(), None);
    let id = window.begin(MAIN, None, &uid).unwrap();
    fails(window.commit(MAIN, old), Code::Conflict);
    fails(window.cancel(MAIN, old), Code::Conflict);
    window.prepare(MAIN, id, &state).unwrap();
    let selected = window.commit(MAIN, id).unwrap();
    let request = window.request(MAIN, &selected, false).unwrap();
    assert_eq!(request.service().record.library_uid, uid);
    assert_eq!(request.service().record.data_generation, 1);
    assert_eq!(
        request.service().services.get().unwrap().state,
        ServicesState::Ready
    );
    fails(state.service(), Code::NotFound);
    state.shutdown();
    assert!(request.service().is_stopping());
}

#[test]
fn second_library_cannot_start_legacy_remote_or_share_startup_caches() {
    use benzi_core::db::repo::remote;
    let root = tempdir().unwrap();
    let (state, uid, _) = fixture(root.path());
    let catalog = state.catalog.as_ref().unwrap();
    let dir = catalog
        .guard()
        .unwrap()
        .find(&uid)
        .unwrap()
        .directory(&catalog.data)
        .unwrap();
    // 即使另一库已有开启配置，本阶段也不能创建第二个监听、补发 PIN 或发布全局事件。
    LibraryDb::open(dir)
        .unwrap()
        .write(|tx| {
            remote::set(
                tx,
                remote::Config {
                    enabled: true,
                    bind_mode: "loopback".into(),
                    ..Default::default()
                },
                0,
            )
        })
        .unwrap();
    state.start();
    until(|| state.services_status().state == ServicesState::Ready);
    let a = state.service().unwrap();
    let b = state.open_library(&uid).unwrap();
    let window = state.desktop().unwrap();
    let old = context(window);
    let id = window.begin(MAIN, Some(&old), &uid).unwrap();
    window.prepare(MAIN, id, &state).unwrap();
    assert_eq!(window.commit(MAIN, id).unwrap().library_uid, uid);
    assert!(!b.remote_status().unwrap().enabled);
    let status = b.db.read(remote::get).unwrap();
    assert!(status.enabled && status.password_hash.is_none());
    assert!(!b.remote.manager.lock().unwrap().running());
    assert!(Arc::ptr_eq(&state.service().unwrap(), &a));
    assert!(!Arc::ptr_eq(&a.thumbs, &b.thumbs));
    assert!(!Arc::ptr_eq(&a.catalogs, &b.catalogs));
    assert!(!Arc::ptr_eq(
        &a.scheduler().unwrap(),
        &b.scheduler().unwrap()
    ));
    assert!(!Arc::ptr_eq(&a.monitor().unwrap(), &b.monitor().unwrap()));
    assert!(!state.release_idle(&old.library_uid).unwrap());
    state.shutdown();
    assert!(a.is_stopping() && b.is_stopping());
    fails(state.service(), Code::Cancelled);
}

#[test]
fn concurrent_window_requests_check_one_revision_per_operation() {
    let root = tempdir().unwrap();
    let (state, uid, _) = fixture(root.path());
    let main = state.desktop().unwrap();
    let other = WindowSelection::initial("other", &state, &uid).unwrap();
    let catalog = state.catalog.as_ref().unwrap();
    let start = Barrier::new(2);
    let (reads, waited) = catalog.guard_stats();
    let at = Instant::now();
    let exercise = |window: &WindowSelection, label: &str| {
        start.wait();
        for n in 0..64 {
            let ctx = window.context(label).unwrap().unwrap();
            window.request(label, &ctx, n % 2 == 0).unwrap().run(|s| {
                assert_eq!(ctx.library_uid, s.record.library_uid);
            });
        }
    };
    thread::scope(|scope| {
        let b = scope.spawn(|| exercise(&other, "other"));
        exercise(main, MAIN);
        b.join().unwrap();
    });
    let (total, nanos) = catalog.guard_stats();
    let reads = total - reads;
    assert_eq!(reads, 2 * 64 * 2);
    eprintln!(
        "两窗口 128 次读取上下文及 128 次请求，登记核验 {reads} 次，总耗时 {:?}，累计等锁 {:?}",
        at.elapsed(),
        Duration::from_nanos(nanos - waited)
    );
    state.shutdown();
}

#[test]
fn shutdown_rejects_new_requests_and_publication_before_blocked_prepare_finishes() {
    let root = tempdir().unwrap();
    let (state, uid, probe) = fixture(root.path());
    let main = state.desktop().unwrap();
    let a = context(main);
    let accepted = main.request(MAIN, &a, true).unwrap();
    let slow = WindowSelection::initial("slow", &state, &a.library_uid).unwrap();
    let waiting = WindowSelection::initial("ready", &state, &a.library_uid).unwrap();
    let empty = WindowSelection::empty(
        "empty",
        state.catalog.as_ref().unwrap().clone(),
        state.shutdown_signal(),
    );
    let id = waiting
        .begin(
            "ready",
            waiting.context("ready").unwrap().as_ref(),
            &a.library_uid,
        )
        .unwrap();
    waiting.prepare("ready", id, &state).unwrap();
    let pending = slow
        .begin("slow", slow.context("slow").unwrap().as_ref(), &uid)
        .unwrap();
    let (started, entered) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    *probe.next.lock().unwrap() = Some(ProbeAction::Block(started, wait));
    thread::scope(|scope| {
        let opening = scope.spawn(|| slow.prepare("slow", pending, &state));
        entered.recv_timeout(LIMIT).unwrap();
        let stopping = scope.spawn(|| state.shutdown());
        until(|| accepted.service().is_stopping());
        assert!(!stopping.is_finished() && !opening.is_finished());
        fails(main.request(MAIN, &a, false), Code::Cancelled);
        fails(main.request(MAIN, &a, true), Code::Cancelled);
        fails(main.begin(MAIN, Some(&a), &uid), Code::Cancelled);
        fails(empty.begin("empty", None, &uid), Code::Cancelled);
        fails(waiting.commit("ready", id), Code::Cancelled);
        fails(state.service(), Code::Cancelled);
        fails(state.open_library(&uid), Code::Cancelled);
        resume.send(()).unwrap();
        fails(opening.join().unwrap(), Code::Cancelled);
        assert!(!stopping.is_finished());
        accepted.run(|service| {
            service.catalog.guard().unwrap().protected_roots(&service.record).unwrap();
            service.db.write(|tx| {
                tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'ok','ok',0,0)", [])?;
                Ok(())
            }).unwrap();
        });
        stopping.join().unwrap();
    });
}

#[test]
fn detach_waits_for_cancelled_worker_and_invalidates_its_source_and_target() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let old = context(window);
    let write = BlockedWrite::start(window.request(MAIN, &old, true).unwrap());
    let pending = prepare(window, &b);
    let uid = &old.library_uid;
    let index = state.catalog.as_ref().unwrap();
    let revision = index.revision().unwrap();
    thread::scope(|scope| {
        let remove = scope.spawn(|| state.detach_library(MAIN, Some(&old), revision, uid));
        until(|| window.context(MAIN).is_ok_and(|c| c.is_none()));
        assert!(index.data.join(crate::remote::REVOKING).exists());
        fails(window.request(MAIN, &old, false), Code::Conflict);
        fails(window.commit(MAIN, pending), Code::Conflict);
        assert!(!remove.is_finished());
        write.commit();
        assert!(!remove.is_finished());
        write.exit();
        remove.join().unwrap().unwrap();
    });
    assert!(!index.data.join(crate::remote::REVOKING).exists());
    assert!(index.guard().unwrap().find(uid).is_none());
    let entry = crate::management::bootstrap(&state, MAIN);
    assert!(entry.context.is_none() && entry.fault.is_none());
    let db = LibraryDb::open(&index.data).unwrap();
    let title = db
        .read(|c| {
            Ok(c.query_row("SELECT title FROM works WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })?)
        })
        .unwrap();
    assert_eq!(title, "saved");
    state.shutdown();
}
