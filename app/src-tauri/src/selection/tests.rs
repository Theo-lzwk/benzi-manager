//! 通过进程启动和登记的实际入口建立两个运行对象，不替换工作线程或数据库。
use super::{AppState, Service};
use crate::{
    error::error,
    registry::{Preset, Registry},
    selection::{Context, WindowSelection, MAIN},
};
use benzi_core::{
    config::{AppInfo, InstallMode},
    db::LibraryDb,
    error::ErrorCode,
    volumes::PlatformVolumeProbe,
};
use benzi_ipc::{ErrorCode as Code, IpcError, ServicesState};
use std::{
    fs,
    path::Path,
    sync::{mpsc, Arc},
    thread,
    time::Instant,
};
use tempfile::tempdir;

#[path = "runtime_tests.rs"]
mod runtime;

#[path = "resource_tests.rs"]
mod resources;

fn info(data: &Path) -> AppInfo {
    AppInfo {
        install_mode: InstallMode::Portable,
        version: "test",
        data_dir: data.to_owned(),
        library: None,
        library_readable: false,
    }
}

fn launch(data: &Path) -> AppState {
    AppState::open_for_window(
        info(data),
        |_| {},
        Arc::new(PlatformVolumeProbe),
        Instant::now(),
        |_| {},
        |_, _| {},
    )
}

fn fails<T>(result: Result<T, IpcError>, code: Code) {
    assert_eq!(result.err().unwrap().code, code);
}

fn context(window: &WindowSelection) -> Context {
    window.context(MAIN).unwrap().unwrap()
}

pub(crate) fn pair(root: &Path) -> (AppState, Arc<Service>) {
    let data = root.join("data");
    let content = root.join("content");
    fs::create_dir_all(&content).unwrap();
    drop(LibraryDb::open(&data).unwrap());
    let state = AppState::open_for_window(
        AppInfo {
            library: Some(content),
            library_readable: true,
            ..info(&data)
        },
        |_| {},
        Arc::new(PlatformVolumeProbe),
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
    let second = state.open_library(&uid).unwrap();
    for (service, title) in [(state.service().unwrap(), "A"), (second.clone(), "B")] {
        service.db.write(move |tx| {
            tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,?1,?1,0,0)", [title])?;
            Ok(())
        }).unwrap();
    }
    (state, second)
}

fn title(service: &Service) -> String {
    service
        .db
        .read(|db| Ok(db.query_row("SELECT title FROM works WHERE id=1", [], |r| r.get(0))?))
        .unwrap()
}

fn prepare(window: &WindowSelection, target: &Arc<Service>) -> u64 {
    let id = window
        .begin(MAIN, Some(&context(window)), &target.record.library_uid)
        .unwrap();
    window.finish(MAIN, id, Ok(target.clone())).unwrap();
    id
}

#[test]
fn startup_distinguishes_empty_fault_and_verified_service() {
    let root = tempdir().unwrap();
    let empty = launch(&root.path().join("empty"));
    assert_eq!(empty.desktop().unwrap().context(MAIN).unwrap(), None);
    fails(empty.service(), Code::NotFound);
    let damaged = root.path().join("damaged");
    fs::create_dir(&damaged).unwrap();
    fs::write(damaged.join("registry.json"), b"invalid").unwrap();
    let fault = launch(&damaged);
    let failure = fault.service().err().unwrap().code;
    fails(fault.desktop(), failure);
    assert_eq!(fault.services_status().state, ServicesState::Failed);

    let data = root.path().join("original");
    drop(LibraryDb::open(&data).unwrap());
    let state = launch(&data);
    let service = state.service().unwrap();
    let window = state.desktop().unwrap();
    let current = context(window);
    assert_eq!(current.library_uid, service.record.library_uid);
    assert_eq!(current.data_generation, service.record.data_generation);
    let request = window.request(MAIN, &current, false).unwrap();
    assert!(Arc::ptr_eq(request.service(), &service));
    state.start_for_window("other");
    fails(state.desktop(), Code::Conflict);
    fails(state.service(), Code::Conflict);
    assert!(service.services.get().is_none());
    state.shutdown();
}

#[test]
fn windows_do_not_accept_foreign_contexts_tickets_or_wrong_target() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let a = state.service().unwrap();
    let window = state.desktop().unwrap();
    let current = context(window);
    let other = WindowSelection::initial("other", &state, &a.record.library_uid).unwrap();
    let other_current = other.context("other").unwrap().unwrap();
    assert_ne!(current.selection_epoch, other_current.selection_epoch);
    fails(other.request("other", &current, true), Code::Conflict);
    fails(window.request("other", &current, false), Code::Conflict);
    for stale in [
        Context {
            library_uid: b.record.library_uid.clone(),
            ..current.clone()
        },
        Context {
            data_generation: current.data_generation + 1,
            ..current.clone()
        },
        other_current.clone(),
    ] {
        fails(window.request(MAIN, &stale, true), Code::Conflict);
        fails(
            window.begin(MAIN, Some(&stale), &b.record.library_uid),
            Code::Conflict,
        );
    }
    let uid = &b.record.library_uid;
    let first = window.begin(MAIN, Some(&current), uid).unwrap();
    let second = other.begin("other", Some(&other_current), uid).unwrap();
    fails(window.finish("other", first, Ok(b.clone())), Code::Conflict);
    fails(window.finish(MAIN, second, Ok(b.clone())), Code::Conflict);
    fails(window.cancel(MAIN, second), Code::Conflict);
    fails(window.finish(MAIN, first, Ok(a.clone())), Code::Conflict);
    fails(window.finish(MAIN, first, Ok(b.clone())), Code::Conflict);
    other.finish("other", second, Ok(b.clone())).unwrap();
    fails(other.commit(MAIN, second), Code::Conflict);
    fails(other.commit("other", first), Code::Conflict);
    assert_eq!(other.commit("other", second).unwrap().library_uid, *uid);
    let reopened = WindowSelection::initial(MAIN, &state, &a.record.library_uid).unwrap();
    fails(reopened.request(MAIN, &current, false), Code::Conflict);
    assert_eq!(context(window), current);
}

#[test]
fn latest_valid_intent_wins_and_failures_cannot_be_replayed() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let a = context(window);
    let begin = || window.begin(MAIN, Some(&a), &b.record.library_uid).unwrap();
    let cancelled = begin();
    window.cancel(MAIN, cancelled).unwrap();
    fails(
        window.finish(MAIN, cancelled, Ok(b.clone())),
        Code::Conflict,
    );
    let failed = begin();
    fails(
        window.finish(MAIN, failed, Err(error(ErrorCode::LibraryOffline))),
        Code::LibraryOffline,
    );
    fails(window.finish(MAIN, failed, Ok(b.clone())), Code::Conflict);
    fails(window.commit(MAIN, failed), Code::Conflict);
    drop(window.request(MAIN, &a, true).unwrap());

    let baseline = Arc::strong_count(&b);
    let ready = prepare(window, &b);
    assert_eq!(Arc::strong_count(&b), baseline + 1);
    window.cancel(MAIN, ready).unwrap();
    assert_eq!(Arc::strong_count(&b), baseline);
    fails(window.commit(MAIN, ready), Code::Conflict);
    let late = begin();
    let older = prepare(window, &b);
    let latest = begin();
    assert_eq!(Arc::strong_count(&b), baseline);
    fails(window.begin(MAIN, Some(&a), "unknown"), Code::NotFound);
    fails(
        window.begin(MAIN, None, &b.record.library_uid),
        Code::Conflict,
    );
    fails(window.commit(MAIN, latest), Code::Conflict);
    fails(window.commit(MAIN, older), Code::Conflict);
    fails(window.cancel(MAIN, late), Code::Conflict);
    window.finish(MAIN, latest, Ok(b.clone())).unwrap();
    fails(window.finish(MAIN, late, Ok(b.clone())), Code::Conflict);
    fails(
        window.finish(MAIN, latest, Err(error(ErrorCode::Io))),
        Code::Conflict,
    );
    assert_eq!(context(window), a);
    let selected = window.commit(MAIN, latest).unwrap();
    fails(window.commit(MAIN, latest), Code::Conflict);
    fails(window.cancel(MAIN, latest), Code::Conflict);
    assert_eq!(context(window), selected);
}

#[test]
fn stopped_target_cannot_be_selected_or_reused() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let a = context(window);
    let id = prepare(window, &b);
    b.shutdown();
    fails(window.commit(MAIN, id), Code::Conflict);
    let retry = window.begin(MAIN, Some(&a), &b.record.library_uid).unwrap();
    fails(window.finish(MAIN, retry, Ok(b)), Code::Conflict);
    drop(window.request(MAIN, &a, true).unwrap());
    assert_eq!(context(window), a);
}

#[test]
fn changed_target_generation_invalidates_preparation_and_releases_write_gate() {
    let root = tempdir().unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let a = context(window);
    let id = prepare(window, &b);
    let uid = &b.record.library_uid;
    b.catalog
        .guard()
        .unwrap()
        .restored(uid, b.record.data_generation + 1, &b.catalog.data)
        .unwrap();
    fails(window.commit(MAIN, id), Code::Conflict);
    fails(window.commit(MAIN, id), Code::Conflict);
    let retry = window.begin(MAIN, Some(&a), uid).unwrap();
    fails(window.finish(MAIN, retry, Ok(b)), Code::Conflict);
    assert_eq!(context(window), a);
    drop(window.request(MAIN, &a, true).unwrap());
}

#[test]
fn removed_or_replaced_source_rejects_old_reads_writes_and_ready_tickets() {
    for removed in [false, true] {
        let root = tempdir().unwrap();
        let (state, b) = pair(root.path());
        let window = state.desktop().unwrap();
        let old = context(window);
        let id = prepare(window, &b);
        let worker = WindowSelection::initial("other", &state, &old.library_uid).unwrap();
        let other = worker.context("other").unwrap().unwrap();
        // 053 拒绝解除正在使用的库。模拟后续管理流程已发布新登记，B 保持不变。
        {
            let mut index = b.catalog.guard().unwrap();
            if removed {
                *index = Registry::initial(Some(b.record.clone()));
                index.save(&b.catalog.data).unwrap();
            } else {
                index
                    .restored(&old.library_uid, old.data_generation + 1, &b.catalog.data)
                    .unwrap();
            }
        }
        fails(window.commit(MAIN, id), Code::Conflict);
        fails(window.commit(MAIN, id), Code::Conflict);
        fails(worker.request("other", &other, true), Code::Conflict);
        fails(worker.request("other", &other, false), Code::Conflict);
        fails(window.request(MAIN, &old, false), Code::Conflict);
        fails(
            window.begin(MAIN, Some(&old), &b.record.library_uid),
            Code::Conflict,
        );
        assert!(window.context(MAIN).unwrap().is_none());
        assert_eq!(title(&b), "B");
    }
}

#[test]
fn writes_finish_on_the_original_service_before_switch_and_old_reads_stay_pinned() {
    let root = tempdir().unwrap();
    let content = root.path().join("content");
    fs::create_dir(&content).unwrap();
    let source = content.join("synthetic.bin");
    fs::write(&source, b"synthetic").unwrap();
    let (state, b) = pair(root.path());
    let window = state.desktop().unwrap();
    let a = state.service().unwrap();
    let old = context(window);
    let read = window.request(MAIN, &old, false).unwrap();
    let write = window.request(MAIN, &old, true).unwrap();
    let another = window.request(MAIN, &old, true).unwrap();
    let (send, receive) = mpsc::channel();
    let worker = thread::spawn(move || {
        receive.recv().unwrap();
        write
            .service()
            .db
            .write(|tx| {
                tx.execute("UPDATE works SET title='saved' WHERE id=1", [])?;
                Ok(())
            })
            .unwrap();
    });
    let id = prepare(window, &b);
    fails(window.request(MAIN, &old, true), Code::Busy);
    fails(window.commit(MAIN, id), Code::Busy);
    drop(another);
    fails(window.commit(MAIN, id), Code::Busy);
    assert_eq!(context(window), old);
    send.send(()).unwrap();
    worker.join().unwrap();
    let selected = window.commit(MAIN, id).unwrap();
    assert_eq!(title(read.service()), "saved");
    assert_eq!(
        title(window.request(MAIN, &selected, false).unwrap().service()),
        "B"
    );
    assert!(Arc::ptr_eq(&state.service().unwrap(), &a));
    fails(window.request(MAIN, &old, true), Code::Conflict);
    let back = window.commit(MAIN, prepare(window, &a)).unwrap();
    assert_eq!(back.library_uid, old.library_uid);
    assert_eq!(back.data_generation, old.data_generation);
    assert_ne!(back.selection_epoch, old.selection_epoch);
    fails(window.request(MAIN, &old, false), Code::Conflict);
    fails(
        window.begin(MAIN, Some(&old), &b.record.library_uid),
        Code::Conflict,
    );
    assert_eq!(
        title(window.request(MAIN, &back, false).unwrap().service()),
        "saved"
    );
    assert_eq!(fs::read_dir(content).unwrap().count(), 1);
    assert_eq!(fs::read(source).unwrap(), b"synthetic");
}
