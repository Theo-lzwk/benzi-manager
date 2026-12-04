use super::*;
use benzi_core::db::LibraryDb;
#[cfg(windows)]
use benzi_core::{
    db::repo::{jobs, JobId as DbJobId},
    protocol,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::path::Path;
#[cfg(windows)]
use std::{
    fs, thread,
    time::{Duration, Instant},
};
use tauri::{
    ipc::CallbackFn,
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY},
    webview::InvokeRequest,
    App, Manager, WebviewWindow, WebviewWindowBuilder,
};

fn request(command: &str, body: Value) -> InvokeRequest {
    let origin = if cfg!(any(windows, target_os = "android")) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };
    InvokeRequest {
        cmd: command.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: origin.parse().unwrap(),
        body: body.into(),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.into(),
    }
}

fn open_app(data_dir: &Path) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let info = benzi_core::config::AppInfo {
        version: "0.1.6-test",
        data_dir: data_dir.to_owned(),
        library: None,
        library_readable: false,
    };
    let state = AppState::open(info, |_| {}).unwrap();
    let app = register(mock_builder())
        .manage(state)
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    app.state::<AppState>().start();
    (app, window)
}

fn call<T: DeserializeOwned>(window: &WebviewWindow<MockRuntime>, name: &str, body: Value) -> T {
    let response =
        get_ipc_response(window, request(name, body)).unwrap_or_else(|e| panic!("{name}: {e}"));
    response
        .deserialize()
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn fail(window: &WebviewWindow<MockRuntime>, name: &str, body: Value) -> benzi_ipc::ErrorCode {
    let response = get_ipc_response(window, request(name, body)).unwrap_err();
    serde_json::from_value::<IpcError>(response).unwrap().code
}

#[cfg(windows)]
#[test]
fn windows_paths_preserve_long_unicode_names_and_reject_unpaired_surrogates() {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

    let path = format!(r"\\?\C:\{}全角", r"テスト\数据\".repeat(50));
    assert_eq!(path_string(Path::new(&path)).unwrap(), path);
    let invalid = PathBuf::from(OsString::from_wide(&[0xd800]));
    assert_eq!(
        path_string(&invalid).unwrap_err().code,
        benzi_ipc::ErrorCode::PathNotUnicode
    );
}

#[test]
fn main_window_can_listen_and_unlisten_with_app_permissions() {
    let app = mock_builder()
        .plugin(tauri_plugin_dialog::init())
        .build(tauri::generate_context!(test = true))
        .unwrap();
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
        .data_directory(std::env::temp_dir())
        .build()
        .unwrap();
    let event = EVENTS[0].name;
    let id: u32 = call(
        &webview,
        "plugin:event|listen",
        json!({"event": event, "target": { "kind": "Any" }, "handler": 1}),
    );
    call::<()>(
        &webview,
        "plugin:event|unlisten",
        json!({"event": event, "eventId": id}),
    );
}

#[test]
fn invokes_every_command_through_the_registered_handler() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    db.write(|tx| {
        tx.pragma_update(None, "user_version", 99)?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let fixtures: Value =
        serde_json::from_str(include_str!("../../../crates/ipc/tests/wire-fixtures.json")).unwrap();
    let (app, window) = open_app(data.path());
    for command in COMMANDS {
        let body = match command.args_type() {
            Some(args) => {
                json!({ "args": fixtures.get(&args).unwrap_or_else(|| panic!("缺少 {args} 的测试数据")) })
            }
            None => json!({}),
        };
        if command.name == "app_info" {
            let info = call::<AppInfo>(&window, command.name, body);
            assert_eq!(info.schema_version, 99);
            assert_eq!(info.version, "0.1.6-test");
        } else {
            assert_eq!(
                fail(&window, command.name, body),
                benzi_ipc::ErrorCode::DbTooNew,
                "{}",
                command.name
            );
        }
    }
    app.state::<AppState>().shutdown();
}

#[test]
fn allows_app_info_when_migration_history_is_invalid() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    db.write(|tx| {
        tx.execute("UPDATE schema_migrations SET checksum='invalid'", [])?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let (_app, window) = open_app(data.path());
    assert_eq!(
        call::<AppInfo>(&window, "app_info", json!({})).schema_version,
        1
    );
    assert_eq!(
        fail(&window, "settings_get", json!({})),
        benzi_ipc::ErrorCode::MigrationFailed
    );
}

#[cfg(windows)]
fn wait_for(mut condition: impl FnMut() -> bool) {
    let timeout = Instant::now() + Duration::from_secs(8);
    while !condition() {
        assert!(Instant::now() < timeout, "后台任务未在测试时限内完成");
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
#[test]
fn deleted_running_target_is_cancelled_on_startup() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    let id: DbJobId = db
        .write(|tx| {
            let spec = crate::jobs::scan_job(
                benzi_core::db::repo::RootId(123),
                benzi_core::db::repo::VolumeId(456),
                ScanMode::Full,
                None,
            );
            let id = jobs::enqueue(tx, &spec, crate::state::now_ms())?;
            tx.execute("UPDATE jobs SET state='running' WHERE id=?1", [id])?;
            Ok(id)
        })
        .unwrap();
    drop(db);

    let (app, _window) = open_app(data.path());
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let recovered = service
        .db
        .read(|conn| jobs::get(conn, id))
        .unwrap()
        .unwrap();
    assert_eq!(recovered.state, jobs::JobState::Cancelled);
    assert_eq!(recovered.attempts, 0);
    app.state::<AppState>().shutdown();
}

#[cfg(windows)]
fn synthetic_bmp() -> Vec<u8> {
    // 一像素、24 位的 BMP，两字节签名后是文件头和 BITMAPINFOHEADER。
    let mut bytes = vec![0; 58];
    bytes[0..2].copy_from_slice(b"BM");
    bytes[2..6].copy_from_slice(&58u32.to_le_bytes());
    bytes[10..14].copy_from_slice(&54u32.to_le_bytes());
    bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
    bytes[18..22].copy_from_slice(&1i32.to_le_bytes());
    bytes[22..26].copy_from_slice(&1i32.to_le_bytes());
    bytes[26..28].copy_from_slice(&1u16.to_le_bytes());
    bytes[28..30].copy_from_slice(&24u16.to_le_bytes());
    bytes[34..38].copy_from_slice(&4u32.to_le_bytes());
    bytes[54..57].copy_from_slice(&[0x15, 0x6f, 0xab]);
    bytes
}

#[cfg(windows)]
fn query_body() -> Value {
    json!({ "args": {
        "text": null, "rootId": null, "includeTags": [], "excludeTags": [], "ratingMin": null,
        "status": "ok", "sort": "added", "descending": true, "randomSeed": null
    }})
}

#[cfg(windows)]
#[test]
fn scans_and_uses_the_library_through_ipc_and_protocol() {
    use std::os::windows::ffi::OsStrExt;

    let temp = tempfile::tempdir().unwrap();
    let component = "合成长目录テスト".repeat(12);
    let library = temp
        .path()
        .join(&component)
        .join(&component)
        .join(&component)
        .join("library");
    assert!(library.as_os_str().encode_wide().count() > 260);
    let book = library.join("合成 Ｓａｍｐｌｅ");
    let page = book.join("page-01.bmp");
    fs::create_dir_all(&book).unwrap();
    let bmp = synthetic_bmp();
    fs::write(&page, &bmp).unwrap();

    let (app, window) = open_app(&temp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    assert_eq!(
        call::<AppInfo>(&window, "app_info", json!({})).schema_version,
        1
    );
    assert!(call::<Vec<RootDto>>(&window, "roots_list", json!({})).is_empty());
    assert_eq!(
        fail(&window, "roots_add", json!({"args": {"path": temp.path()}})),
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    let add = json!({"args": {"path": library}});
    let root: RootDto = call(&window, "roots_add", add.clone());
    assert!(root.online);
    assert_eq!(
        fail(&window, "roots_add", add),
        benzi_ipc::ErrorCode::AlreadyExists
    );
    let volumes = call::<Vec<VolumeDto>>(&window, "volumes_list", json!({}));
    assert!(volumes.iter().any(|v| v.online && v.id == root.volume_id));
    wait_for(|| {
        let roots: Vec<RootDto> = call(&window, "roots_list", json!({}));
        roots[0].last_full_scan_at.is_some()
    });

    let mut query = query_body();
    query["args"]["text"] = json!("sample");
    let result = call::<LibraryQueryResult>(&window, "library_query", query.clone());
    assert_eq!(result.total, 1);
    let work = result.ids[0];
    let cards_body = json!({"args": {"ids": [192837, work, work]}});
    let cards = call::<Vec<WorkCard>>(&window, "library_cards", cards_body.clone());
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0].id, work);
    assert_eq!(cards[0].status, EditionStatus::Ok);
    let edition = cards[0].primary_edition_id;
    assert_eq!(
        fail(
            &window,
            "library_cards",
            json!({"args": {"ids": vec![work; 201]}})
        ),
        benzi_ipc::ErrorCode::InvalidArgument
    );

    let rating = |value| json!({"args": {"workId": work, "rating": value}});
    assert_eq!(
        fail(&window, "work_set_rating", rating(8.25)),
        benzi_ipc::ErrorCode::InvalidArgument
    );
    call::<()>(&window, "work_set_rating", rating(8.5));
    let tag: WorkTagDto = call(
        &window,
        "work_add_tag",
        json!({"args": {"workId": work, "namespace": "personal", "name": "合成标签"}}),
    );
    assert_eq!(tag.source, TagSource::Manual);
    assert_eq!(tag.tag.work_count, 1);
    let listed = call::<Vec<TagDto>>(
        &window,
        "tags_list",
        json!({"args": {"namespace": "personal", "prefix": "合成", "limit": 10}}),
    );
    assert_eq!(listed, std::slice::from_ref(&tag.tag));

    query["args"]["includeTags"] = json!([tag.tag.id, tag.tag.id]);
    query["args"]["ratingMin"] = json!(8.5);
    query["args"]["sort"] = json!("random");
    query["args"]["randomSeed"] = json!(123456);
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", query.clone()).ids,
        [work]
    );
    query["args"]["excludeTags"] = json!([tag.tag.id]);
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", query).total,
        0
    );

    let detail_body = json!({"args": {"workId": work}});
    let detail: WorkDetail = call(&window, "work_get", detail_body.clone());
    assert_eq!(detail.card.rating, Some(8.5));
    assert_eq!(detail.rating_source, Some(RatingSource::Manual));
    assert_eq!(detail.tags, std::slice::from_ref(&tag));
    call::<()>(
        &window,
        "work_remove_tag",
        json!({"args": {"workId": work, "tagId": tag.tag.id}}),
    );
    assert!(call::<WorkDetail>(&window, "work_get", detail_body)
        .tags
        .is_empty());

    let open_body = json!({"args": {"editionId": edition}});
    let reading: OpenEditionResult = call(&window, "edition_open", open_body.clone());
    assert_eq!((reading.page_count, reading.start_page), (1, 0));
    call::<()>(
        &window,
        "progress_set",
        json!({"args": {"editionId": edition, "page": 0}}),
    );
    let ready = call::<Vec<WorkCard>>(&window, "library_cards", cards_body.clone());
    assert_eq!(ready[0].progress_page, Some(0));

    let context = crate::protocol::Context(service.clone());
    let page_url = format!(
        "http://benzi.localhost/page/{}/0?v={}",
        edition.0, reading.rev
    );
    let response = protocol::handle(protocol::parse("GET", &page_url).unwrap(), &context);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, bmp);
    let cover_url = format!(
        "http://benzi.localhost/cover/{}?v={}",
        edition.0, ready[0].cover_rev
    );
    let response = protocol::handle(protocol::parse("GET", &cover_url).unwrap(), &context);
    assert_eq!(response.status, 200);
    assert_eq!(&response.body[8..12], b"WEBP");
    call::<()>(
        &window,
        "covers_set_viewport",
        json!({"args": {"editionIds": [edition]}}),
    );

    let mut settings: Settings = call(&window, "settings_get", json!({}));
    settings.thumb_size = 256;
    settings.thumb_threads = Some(2);
    settings.watch_quiet_secs = 1;
    assert_eq!(
        call::<Settings>(&window, "settings_set", json!({"args": settings})),
        settings
    );
    let after_settings = call::<Vec<WorkCard>>(&window, "library_cards", cards_body);
    assert_ne!(after_settings[0].cover_rev, ready[0].cover_rev);
    settings.thumb_size = 1025;
    assert_eq!(
        fail(&window, "settings_set", json!({"args": settings})),
        benzi_ipc::ErrorCode::InvalidArgument
    );

    assert_eq!(
        fail(
            &window,
            "folders_list",
            json!({"args": {"rootId": root.id, "parent": null}})
        ),
        benzi_ipc::ErrorCode::NotImplemented
    );
    assert_eq!(
        fail(
            &window,
            "folder_rule_set",
            json!({"args": {"rootId": root.id, "relPath": "", "meaning": "none", "value": null}})
        ),
        benzi_ipc::ErrorCode::NotImplemented
    );
    call::<()>(
        &window,
        "jobs_set_paused",
        json!({"args": {"paused": true}}),
    );
    let summary: JobsSummary = call(&window, "jobs_summary", json!({}));
    assert!(summary.paused);
    let _: JobId = call(
        &window,
        "roots_rescan",
        json!({"args": {"rootId": root.id, "mode": "verify"}}),
    );
    fs::remove_file(&page).unwrap();
    fs::remove_dir(&book).unwrap();
    assert_eq!(
        fail(&window, "edition_open", open_body.clone()),
        benzi_ipc::ErrorCode::NotFound
    );
    let mut missing = query_body();
    missing["args"]["status"] = json!("missing");
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", missing.clone()).ids,
        [work]
    );

    service
        .stop_watching(benzi_core::db::repo::RootId(root.id.0))
        .unwrap();
    fs::remove_dir(&library).unwrap();
    assert_eq!(
        fail(&window, "edition_open", open_body),
        benzi_ipc::ErrorCode::LibraryOffline
    );
    let cached = protocol::handle(protocol::parse("GET", &cover_url).unwrap(), &context);
    assert_eq!(cached.status, 200);
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", missing).ids,
        [work]
    );

    call::<()>(
        &window,
        "roots_remove",
        json!({"args": {"rootId": root.id}}),
    );
    assert!(call::<Vec<RootDto>>(&window, "roots_list", json!({})).is_empty());
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", query_body()).total,
        0
    );
    app.state::<AppState>().shutdown();
}
