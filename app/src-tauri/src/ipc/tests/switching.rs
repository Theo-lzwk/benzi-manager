//! 通过实际注册的 Tauri handler 验证跨库隔离。所有内容和数据目录仅在临时目录中。
use super::*;

#[cfg(windows)]
mod desktop_search;

type Window = WebviewWindow<MockRuntime>;

fn bootstrap(window: &Window) -> DesktopBootstrap {
    call(window, "window_bootstrap", json!({}))
}

fn list(window: &Window) -> DesktopLibraries {
    call(window, "libraries_list", json!({}))
}

fn manage(window: &Window, revision: &str, operation: Value) -> DesktopLibraries {
    call(
        window,
        "libraries_manage",
        json!({"args":{"revision":revision,"operation":operation}}),
    )
}

fn appearance(name: &str) -> Value {
    json!({"displayName":name,"preset":"manga","icon":"book","theme":"dark"})
}

fn create(window: &Window, name: &str) -> String {
    let before = list(window);
    let libraries = manage(window, &before.revision, json!({"create":appearance(name)}));
    let item = libraries.libraries.last().unwrap();
    assert_eq!(item.appearance.display_name, name);
    assert_eq!(item.work_count.as_deref(), Some("0"));
    assert!(!item.offline && item.unavailable.is_none());
    item.library_uid.clone()
}

fn prepare(window: &Window, uid: &str) -> SwitchTicket {
    call(
        window,
        "library_prepare",
        json!({"args":{"libraryUid":uid}}),
    )
}

fn switch(window: &Window, uid: &str) -> LibraryContext {
    let ticket = prepare(window, uid);
    let context: LibraryContext = call(window, "library_commit", json!({"args":ticket}));
    assert_eq!(context.library_uid, uid);
    assert_eq!(bootstrap(window).context.as_ref(), Some(&context));
    context
}

#[cfg(windows)]
#[test]
fn desktop_search_registered_queries_collections_notes_and_same_ids_across_switches() {
    let tmp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(&tmp.path().join("库数据"));
    let state = app.state::<AppState>();
    let a = bootstrap(&window).context.unwrap();
    let header = serde_json::to_string(&a).unwrap();
    let b = create(&window, "另一库");
    let filter = |text: &str| {
        let mut input = query_body();
        input["args"]["text"] = json!(text);
        input
    };
    let ids = |text: &str| {
        let list = call::<LibraryQueryResult>(&window, "library_query", filter(text));
        let facets = call::<LibraryFacets>(&window, "library_facets", filter(text));
        assert_eq!(list.total, facets.total);
        list.ids
    };
    let import_root = |name: &str, tag: &str| {
        let uid = bootstrap(&window).context.unwrap().library_uid;
        let service = state.running_library(&uid).unwrap().unwrap();
        wait_for(|| service.scheduler().is_ok());
        let root = tmp.path().join(name);
        for (n, book) in ["甲", "乙", "丙"].iter().enumerate() {
            let folder = root.join(book);
            fs::create_dir_all(&folder).unwrap();
            let mut page = synthetic_bmp();
            page.push(n as u8);
            fs::write(folder.join("01.bmp"), page).unwrap();
            fs::write(
                folder.join("ComicInfo.xml"),
                format!("<ComicInfo><Tags>other:{tag}</Tags><PageCount>1</PageCount></ComicInfo>"),
            )
            .unwrap();
        }
        call::<RootDto>(&window, "roots_add", json!({"args":{"path":root}}));
        wait_for(|| {
            call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
                .last_full_scan_at
                .is_some()
        });
        assert!(ids(tag).is_empty());
        let opts: LocalImportStatus = call(&window, "local_import_status", json!({}));
        call::<LocalImportStatus>(
            &window,
            "local_import_save",
            json!({"args":{
                "libraryUid":opts.library_uid,"enabled":true,"onScan":false,"rules":opts.rules,"confirmAuto":false
            }}),
        );
        // 开启来源不等于入库，只有确认添加后才可搜索。
        assert!(ids(tag).is_empty());
        let found = ids("");
        assert_eq!(found.len(), 3);
        let work = *found.iter().min_by_key(|id| id.0).unwrap();
        call::<WorkTagDto>(
            &window,
            "work_add_tag",
            json!({"args":{"workId":work,"namespace":"personal","name":tag}}),
        );
        assert_eq!(ids(tag), [work]);
        work
    };
    let work = import_root("甲库", "美食");
    let notes = |value: Value| {
        call::<WorkNotesDto>(
            &window,
            "work_set_notes",
            json!({"args":{"workId":work,"notes":value}}),
        )
    };
    notes(json!("随笔草木"));
    assert_eq!(ids("美食 草木"), [work]);
    let saved = call::<CollectionArgs>(
        &window,
        "collections_create",
        json!({"args":{"name":"文字组合","query":filter("美食 草木")["args"]}}),
    );
    let verify_saved = |count: u64| {
        let rows = call::<Vec<SmartCollection>>(&window, "collections_list", json!({}));
        let row = rows.iter().find(|row| row.id == saved.id).unwrap();
        assert_eq!(row.count, count);
        assert_eq!(row.preview_covers.as_ref().unwrap().len() as u64, count);
        assert_eq!(row.query.text.as_deref(), Some("美食 草木"));
    };
    verify_saved(1);
    switch(&window, &b);
    let other = import_root("乙库", "手工");
    assert_eq!(work, other);
    assert!(ids("美食").is_empty());
    assert!(ids("草木").is_empty());
    assert_eq!(
        reject(&window, "library_query", filter("美食"), &header),
        ErrorCode::Conflict
    );
    switch(&window, &a.library_uid);
    assert_eq!(
        reject(&window, "library_facets", filter("美食"), &header),
        ErrorCode::Conflict
    );
    assert!(ids("手工").is_empty());
    assert_eq!(ids("草木"), [work]);
    verify_saved(1);
    notes(json!("修改后的感想"));
    verify_saved(0);
    assert_eq!(ids("感想"), [work]);
    notes(Value::Null);
    assert!(ids("感想").is_empty());
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn desktop_search_collection_busy_retry_read_switch_and_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(tmp.path());
    let state = app.state::<AppState>();
    let selection = state.desktop().unwrap();
    let context = selection.context(window.label()).unwrap().unwrap();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let b = create(&window, "另一库");
    let mut q = query_body();
    q["args"]["text"] = json!("美食");
    let saved = call::<CollectionArgs>(
        &window,
        "collections_create",
        json!({"args":{"name":"文字合集","query":q["args"]}}),
    );
    // 直接持有合集使用的写屏障，不再依赖文件探测时机。原票可在释放后重试。
    let guard = selection.request(window.label(), &context, true).unwrap();
    let ticket = prepare(&window, &b);
    assert_eq!(
        fail(&window, "library_commit", json!({"args":ticket})),
        ErrorCode::Busy
    );
    let rows = guard.run(|s| s.collections_list()).unwrap();
    let current = rows.iter().find(|row| row.id == saved.id).unwrap();
    assert_eq!(current.count, 0);
    assert_eq!(current.name, "文字合集");
    // 列表只读，允许切库，旧请求仍指向原库。
    let read = selection.request(window.label(), &context, false).unwrap();
    call::<LibraryContext>(&window, "library_commit", json!({"args":ticket}));
    read.run(|s| {
        assert!(Arc::ptr_eq(s, &service));
        assert_eq!(
            s.library_query(serde_json::from_value(q["args"].clone()).unwrap())
                .unwrap()
                .total,
            0
        );
    });
    let other = call::<Vec<SmartCollection>>(&window, "collections_list", json!({}));
    assert!(other.iter().all(|row| row.name != "文字合集"));
    state.shutdown();
    assert_eq!(
        service.collections_list().unwrap_err().code,
        ErrorCode::Cancelled
    );
}

fn reject(window: &Window, name: &str, body: Value, header: &str) -> ErrorCode {
    let err = get_ipc_response(window, with_header(name, body, header)).unwrap_err();
    serde_json::from_value::<IpcError>(err).unwrap().code
}

#[test]
fn stale_selection_wrong_window_and_duplicate_headers_are_rejected() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let original = bootstrap(&window);
    assert!(original.legacy && original.fault.is_none());
    let a = original.context.unwrap();
    let header = serde_json::to_string(&a).unwrap();
    let second = WebviewWindowBuilder::new(&app, "other", Default::default())
        .build()
        .unwrap();
    for name in [
        "window_bootstrap",
        "libraries_list",
        "settings_get",
        "app_update_check",
        "app_window_close",
    ] {
        assert_eq!(
            reject(
                &second,
                name,
                json!({"window":"main","args":{"action":"cancel"}}),
                &header
            ),
            ErrorCode::Conflict,
            "{name}"
        );
    }
    for malformed in [
        json!({"libraryUid":a.library_uid,"dataGeneration":1,"selectionEpoch":a.selection_epoch}),
        json!({"libraryUid":a.library_uid,"dataGeneration":"01","selectionEpoch":a.selection_epoch}),
        json!({"libraryUid":a.library_uid,"dataGeneration":"1","selectionEpoch":a.selection_epoch,"window":"main"}),
        json!({"libraryUid":a.library_uid,"dataGeneration":"1","selectionEpoch":"+1"}),
    ] {
        assert_eq!(
            reject(&window, "settings_get", json!({}), &malformed.to_string()),
            ErrorCode::InvalidArgument
        );
    }
    let mut duplicate = with_header("settings_get", json!({}), &header);
    duplicate
        .headers
        .append("x-benzi-context", header.parse().unwrap());
    assert!(get_ipc_response(&window, duplicate).is_err());
    let b = create(&window, "另一库");
    switch(&window, &b);
    let again = switch(&window, &a.library_uid);
    assert_ne!(again.selection_epoch, a.selection_epoch);
    assert_eq!(again.data_generation, a.data_generation);
    for (name, body) in [
        ("app_info", json!({})),
        ("page_probe", json!({"args":{"editionId":1,"index":-1}})),
        ("sync_caption", json!({"dark":true})),
        ("app_update_check", json!({})),
        ("app_update_install", json!({})),
        ("app_update_check_automatic", json!({})),
        ("library_prepare", json!({"args":{"libraryUid":b}})),
        (
            "backup_restore",
            json!({"args":{"token":"old","preferences":{"entries":[]}}}),
        ),
        (
            "work_set_notes",
            json!({"args":{"workId":1,"notes":"旧选择"}}),
        ),
    ] {
        assert_eq!(
            reject(&window, name, body, &header),
            ErrorCode::Conflict,
            "{name}"
        );
    }
    app.state::<AppState>().shutdown();
}

pub(super) fn open_desktop(data: &Path) -> (App<MockRuntime>, Window) {
    let host = AppState::open_for_window(
        app_config(data),
        |_| {},
        Arc::new(benzi_core::volumes::PlatformVolumeProbe),
        std::time::Instant::now(),
        |_| {},
        |_, _| {},
    );
    let (app, window) = mock_app(host);
    app.state::<AppState>().start_for_window("main");
    (app, window)
}

#[test]
fn returning_to_original_library_cannot_revive_partition_approval() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (app, window) = open_app(&data);
    let a = bootstrap(&window).context.unwrap().library_uid;
    let b = create(&window, "另一库");
    let file: BackupFile = call(&window, "backup_create", json!({"args":{"entries":[]}}));
    let preview = || {
        call::<PartitionPreview>(
            &window,
            "partition_preview",
            json!({"args":{
        "mode":"copy","path":file.path,"roots":[],"name":"独立副本"}}),
        )
    };
    let confirm = |p: &PartitionPreview| {
        json!({"args":{"token":p.token,"targetUid":null,
        "confirmed":true,"claimLegacy":false,"decisions":[]}})
    };
    let old = preview();
    let preparing = prepare(&window, &b);
    assert_eq!(
        fail(&window, "partition_confirm", confirm(&old)),
        ErrorCode::Busy
    );
    call::<LibraryContext>(&window, "library_commit", json!({"args":preparing}));
    assert_eq!(
        fail(&window, "partition_confirm", confirm(&old)),
        ErrorCode::Conflict
    );
    switch(&window, &a);
    assert_eq!(
        fail(&window, "partition_confirm", confirm(&old)),
        ErrorCode::Conflict
    );
    let approval: PartitionTicket = call(&window, "partition_confirm", confirm(&preview()));
    switch(&window, &b);
    switch(&window, &a);
    assert_eq!(
        fail(&window, "partition_restart", json!({"args":approval})),
        ErrorCode::Conflict
    );
    assert!(!data.join(crate::partition::JOURNAL).exists());
    app.state::<AppState>().shutdown();
}

#[test]
fn reloading_an_unselected_window_invalidates_both_tickets_but_queries_do_not() {
    use tauri::webview::PageLoadEvent::{Finished, Started};
    let temp = tempfile::tempdir().unwrap();
    let (app, window) = open_desktop(&temp.path().join("data"));
    let host = app.state::<AppState>();
    host.page_load("main", Started);
    let uid = create(&window, "未选库");
    let revision = list(&window).revision;
    let preview = || {
        call::<LibraryDetachPreview>(
            &window,
            "library_detach_preview",
            json!({"args":{"libraryUid":uid,"revision":revision}}),
        )
    };
    let confirm = |preview: &LibraryDetachPreview| {
        json!({"args":{"libraryUid":uid,
        "revision":revision,"token":preview.token,"confirmed":true}})
    };
    let before = preview();
    let old = prepare(&window, &uid);
    assert!(bootstrap(&window).context.is_none());
    // 持住管理锁，让已到达实际 handler 的预览请求排队到主文档重载之后。
    let guard = host.management_guard().unwrap();
    let (send, recv) = mpsc::channel();
    let view: &tauri::Webview<MockRuntime> = window.as_ref();
    view.clone().on_message(
        with_header(
            "library_detach_preview",
            json!({"args":{"libraryUid":uid,"revision":revision}}),
            "null",
        ),
        Box::new(move |_, _, response, _, _| send.send(response).unwrap()),
    );
    host.page_load("main", Started);
    drop(guard);
    let tauri::ipc::InvokeResponse::Err(err) = recv.recv_timeout(BACKGROUND_TIMEOUT).unwrap()
    else {
        panic!("旧文档的排队预览不应在新文档签发");
    };
    assert_eq!(
        serde_json::from_value::<IpcError>(err.0).unwrap().code,
        ErrorCode::Conflict
    );
    assert!(bootstrap(&window).context.is_none());
    assert_eq!(
        fail(&window, "library_commit", json!({"args":old})),
        ErrorCode::Conflict
    );
    assert_eq!(
        fail(&window, "library_detach", confirm(&before)),
        ErrorCode::Conflict
    );
    assert_eq!(list(&window).libraries.len(), 1);
    let latest = prepare(&window, &uid);
    let fresh = preview();
    host.page_load("other", Started);
    host.page_load("main", Finished);
    assert!(bootstrap(&window).context.is_none());
    assert!(bootstrap(&window).context.is_none());
    assert_eq!(list(&window).revision, revision);
    assert_eq!(
        fail(&window, "library_cancel", json!({"args":old})),
        ErrorCode::Conflict
    );
    assert_eq!(
        fail(&window, "library_detach", confirm(&before)),
        ErrorCode::Conflict
    );
    call::<()>(&window, "library_cancel", json!({"args":latest}));
    call::<()>(&window, "library_detach", confirm(&fresh));
    assert!(list(&window).libraries.is_empty());
    host.shutdown();
}

#[test]
fn reloading_a_selected_window_rejects_the_old_header_and_both_tickets() {
    use tauri::webview::PageLoadEvent::Started;
    let temp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(temp.path());
    let host = app.state::<AppState>();
    let selected = bootstrap(&window).context.unwrap();
    let header = serde_json::to_string(&selected).unwrap();
    let uid = create(&window, "另一个库");
    let revision = list(&window).revision;
    let target = json!({"args":{"libraryUid":uid,"revision":revision}});
    let preview: LibraryDetachPreview = call(&window, "library_detach_preview", target.clone());
    let ticket = prepare(&window, &uid);
    host.page_load("main", Started);
    let current = bootstrap(&window).context.unwrap();
    assert_eq!(current.library_uid, selected.library_uid);
    assert_eq!(current.data_generation, selected.data_generation);
    assert_ne!(current.selection_epoch, selected.selection_epoch);
    let confirm = json!({"args":{"libraryUid":uid,"revision":revision,"token":preview.token,"confirmed":true}});
    for (name, body) in [
        ("library_commit", json!({"args":ticket})),
        ("library_detach", confirm),
    ] {
        assert_eq!(
            reject(&window, name, body.clone(), &header),
            ErrorCode::Conflict
        );
        assert_eq!(fail(&window, name, body), ErrorCode::Conflict);
    }
    assert_eq!(
        reject(&window, "library_detach_preview", target, &header),
        ErrorCode::Conflict
    );
    assert_eq!(list(&window).revision, revision);
    switch(&window, &uid);
    host.shutdown();
}

#[test]
fn empty_start_manages_then_cancels_and_detaches_only_after_confirmation() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let (app, window) = open_desktop(&data);
    let initial = bootstrap(&window);
    assert!(
        initial.context.is_none()
            && initial.fault.is_none()
            && initial.update_unavailable.is_some()
    );
    assert!(list(&window).libraries.is_empty());
    assert_eq!(
        fail(&window, "settings_get", json!({})),
        ErrorCode::Conflict
    );
    assert!(get_ipc_response(&window, request("libraries_list", json!({}))).is_err());
    let a = create(&window, "第一库");
    assert!(bootstrap(&window).context.is_none());
    let ticket = prepare(&window, &a);
    let release = || call::<bool>(&window, "library_release", json!({"args":{"libraryUid":a}}));
    assert!(!release(), "准备结果仍在持有目标库");
    call::<()>(&window, "library_cancel", json!({"args":ticket}));
    assert_eq!(
        fail(&window, "library_commit", json!({"args":ticket})),
        ErrorCode::Conflict
    );
    assert!(bootstrap(&window).context.is_none());
    #[cfg(windows)]
    wait_for(release);
    let original = switch(&window, &a);
    assert!(!release(), "不能回收当前选择");
    assert_eq!(bootstrap(&window).theme.as_deref(), Some("dark"));
    assert!(bootstrap(&window).update_unavailable.is_none());
    let status: benzi_ipc::RemoteServerStatus = call(&window, "remote_status", json!({}));
    assert!(!status.enabled);
    let sharing: benzi_ipc::RemotePermissionsDto =
        call(&window, "remote_permissions_get", json!({}));
    assert!(sharing.defaults.is_empty() && sharing.libraries.iter().any(|l| l.library_uid == a));
    let info: AppInfo = call(&window, "app_info", json!({}));
    assert_eq!(info.library, None);
    assert!(Path::new(&info.data_dir).ends_with(Path::new("libraries").join(&a)));
    let first = list(&window);
    let edited = manage(
        &window,
        &first.revision,
        json!({"update":{"libraryUid":a,"appearance": {
        "displayName":"改名","preset":"ebook","icon":"document","theme":"light"}}}),
    );
    assert_eq!(first.context, edited.context);
    assert_eq!(bootstrap(&window).theme.as_deref(), Some("light"));
    assert_eq!(edited.libraries[0].appearance.preset, LibraryPreset::Ebook);
    assert_eq!(
        fail(
            &window,
            "libraries_manage",
            json!({"args":{
        "revision":first.revision,"operation":{"startup":"choose"}}})
        ),
        ErrorCode::Conflict
    );
    let target = json!({"args":{"libraryUid":a,"revision":edited.revision}});
    let confirm = |token: &str, confirmed| {
        json!({"args":{
        "libraryUid":a,"revision":edited.revision,"token":token,"confirmed":confirmed}})
    };
    let preview: LibraryDetachPreview = call(&window, "library_detach_preview", target.clone());
    assert!(preview.last_library && preview.current);
    assert_eq!(preview.display_name, "改名");
    assert_eq!(
        fail(&window, "library_detach", confirm("forged", true)),
        ErrorCode::Conflict
    );
    call::<()>(&window, "library_detach", confirm(&preview.token, false));
    assert_eq!(
        fail(&window, "library_detach", confirm(&preview.token, true)),
        ErrorCode::Conflict
    );
    assert_eq!(bootstrap(&window).context.as_ref(), Some(&original));
    let fresh: LibraryDetachPreview = call(&window, "library_detach_preview", target);
    call::<()>(&window, "library_detach", confirm(&fresh.token, true));
    assert!(list(&window).libraries.is_empty());
    assert!(bootstrap(&window).context.is_none());
    assert!(data.join("libraries").join(&a).join("library.db").is_file());
    assert!(!data.join("library.db").exists());
    assert_eq!(
        reject(
            &window,
            "settings_get",
            json!({}),
            &serde_json::to_string(&original).unwrap()
        ),
        ErrorCode::Conflict
    );
    app.state::<AppState>().shutdown();
}

fn seed(host: &AppState, uid: &str) {
    let service = host.running_library(uid).unwrap().unwrap();
    service.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES (1,'合成','合成',0,0),(2,'次作','次作',0,0);
             INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'source','甲','甲',0),(2,'source','乙','乙',0);
             INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
             VALUES (11,1,'author','甲','甲',0.8,'filename',1,1),(12,2,'author','乙','乙',0.8,'filename',1,1);"
        )?;
        Ok(())
    }).unwrap();
}

#[test]
fn reading_tags_cold_library_uses_the_installed_dictionary_without_activation() {
    let data = tempfile::tempdir().unwrap();
    fs::create_dir_all(data.path().join("ehtag")).unwrap();
    fs::write(
        data.path().join("ehtag/db.text.json"),
        include_bytes!("../../../../crates/core/tests/online.json"),
    )
    .unwrap();
    let (app, window) = open_app(data.path());
    let b = create(&window, "冷库");
    let state = app.state::<AppState>();
    let listener = state.remote().test_listener();
    assert!(listener.supports_reading_tags());
    let backend = listener.resolve(&b, 1, true).unwrap();
    assert_eq!(backend.reading_dictionary().version, 6);
    assert!(backend.reading_active() && backend.validate_read());
    assert!(backend.db().write(|_| Ok(())).is_err());
    drop(backend);
    assert!(state.running_library(&b).unwrap().is_none());
    state.shutdown();
}

#[test]
fn reading_tags_snapshots_cannot_cross_same_number_or_return_to_original_selection() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let a = bootstrap(&window).context.unwrap();
    let b = create(&window, "另一库");
    let state = app.state::<AppState>();
    seed(&state, &a.library_uid);
    let settings = || call::<ReadingSettings>(&window, "reading_tags_management", json!({}));
    let read =
        || call::<ReadingSnapshot>(&window, "reading_tags_get", json!({"args":{"workId":1}}));
    let initial = read();
    assert_eq!(initial.suggestions[0].id, 11);
    let command = json!({"args":{"revision":settings().revision,"operationId":"stale-mode",
        "command":{"kind":"favorite","tag":1,"value":true}}});
    let add = json!({"args":{"workId":1,"revision":initial.revision,"operationId":"stale-work",
        "action":{"kind":"automatic"}}});
    let reject_stale = || {
        assert_ne!(read().revision, initial.revision);
        assert_eq!(
            fail(&window, "reading_tags_configure", command.clone()),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(&window, "reading_tags_submit", add.clone()),
            ErrorCode::Conflict
        );
        assert!(settings().targets.is_empty());
    };
    let ticket = prepare(&window, &b);
    assert_eq!(
        fail(&window, "reading_tags_configure", command.clone()),
        ErrorCode::Busy
    );
    call::<LibraryContext>(&window, "library_commit", json!({"args":ticket}));
    seed(&state, &b);
    reject_stale();
    switch(&window, &a.library_uid);
    reject_stale();
    state.shutdown();
}

#[test]
fn identical_ids_and_same_library_return_reject_old_cursors_previews_and_edits() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let a = bootstrap(&window).context.unwrap();
    let b = create(&window, "第二库");
    let state = app.state::<AppState>();
    seed(&state, &a.library_uid);
    let notes = |text: &str| json!({"args":{"workId":1,"notes":text}});
    call::<WorkNotesDto>(&window, "work_set_notes", notes("甲"));
    let tag_args = |cursor: Option<i64>| json!({"args":{"namespace":null,"query":null,"cursor":cursor,"limit":1}});
    let suggestions = |cursor: Option<i64>| json!({"args":{"namespace":null,"highOnly":false,"cursor":cursor,"limit":1}});
    let first: TagUsagePage = call(&window, "tags_usage", tag_args(None));
    let next = first.next.unwrap();
    let more: TagUsagePage = call(&window, "tags_usage", tag_args(Some(next)));
    assert_ne!(first.items[0].tag.id, more.items[0].tag.id);
    let suggested: sourced::SuggestionsPage = call(&window, "suggestions_list", suggestions(None));
    let cursor = suggested.next.unwrap();
    let more: sourced::SuggestionsPage =
        call(&window, "suggestions_list", suggestions(Some(cursor)));
    assert!(more.next.is_none());
    assert_eq!(
        fail(&window, "suggestions_list", suggestions(Some(next))),
        ErrorCode::Conflict
    );
    let change = |token: Option<&str>| {
        json!({"args":{"libraryUid":a.library_uid,
        "tagId":1,"oldName":"甲","oldNamespace":"source","namespace":"source","name":"改名","token":token}})
    };
    let preview: TagsChange = call(&window, "tags_change", change(None));
    let stale = || {
        assert_eq!(
            fail(&window, "tags_usage", tag_args(Some(next))),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(&window, "suggestions_list", suggestions(Some(cursor))),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(&window, "tags_change", change(Some(&preview.token))),
            ErrorCode::Conflict
        );
    };
    let first_ticket = prepare(&window, &b);
    assert_eq!(
        fail(&window, "work_set_notes", notes("迟到")),
        ErrorCode::Busy
    );
    let second_ticket = prepare(&window, &b);
    assert_eq!(
        fail(&window, "library_commit", json!({"args":first_ticket})),
        ErrorCode::Conflict
    );
    call::<LibraryContext>(&window, "library_commit", json!({"args":second_ticket}));
    seed(&state, &b);
    stale();
    call::<WorkNotesDto>(&window, "work_set_notes", notes("乙"));
    let b_page: TagUsagePage = call(&window, "tags_usage", tag_args(None));
    assert_ne!(b_page.next, Some(next));
    let again = switch(&window, &a.library_uid);
    assert_ne!(again.selection_epoch, a.selection_epoch);
    stale();
    let fresh: TagsChange = call(&window, "tags_change", change(None));
    assert_ne!(fresh.token, preview.token);
    let changed: TagsChange = call(&window, "tags_change", change(Some(&fresh.token)));
    assert_eq!(changed.tag.name, "改名");
    for (uid, expected) in [(&a.library_uid, "甲"), (&b, "乙")] {
        let service = state.running_library(uid).unwrap().unwrap();
        let actual = service
            .db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT notes FROM works WHERE id=1", [], |row| {
                        row.get::<_, String>(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(actual, expected);
    }
    assert_eq!(list(&window).last_uid.as_ref(), Some(&a.library_uid));
    state.shutdown();
}

#[test]
fn startup_policy_survives_process_restarts_without_following_the_window() {
    const STAGE: &str = "BENZI_TEST_IPC_STARTUP_STAGE";
    if let Ok(stage) = std::env::var(STAGE) {
        let directory = std::env::current_dir().unwrap();
        assert!(directory
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("benzi-ipc-startup-"));
        let (app, window) = open_desktop(&directory.join("data"));
        let boot = bootstrap(&window);
        assert!(boot.fault.is_none(), "{:?}", boot.fault);
        match stage.as_str() {
            "create" => {
                let a = create(&window, "甲");
                let b = create(&window, "乙");
                switch(&window, &a);
                let menu = list(&window);
                let invalid =
                    json!({"args":{"revision":menu.revision,"operation":{"reorder":[a,a]}}});
                assert_eq!(
                    fail(&window, "libraries_manage", invalid),
                    ErrorCode::InvalidArgument
                );
                let sorted = manage(&window, &menu.revision, json!({"reorder":[b,a]}));
                manage(&window, &sorted.revision, json!({"startup":{"fixed":a}}));
                switch(&window, &b);
            }
            "fixed" | "last" | "choose" => {
                let menu = list(&window);
                assert_eq!(menu.libraries[0].appearance.display_name, "乙");
                assert_eq!(menu.libraries[1].appearance.display_name, "甲");
                let b = &menu.libraries[0].library_uid;
                let a = &menu.libraries[1].library_uid;
                assert_eq!(menu.last_uid.as_ref(), Some(b));
                if stage == "fixed" {
                    assert_eq!(&boot.context.unwrap().library_uid, a);
                    manage(&window, &menu.revision, json!({"startup":"last"}));
                } else if stage == "last" {
                    assert_eq!(&boot.context.unwrap().library_uid, b);
                    manage(&window, &menu.revision, json!({"startup":"choose"}));
                } else {
                    assert!(boot.context.is_none());
                    assert_eq!(menu.startup, LibraryStartup::Choose);
                    assert_eq!(list(&window).libraries.len(), 2);
                }
            }
            _ => panic!("无效测试阶段"),
        }
        app.state::<AppState>().shutdown();
        return;
    }
    let temp = tempfile::Builder::new()
        .prefix("benzi-ipc-startup-")
        .tempdir()
        .unwrap();
    for stage in ["create", "fixed", "last", "choose"] {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::startup_policy_survives_process_restarts_without_following_the_window"
                )
                .split_once("::")
                .unwrap()
                .1,
                "--nocapture",
            ])
            .current_dir(temp.path())
            .env(STAGE, stage)
            .env_remove("BENZI_LIBRARY")
            .env_remove("BENZI_DATA_DIR")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stage} {stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[cfg(windows)]
#[test]
fn failed_registry_save_does_not_publish_or_forget_the_earlier_choice() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let old = bootstrap(&window).context.unwrap();
    let b = create(&window, "乙");
    let ticket = prepare(&window, &b);
    let path = data.path().join("registry.json");
    let bytes = fs::read(&path).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut read_only = original.clone();
    read_only.set_readonly(true);
    fs::set_permissions(&path, read_only).unwrap();
    let rejected = get_ipc_response(
        &window,
        selected(&window, "library_commit", json!({"args":ticket})),
    );
    fs::set_permissions(&path, original).unwrap();
    assert!(rejected.is_err());
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(bootstrap(&window).context, Some(old.clone()));
    assert_eq!(list(&window).last_uid.as_ref(), Some(&old.library_uid));
    let success: LibraryContext = call(&window, "library_commit", json!({"args":ticket}));
    assert_eq!(success.library_uid, b);
    assert_eq!(list(&window).last_uid.as_ref(), Some(&b));
    app.state::<AppState>().shutdown();
}

#[cfg(windows)]
#[test]
fn history_backup_and_import_proofs_expire_before_aba_even_with_matching_work_ids() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("source");
    let xml = "<ComicInfo><Tags>artist:alpha</Tags><PageCount>1</PageCount></ComicInfo>";
    for (name, value) in [("first", 1), ("second", 2)] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        let mut image = synthetic_bmp();
        image[54] = value;
        fs::write(dir.join("01.bmp"), image).unwrap();
        fs::write(dir.join("ComicInfo.xml"), xml).unwrap();
    }
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let a = bootstrap(&window).context.unwrap();
    let b = create(&window, "合成乙");
    let menu = list(&window);
    manage(
        &window,
        &menu.revision,
        json!({"update":{"libraryUid":a.library_uid,"appearance":appearance("已改名")}}),
    );
    let service = state.running_library(&a.library_uid).unwrap().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root_info: RootDto = call(&window, "roots_add", json!({"args":{"path":root}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });
    assert_eq!(list(&window).libraries[0].work_count.as_deref(), Some("2"));
    service.db.write(|tx|{
        tx.execute_batch("INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned)
          SELECT id,0,10000+id,0,0,0,1,1 FROM editions;")?;
        Ok(())
    }).unwrap();
    let status: LocalImportStatus = call(&window, "local_import_status", json!({}));
    let save = json!({"args":{"libraryUid":a.library_uid,"enabled":true,"onScan":false,"rules":status.rules,
        "confirmAuto":true,"revision":status.revision}});
    let updated: LocalImportStatus = call(&window, "local_import_save", save);
    let scope = json!({"args":{"libraryUid":a.library_uid,"rootId":root_info.id}});
    let preview: LocalImportSample = call(&window, "local_import_preview", scope.clone());
    let history: HistoryPage = call(
        &window,
        "history_list",
        json!({"args":{"before":null,"limit":1}}),
    );
    let more = json!({"args":{"before":history.next.unwrap(),"limit":1}});
    let page: HistoryPage = call(&window, "history_list", more.clone());
    assert_eq!(page.entries.len(), 1);
    assert!(page.next.is_none());
    let backup: BackupFile = call(&window, "backup_create", json!({"args":{"entries":[]}}));
    let restore: BackupPreview = call(
        &window,
        "backup_preview",
        json!({"args":{"path":backup.path}}),
    );
    let check_old = || {
        assert_eq!(
            fail(&window, "history_list", more.clone()),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(
                &window,
                "backup_restore",
                json!({"args":{"token":restore.token,"preferences":{"entries":[]}}})
            ),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(
                &window,
                "local_import_start",
                json!({"args":{"libraryUid":a.library_uid,"rootId":root_info.id,"token":preview.token,"full":false}})
            ),
            ErrorCode::Conflict
        );
        if let Some(revision) = updated.revision {
            assert_eq!(
                fail(
                    &window,
                    "local_mapping_save",
                    json!({"args":{"libraryUid":a.library_uid,"changes":[],"revision":revision}})
                ),
                ErrorCode::Conflict
            );
        }
    };
    switch(&window, &b);
    check_old();
    assert!(call::<Vec<RootDto>>(&window, "roots_list", json!({})).is_empty());
    assert!(matches!(
        fail(&window, "roots_add", json!({"args":{"path":root}})),
        ErrorCode::PathNotAllowed | ErrorCode::AlreadyExists | ErrorCode::Conflict
    ));
    switch(&window, &a.library_uid);
    check_old();
    let refreshed: LocalImportSample = call(&window, "local_import_preview", scope);
    assert_ne!(refreshed.token, preview.token);
    assert!(!service.data_dir.join(crate::backup::PENDING).exists());
    for (name, value) in [("first", 1), ("second", 2)] {
        let dir = root.join(name);
        let mut image = synthetic_bmp();
        image[54] = value;
        assert_eq!(fs::read(dir.join("01.bmp")).unwrap(), image);
        assert_eq!(fs::read_to_string(dir.join("ComicInfo.xml")).unwrap(), xml);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }
    state.shutdown();
}

#[test]
fn invalid_update_settings_cannot_fall_back_to_another_active_library() {
    let temp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(temp.path());
    let state = app.state::<AppState>();
    let a = bootstrap(&window).context.unwrap();
    let b = create(&window, "乙");
    let service = state.running_library(&a.library_uid).unwrap().unwrap();
    service.db.write(|tx| {
        tx.execute("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES ('plugins.config','invalid',1)",[])?;
        Ok(())
    }).unwrap();
    assert!(bootstrap(&window).update_unavailable.is_some());
    assert_eq!(
        crate::updater::network_settings(&service).unwrap_err().code,
        ErrorCode::OnlineDisabled
    );
    switch(&window, &b);
    assert!(bootstrap(&window).update_unavailable.is_none());
    switch(&window, &a.library_uid);
    assert!(bootstrap(&window).update_unavailable.is_some());
    state.shutdown();
}
