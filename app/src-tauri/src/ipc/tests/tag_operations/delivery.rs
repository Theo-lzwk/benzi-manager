//! 经真实 IPC 检查批量阈值、计数和提交后原文档通知的边界。
use super::*;
use crate::events::Event;

struct Notices {
    changes: mpsc::Receiver<LibraryChanged>,
    counts: mpsc::Receiver<u64>,
}

fn setup(dir: &Path) -> (App<MockRuntime>, Window, Notices) {
    let (send, changes) = mpsc::channel();
    let (count, counts) = mpsc::channel();
    let state = AppState::open(app_config(dir), move |event| match event {
        Event::Library(change) => send.send(change).unwrap(),
        Event::Suggestions(update) => count.send(update.total).unwrap(),
        _ => {}
    })
    .unwrap();
    let (app, window) = mock_app(state);
    seed(&app.state::<AppState>().service().unwrap());
    (app, window, Notices { changes, counts })
}

impl Notices {
    fn quiet(&self) {
        // 作品通知 250 ms 合并，建议计数最长再等 1 s。均应无额外投递。
        assert!(matches!(
            self.changes.recv_timeout(Duration::from_millis(1250)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        assert!(self.counts.try_recv().is_err());
    }
}

#[test]
fn republishing_while_queued_neither_notifies_nor_reuses_the_confirmation() {
    use crate::online::tests::install_dictionary;
    use benzi_core::db::backup::restore_revision;
    use std::{thread, time::Instant};

    let temp = tempfile::tempdir().unwrap();
    let (app, window, notices) = setup(temp.path());
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    let libraries: DesktopLibraries = call(&window, "libraries_list", json!({}));
    let libraries: DesktopLibraries = call(
        &window,
        "libraries_manage",
        json!({"args":{
            "revision":libraries.revision,
            "operation":{"create":{"displayName":"测试乙","preset":"manga","icon":"book","theme":"dark"}}
        }}),
    );
    let other = state
        .open_library(&libraries.libraries.last().unwrap().library_uid)
        .unwrap();
    assert!(!Arc::ptr_eq(&other, &service));
    let bytes =
        br#"{"version":6,"data":[{"namespace":"other","data":{"term":{"name":"sample"}}}]}"#;
    install_dictionary(&other, bytes);
    let before = service.db.read(restore_revision).unwrap();
    let selected = choices(&window).remove(1);
    let confirmation = preview(&window, &selected);
    for (command, args) in [
        ("work_add_existing_tag", add(&selected)),
        ("works_add_existing_tag", batch(&selected)),
        ("tags_delete", confirm(&confirmation, true)),
    ] {
        let old = service.local_dictionary().unwrap().0;
        let references = Arc::strong_count(&old);
        let (entered, started) = mpsc::channel();
        let (finish, resume) = mpsc::channel();
        thread::scope(|scope| {
            let blocker = scope.spawn(|| {
                service.db.write(move |_| {
                    entered.send(()).unwrap();
                    resume.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
                    Ok(())
                })
            });
            started.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
            let publish = scope.spawn(|| {
                let until = Instant::now() + BACKGROUND_TIMEOUT;
                while Arc::strong_count(&old) <= references {
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(2));
                }
                // 一模一样的内容也形成新的发布。只在 B 上使用原离线响应，A 的写线程仍被占用。
                install_dictionary(&other, bytes);
                assert!(!Arc::ptr_eq(&old, &service.local_dictionary().unwrap().0));
                finish.send(()).unwrap();
            });
            conflict(&window, command, args);
            blocker.join().unwrap().unwrap();
            publish.join().unwrap();
        });
        assert_eq!(before, service.db.read(restore_revision).unwrap());
        unchanged(&service);
    }
    conflict(&window, "tags_delete", confirm(&confirmation, true));
    notices.quiet();
    let fresh = preview(&window, &choices(&window).remove(1));
    call::<()>(&window, "tags_delete", confirm(&fresh, true));
    assert!(
        notices
            .changes
            .recv_timeout(BACKGROUND_TIMEOUT)
            .unwrap()
            .reset
    );
    assert_eq!(choices(&window).len(), 1);
    notices.quiet();
    state.shutdown();
}

#[test]
fn exactly_one_batch_event_with_reset_only_above_a_thousand_distinct_works() {
    let temp = tempfile::tempdir().unwrap();
    let (app, window, notices) = setup(temp.path());
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    service
        .db
        .write(|tx| {
            Ok(tx.execute_batch(
                "WITH RECURSIVE n(i) AS (VALUES(3) UNION ALL SELECT i+1 FROM n WHERE i<1001)
         INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'A','a',1,1 FROM n;",
            )?)
        })
        .unwrap();
    let selected = choices(&window).remove(1);
    for n in [1000_i64, 1001] {
        let mut ids = (1..=n).collect::<Vec<_>>();
        ids.push(1);
        let result: TagDto = call(
            &window,
            "works_add_existing_tag",
            json!({"args":{"workIds":ids,"selection":selected}}),
        );
        assert_eq!(result.work_count as i64, n);
        let event = notices.changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        assert_eq!(event.reset, n > 1000);
        assert!(event.added.is_empty() && event.removed.is_empty());
        if n == 1000 {
            assert_eq!(event.updated, (1..=n).map(WorkId).collect::<Vec<_>>());
        } else {
            assert!(event.updated.is_empty());
        }
        assert_eq!(notices.counts.recv_timeout(BACKGROUND_TIMEOUT).unwrap(), 0);
        let committed = service
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT count(*) FROM work_tags WHERE tag_id=2 AND source='manual'",
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap();
        assert_eq!(committed, n);
        notices.quiet();
    }
    state.shutdown();
}

#[test]
fn delayed_batch_and_reset_are_never_rebound_after_reload_or_a_b_a() {
    for reload in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let (app, window, notices) = setup(temp.path());
        let state = app.state::<AppState>();
        let desktop = state.desktop().unwrap();
        let original = desktop.context("main").unwrap().unwrap();
        let service = state.service().unwrap();
        let selected = choices(&window);
        let _: TagDto = call(&window, "works_add_existing_tag", batch(&selected[0]));
        let update = notices.changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        assert_eq!(update.updated, [WorkId(1), WorkId(2)]);
        assert_eq!(notices.counts.recv_timeout(BACKGROUND_TIMEOUT).unwrap(), 0);
        let plan = preview(&window, &selected[1]);
        call::<()>(&window, "tags_delete", confirm(&plan, true));
        assert!(
            notices
                .changes
                .recv_timeout(BACKGROUND_TIMEOUT)
                .unwrap()
                .reset
        );
        assert_eq!(choices(&window).len(), 1);
        if reload {
            desktop.document_started("main").unwrap();
        } else {
            let before: DesktopLibraries = call(&window, "libraries_list", json!({}));
            let list: DesktopLibraries = call(
                &window,
                "libraries_manage",
                json!({"args":{
                    "revision":before.revision, "operation":{"create":{"displayName":"测试乙","preset":"manga","icon":"book","theme":"dark"}}
                }}),
            );
            switch(&window, &list.libraries.last().unwrap().library_uid);
            switch(&window, &original.library_uid);
        }
        let current = desktop.context("main").unwrap().unwrap();
        assert_eq!(current.library_uid, original.library_uid);
        assert_ne!(current.selection_epoch, original.selection_epoch);
        // 在生产调用的同一投递点重放这两次已提交变更。旧通知不得跟随到新页面。
        service
            .events
            .existing_tags_changed(&service.db, &original, vec![WorkId(1), WorkId(2)]);
        service.events.tag_deleted(&original);
        notices.quiet();
        let fresh = state.service().unwrap();
        fresh.events.tag_deleted(&current);
        assert!(
            notices
                .changes
                .recv_timeout(BACKGROUND_TIMEOUT)
                .unwrap()
                .reset
        );
        assert!(notices.counts.try_recv().is_err());
        state.shutdown();
    }
}
