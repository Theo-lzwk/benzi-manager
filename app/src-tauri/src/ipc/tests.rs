use super::*;
use crate::logging::in_log_test_child;
use benzi_core::{config, db::LibraryDb, volumes::VolumeProbe};
#[cfg(windows)]
use benzi_core::{
    db::repo::{jobs, JobId as DbJobId},
    protocol,
};
use benzi_platform::{MountedVolumes, PlatformError, VolumeInfo};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, SystemTime},
};
#[cfg(windows)]
use std::{thread, time::Instant};
use tauri::{
    ipc::CallbackFn,
    test::{get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY},
    webview::InvokeRequest,
    App, Manager, WebviewWindow, WebviewWindowBuilder,
};

const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(30);

mod partition;
mod reading;
mod switching;
mod tag_operations;

fn manifest_entries(path: &Path) -> Option<Vec<crate::paths::RegisteredRoot>> {
    match serde_json::from_slice(&fs::read(path).unwrap()).unwrap() {
        crate::paths::RootPaths::Versioned {
            format_version: 1,
            roots,
        } => roots,
        _ => panic!("根清单必须阻止旧版打开数据库"),
    }
}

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

fn app_config(data_dir: &Path) -> config::AppInfo {
    config::AppInfo {
        install_mode: benzi_core::config::InstallMode::Portable,
        version: "0.1.6-test",
        data_dir: data_dir.to_owned(),
        library: None,
        library_readable: false,
    }
}

fn open_app(data_dir: &Path) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let state = AppState::open(app_config(data_dir), |_| {}).unwrap();
    let (app, window) = mock_app(state);
    app.state::<AppState>().start();
    (app, window)
}

fn mock_app(state: AppState) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = register(mock_builder())
        .manage(state)
        .manage(crate::window::WindowMode::default())
        .manage(crate::window::CloseRequests::default())
        .build(mock_context(noop_assets()))
        .unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    (app, window)
}

fn with_header(name: &str, body: Value, header: &str) -> InvokeRequest {
    let mut invoke = request(name, body);
    invoke
        .headers
        .insert("x-benzi-context", header.parse().unwrap());
    invoke
}

// 单库旧夹具从实际窗口取得当次选择。跨选择、错窗和无头反例直接构造 InvokeRequest。
fn selected(window: &WebviewWindow<MockRuntime>, name: &str, body: Value) -> InvokeRequest {
    if name == "window_bootstrap" || name.starts_with("plugin:") {
        return request(name, body);
    }
    let host = window.state::<AppState>();
    let context = host
        .desktop()
        .and_then(|s| s.context(window.label()))
        .ok()
        .flatten();
    let header = serde_json::to_string(&context.as_ref().map(LibraryContext::from)).unwrap();
    with_header(name, body, &header)
}

fn call<T: DeserializeOwned>(window: &WebviewWindow<MockRuntime>, name: &str, body: Value) -> T {
    let response = get_ipc_response(window, selected(window, name, body))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    response
        .deserialize()
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn fail(window: &WebviewWindow<MockRuntime>, name: &str, body: Value) -> benzi_ipc::ErrorCode {
    let response = get_ipc_response(window, selected(window, name, body)).unwrap_err();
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
    for event in EVENTS {
        let id: u32 = call(
            &webview,
            "plugin:event|listen",
            json!({"event": event.name, "target": { "kind": "Any" }, "handler": 1}),
        );
        call::<()>(
            &webview,
            "plugin:event|unlisten",
            json!({"event": event.name, "eventId": id}),
        );
    }
}

#[test]
fn text_gloss_respects_batch_limit_and_order() {
    let data = tempfile::tempdir().unwrap();
    let (_app, window) = open_app(data.path());
    let mut texts = vec![""; 500];
    texts[1] = "メイド";
    let rows: Vec<Vec<Segment>> = call(&window, "text_gloss", json!({"args":{"texts":texts}}));
    assert_eq!(rows.len(), 500);
    assert!(rows[0].is_empty());
    assert_eq!(rows[1][0].gloss.as_deref(), Some("maid"));
    texts.push("");
    assert_eq!(
        fail(&window, "text_gloss", json!({"args":{"texts":texts}})),
        benzi_ipc::ErrorCode::InvalidArgument
    );
}

#[test]
fn remote_lifecycle_and_port_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let (app, window) = open_app(dir.path());
    let state = app.state::<AppState>();
    wait_for(|| state.services_status().state == ServicesState::Ready);
    let status: RemoteServerStatus = call(&window, "remote_status", json!({}));
    assert!(!status.enabled && !status.running && !status.has_password);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let args = json!({"args":{"enabled":true,"bindMode":"loopback","port":addr.port(),
        "externalUrl":"https://example.invalid/","trustProxy":false,"serverName":"测试",
        "newPassword":null,"revokeSessionsOnPasswordChange":true}});
    let conflict: RemoteSettingsResult = call(&window, "remote_settings_set", args.clone());
    assert!(conflict.status.last_error.is_some() && !conflict.status.running);
    assert_eq!(conflict.generated_pin.unwrap().len(), 6);
    drop(listener);
    let result: RemoteSettingsResult = call(&window, "remote_settings_set", args);
    assert!(result.status.running && result.generated_pin.is_none());
    assert_eq!(
        result.status.external_url.as_deref(),
        Some("https://example.invalid")
    );
    let pair: RemotePairingDto = call(
        &window,
        "remote_pairing_create",
        json!({"args":{"baseUrl":"https://example.invalid"}}),
    );
    assert!(pair
        .pair_url
        .starts_with("https://example.invalid/mobile/?pair="));
    assert_eq!(pair.ttl_secs, 300);
    assert_eq!(
        fail(
            &window,
            "remote_pairing_create",
            json!({"args":{"baseUrl":"https://bad.invalid"}})
        ),
        ErrorCode::InvalidArgument
    );
    let service = state.service().unwrap();
    service
        .remote
        .gate()
        .unwrap()
        .create_role_session([3; 32], "phone", "", None, crate::state::now_ms(), "admin")
        .unwrap();
    for revoke in [false, true] {
        let result: RemoteSettingsResult = call(
            &window,
            "remote_pin_regenerate",
            json!({"args":{"revokeSessions":revoke}}),
        );
        let pin = result.generated_pin.unwrap();
        assert!(pin.len() == 6 && pin.bytes().all(|b| b.is_ascii_digit()));
        assert!(result.status.running);
        assert_eq!(result.status.active_sessions, u32::from(!revoke));
    }
    let off: RemoteSettingsResult = call(
        &window,
        "remote_settings_set",
        json!({"args":{"enabled":false,"guestEnabled":true,"bindMode":"loopback","port":addr.port(),"externalUrl":null,"trustProxy":false,"serverName":"测试","newPassword":null,"revokeSessionsOnPasswordChange":false}}),
    );
    assert!(!off.status.running && off.status.guest_enabled == Some(true));
    let fresh: RemoteSettingsResult = call(
        &window,
        "remote_pin_regenerate",
        json!({"args":{"role":"reader","revokeSessions":false}}),
    );
    assert!(fresh.generated_pin.is_some());
    #[cfg(windows)]
    {
        let shown: RemotePinResult = call(
            &window,
            "remote_pin_reveal",
            json!({"args":{"role":"reader"}}),
        );
        let config = service.remote.gate().unwrap().config().unwrap();
        if config.guest_pin_protected.is_some() {
            assert_eq!(shown.pin, fresh.generated_pin);
        } else {
            assert!(benzi_platform::protect_secret("probe").is_err());
            assert!(shown.pin.is_none());
        }
        assert_eq!(
            fail(
                &window,
                "remote_settings_set",
                json!({"args":{"enabled":false,"guestEnabled":true,"bindMode":"loopback","port":addr.port(),"externalUrl":null,"trustProxy":false,"serverName":"测试","newPassword":fresh.generated_pin,"revokeSessionsOnPasswordChange":false}})
            ),
            ErrorCode::InvalidArgument
        );
    }
    drop(service);
    let sessions: Vec<RemoteSessionDto> = call(&window, "remote_sessions_list", json!({}));
    assert!(sessions.is_empty());
    assert_eq!(
        call::<u32>(
            &window,
            "remote_sessions_revoke",
            json!({"args":{"sessionId":null}})
        ),
        0
    );
    state.shutdown();
    std::net::TcpListener::bind(addr).unwrap();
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
    // 模拟运行时照样注册打开日志命令，文件占用目标目录可阻止打开实际窗口。
    fs::write(data.path().join("logs"), []).unwrap();
    let mut state = AppState::open(app_config(data.path()), |_| {}).unwrap();
    state.data_dir_opener = |path| {
        assert!(path.is_dir());
        Ok(())
    };
    let (app, window) = mock_app(state);
    for command in COMMANDS {
        let body = match command.args_type() {
            Some(args) if args == "ReadingSubmitArgs" => {
                json!({"args":{"workId":1,"revision":"stale","operationId":"test","action":{"kind":"automatic"}}})
            }
            Some(args) if args == "ReadingConfigureArgs" => {
                json!({"args":{"revision":"stale","operationId":"test","command":{"kind":"configure","mode":"manual","authorized":[]}}})
            }
            Some(args) if args == "LibraryTarget" => json!({"args":{"libraryUid":"unknown"}}),
            Some(args) if args == "LibraryManagement" => {
                json!({"args":{"revision":"1","operation":{"startup":"choose"}}})
            }
            Some(args) if args == "SwitchTicket" => json!({"args":{"ticket":"1"}}),
            Some(args) if args == "PartitionTicket" => json!({"args":{"ticket":"expired"}}),
            Some(args) if args == "PartitionRequest" => {
                json!({"args":{"mode":"split","name":"新库","path":null,"roots":["2"]}})
            }
            Some(args) if args == "PartitionConfirmation" => {
                json!({"args":{"token":"expired","confirmed":false,"claimLegacy":false,"targetUid":null,"decisions":[]}})
            }
            Some(args) if args == "DetachTarget" => {
                json!({"args":{"libraryUid":"unknown","revision":"1"}})
            }
            Some(args) if args == "DetachConfirmation" => {
                json!({"args":{"libraryUid":"unknown","revision":"1","token":"t","confirmed":false}})
            }
            Some(args) if args == "RemoteSettingsArgs" => {
                json!({"args":{"enabled":false,"bindMode":"loopback","port":18420,"externalUrl":null,"trustProxy":false,"serverName":"Test","newPassword":null,"revokeSessionsOnPasswordChange":true}})
            }
            Some(args) if args == "RemotePermissionsArgs" => {
                json!({"args":{"sessionId":null,"revision":"stale","grants":[]}})
            }
            Some(args) if args == "RemoteRevokeArgs" => json!({"args":{"sessionId":null}}),
            Some(args) if args == "LocalImportSettings" => {
                json!({"args":{"libraryUid":"demo","enabled":false,"onScan":false,"confirmAuto":false,
                "rules":{"archives":false,"author":"pending","circle":"pending","ip":"pending","character":"pending","language":"pending","content":"pending","attribute":"pending"}}})
            }
            Some(args) if args == "LocalImportSelection" => {
                json!({"args":{"libraryUid":"demo","rootId":null,"directory":null,"recursive":true,"workIds":[],"excludedRawTags":[]}})
            }
            Some(args) if args == "LocalImportCancelCheck" => {
                json!({"args":{"libraryUid":"demo","checkId":"demo-check"}})
            }
            Some(args) if args == "LocalImportRecalculate" => {
                json!({"args":{"selection":{"libraryUid":"demo","rootId":null,"directory":null,"recursive":true,"workIds":[],"excludedRawTags":[]},"token":"demo"}})
            }
            Some(args) if args == "LocalImportExecute" => {
                json!({"args":{"selection":{"libraryUid":"demo","rootId":null,"directory":null,"recursive":true,"workIds":[],"excludedRawTags":[]},"token":"demo","full":false}})
            }
            Some(args) if args == "LocalImportScope" => {
                json!({"args":{"libraryUid":"demo","rootId":null}})
            }
            Some(args) if args == "LocalImportStart" => {
                json!({"args":{"libraryUid":"demo","rootId":null,"token":"sample","full":false}})
            }
            Some(args) if args == "LocalImportControl" => {
                json!({"args":{"libraryUid":"demo","batchId":1,"action":"pause"}})
            }
            Some(args) if args == "LocalImportUndoArgs" => {
                json!({"args":{"libraryUid":"demo","batchId":1,"confirm":false}})
            }
            Some(args) if args == "LocalMappingList" => json!({"args":{"libraryUid":"demo"}}),
            Some(args) if args == "LocalMappingSave" => {
                json!({"args":{"libraryUid":"demo","changes":[]}})
            }
            Some(args) if args == "RemotePinRevealArgs" => json!({"args":{"role":"admin"}}),
            Some(args) if args == "RemotePinRegenerateArgs" => {
                json!({"args":{"revokeSessions":true}})
            }
            Some(args) if args == "RemotePairingArgs" => {
                json!({"args":{"baseUrl":"http://localhost"}})
            }
            Some(args) if args == "WindowDecorationsArgs" => json!({"args":{"decorated":false}}),
            Some(args) if args == "SeriesListArgs" => json!({"args":{"query":null,"limit":20}}),
            Some(args) if args == "WorkSetSeriesArgs" => {
                json!({"args":{"workId":1,"name":"示例","ordinal":2.5}})
            }
            Some(args) if args == "WorkRemoveSeriesArgs" => {
                json!({"args":{"workId":1,"seriesId":1}})
            }
            Some(args) if args == "WorksSeriesArgs" => {
                json!({"args":{"workIds":[2,1],"name":"示例","autoOrdinal":true}})
            }
            Some(args) if args == "SetNotesArgs" => json!({"args":{"workId":1,"notes":null}}),
            Some(args) if args == "FavoriteArgs" => json!({"args":{"id":1}}),
            Some(args) if args == "FavoritesListArgs" => json!({"args":{"offset":0,"limit":10}}),
            Some(args) if args == "TextGlossArgs" => json!({"args":{"texts":["メイド"]}}),
            Some(args) if args == "SearchAssistArgs" => {
                json!({"args":{"text":"ip:明日方舟","limit":8}})
            }
            Some(args) if args == "PageCopyArgs" => {
                json!({"args":{"editionId":1,"page":0,"dir":"synthetic"}})
            }
            Some(args) if args == "PageCopyResult" => json!({"args":{"path":"synthetic"}}),
            Some(args) if args == "SeriesCoverArgs" => {
                json!({"args":{"seriesId":1,"editionId":null}})
            }
            Some(args) if args == "PruneMissingArgs" => json!({"args":{"rootId":null}}),
            Some(args) => {
                json!({ "args": fixtures.get(&args).unwrap_or_else(|| panic!("缺少 {args} 的测试数据")) })
            }
            None => json!({}),
        };
        if command.name != "window_bootstrap" {
            let rejected =
                get_ipc_response(&window, request(command.name, body.clone())).unwrap_err();
            assert_eq!(
                serde_json::from_value::<IpcError>(rejected).unwrap().code,
                ErrorCode::Conflict,
                "裸调用 {}",
                command.name
            );
        }
        if command.name == "window_bootstrap" {
            let info = call::<DesktopBootstrap>(&window, command.name, body);
            assert_eq!(app.state::<AppState>().schema_version, 99);
            assert_eq!(info.version, "0.1.6-test");
            assert_eq!(info.fault.unwrap().code, ErrorCode::DbTooNew);
            assert!(info.context.is_none() && !info.legacy && info.update_unavailable.is_some());
            assert_eq!(
                crate::updater::mode(app.state::<AppState>().info.install_mode),
                InstallMode::Portable
            );
        } else if matches!(
            command.name,
            "app_log" | "app_window_close" | "app_window_decorations" | "window_set_fullscreen"
        ) {
            call::<()>(&window, command.name, body);
        } else if command.name == "window_is_fullscreen" {
            call::<bool>(&window, command.name, body);
        } else if command.name == "app_open_data_dir" {
            if app.state::<AppState>().verified_data_dir().is_some() {
                call::<()>(&window, command.name, body);
            } else {
                assert_eq!(fail(&window, command.name, body), ErrorCode::PathNotAllowed);
            }
        } else if command.name == "app_open_logs" {
            let expected = if cfg!(windows) {
                benzi_ipc::ErrorCode::PathNotAllowed
            } else {
                benzi_ipc::ErrorCode::NotImplemented
            };
            assert_eq!(fail(&window, command.name, body), expected);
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
fn allows_bootstrap_when_migration_history_is_invalid() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    db.write(|tx| {
        tx.execute("UPDATE schema_migrations SET checksum='invalid'", [])?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let (app, window) = open_app(data.path());
    assert_eq!(app.state::<AppState>().schema_version, 24);
    assert_eq!(startup_failure(&window).code, ErrorCode::MigrationFailed);
    assert_eq!(
        fail(&window, "settings_get", json!({})),
        benzi_ipc::ErrorCode::MigrationFailed
    );
}

fn startup_failure(window: &WebviewWindow<MockRuntime>) -> IpcError {
    let boot: DesktopBootstrap = call(window, "window_bootstrap", json!({}));
    assert!(boot.context.is_none() && !boot.legacy && boot.update_unavailable.is_some());
    let failure = boot.fault.unwrap();
    assert_eq!(fail(window, "app_info", json!({})), failure.code);
    failure
}

fn uncheckpointed_db() -> (tempfile::TempDir, PathBuf) {
    uncheckpointed_db_with("")
}

fn uncheckpointed_db_with(extra: &str) -> (tempfile::TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let original = temp.path().join("original");
    drop(LibraryDb::open(&original).unwrap());
    let writer = rusqlite::Connection::open(original.join("library.db")).unwrap();
    writer
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
         CREATE TABLE synthetic_wal_marker (id INTEGER);
         INSERT INTO synthetic_wal_marker VALUES (42);",
        )
        .unwrap();
    writer.execute_batch(extra).unwrap();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    for name in ["library.db", "library.db-wal"] {
        fs::copy(original.join(name), data.join(name)).unwrap();
    }
    assert!(fs::metadata(data.join("library.db-wal")).unwrap().len() > 32);
    (temp, data)
}

fn file_metadata(dir: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let file = entry.unwrap();
            let meta = file.metadata().unwrap();
            (file.path(), (meta.len(), meta.modified().unwrap()))
        })
        .collect()
}

#[test]
#[cfg(windows)]
fn startup_stale_manifest_cannot_hide_persisted_root() {
    assert_stale_manifest_rejected(false, false);
}

#[test]
#[cfg(windows)]
fn startup_stale_manifest_cannot_hide_committed_wal_root() {
    if std::env::var_os("BENZI_TEST_WAL_TEMP_CHILD").is_some() {
        // 父进程已把 TEMP 定向到只有 WAL 登记的根下。在探测卷时捕捉创建后又清理的临时文件。
        struct Probe;
        impl VolumeProbe for Probe {
            fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
                assert_eq!(fs::read_dir(std::env::temp_dir()).unwrap().count(), 0);
                benzi_core::volumes::PlatformVolumeProbe.mounted_volumes()
            }

            fn volume_of(&self, path: &Path) -> Result<VolumeInfo, PlatformError> {
                benzi_core::volumes::PlatformVolumeProbe.volume_of(path)
            }
        }
        let data = std::env::current_dir().unwrap().canonicalize().unwrap();
        let temp = std::env::temp_dir();
        let temp = temp.canonicalize().unwrap();
        let root = temp.parent().unwrap();
        let before = fs::metadata(&temp).unwrap().modified().unwrap();
        let result = crate::paths::check_data_dir(&data, None, &Probe);
        if crate::paths::within(&data, root) {
            assert_eq!(result.unwrap_err().code, ErrorCode::PathNotAllowed);
        } else {
            assert!(
                matches!(result.unwrap(), crate::paths::DataPreflight::DatabaseFault { error, .. }
                if error.code == ErrorCode::Database)
            );
        }
        assert_eq!(fs::metadata(&temp).unwrap().modified().unwrap(), before);
        return;
    }
    assert_stale_manifest_rejected(true, false);
}

#[test]
#[cfg(windows)]
fn startup_stale_manifest_cannot_hide_wal_root_with_shm() {
    assert_stale_manifest_rejected(true, true);
}

#[cfg(windows)]
fn assert_stale_manifest_rejected(wal: bool, shm: bool) {
    use benzi_core::db::migrate::{apply_library, library_migrations};
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    let root = tmp.path().join("synthetic-root");
    let data = root.join("data");
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&data).unwrap();
    let (mount, relative) = benzi_platform::split_volume_path(&root).unwrap();
    let volume = benzi_platform::volume_of(&mount).unwrap();
    let mut conn = rusqlite::Connection::open(source.join("library.db")).unwrap();
    apply_library(&mut conn, &source, &library_migrations()[..21]).unwrap();
    if wal {
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
    }
    conn.execute(
        "INSERT INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,?1,?2,0)",
        rusqlite::params![volume.serial, mount.to_string_lossy()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,?1,'合成根',0)",
        [relative],
    )
    .unwrap();
    fs::copy(source.join("library.db"), data.join("library.db")).unwrap();
    if wal {
        fs::copy(source.join("library.db-wal"), data.join("library.db-wal")).unwrap();
        if shm {
            fs::copy(source.join("library.db-shm"), data.join("library.db-shm")).unwrap();
        }
    }
    drop(conn);
    crate::paths::write_roots_file(&data, &[]).unwrap();
    let before = file_metadata(&data);
    let files: Vec<_> = before.keys().map(|p| (p, fs::read(p).unwrap())).collect();
    let ready = std::cell::Cell::new(false);
    let state = AppState::open_for_window(
        app_config(&data),
        |_| {},
        Arc::new(benzi_core::volumes::PlatformVolumeProbe),
        std::time::Instant::now(),
        |_| ready.set(true),
        |_, _| {},
    );
    let code = state.service().err().map(|e| e.code);
    let has_webview = state.webview_data_dir().is_some();
    drop(state);
    assert!(
        !ready.get(),
        "预检未阻断，启动错误 {code:?}，数据目录项目数 {} → {}",
        before.len(),
        fs::read_dir(&data).unwrap().count()
    );
    assert!(!has_webview);
    assert_eq!(code, Some(ErrorCode::PathNotAllowed));
    assert_eq!(file_metadata(&data), before);
    for (path, bytes) in files {
        assert!(fs::read(path).unwrap() == bytes);
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);

    // 053 不允许跨库自动接管清单之外的根。移出内容根后先拒绝不一致的
    // 清单，补全真实登记再验证合并 WAL、升级及重复启动。
    let safe = tmp.path().join("safe-data");
    fs::create_dir(&safe).unwrap();
    for path in before.keys() {
        fs::copy(path, safe.join(path.file_name().unwrap())).unwrap();
    }
    if wal && !shm {
        let temp = root.join("temp");
        fs::create_dir(&temp).unwrap();
        for location in [&data, &safe] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "ipc::tests::startup_stale_manifest_cannot_hide_committed_wal_root",
                    "--nocapture",
                ])
                .current_dir(location)
                .env("BENZI_TEST_WAL_TEMP_CHILD", "1")
                .env("TEMP", &temp)
                .env("TMP", &temp)
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(fs::read_dir(&temp).unwrap().count(), 0);
        }
    }

    let safe_before = file_metadata(&safe);
    let state = AppState::open_for_window(
        app_config(&safe),
        |_| {},
        Arc::new(benzi_core::volumes::PlatformVolumeProbe),
        std::time::Instant::now(),
        |_| panic!("未核对完整清单就开始写入"),
        |_, _| {},
    );
    assert_eq!(state.service().err().unwrap().code, ErrorCode::Database);
    assert_eq!(file_metadata(&safe), safe_before);
    drop(state);
    crate::paths::write_roots_file(
        &safe,
        &[crate::paths::RegisteredRoot {
            path: root.canonicalize().unwrap(),
            volume_serial: volume.serial,
            rel_path: benzi_platform::split_volume_path(&root).unwrap().1,
        }],
    )
    .unwrap();
    for _ in 0..2 {
        let state = AppState::open(app_config(&safe), |_| {}).unwrap();
        assert!(state.service().is_ok());
        assert_eq!(state.schema_version, 24);
        let repaired = manifest_entries(&safe.join("roots.json")).unwrap();
        assert_eq!(repaired.len(), 1);
        assert_eq!(repaired[0].path, root.canonicalize().unwrap());
        assert_eq!(repaired[0].volume_serial, volume.serial);
    }
    assert_eq!(file_metadata(&data), before);
}

#[test]
#[cfg(windows)]
fn wal_preflight_rejects_an_active_writer_and_releases_its_handles() {
    let (_tmp, data) = uncheckpointed_db();
    crate::paths::write_roots_file(&data, &[]).unwrap();
    let data = data.canonicalize().unwrap();
    let probe = benzi_core::volumes::PlatformVolumeProbe;
    let before = file_metadata(&data);
    for name in ["library.db", "library.db-wal"] {
        let held = fs::OpenOptions::new()
            .write(true)
            .open(data.join(name))
            .unwrap();
        assert!(
            matches!(crate::paths::check_data_dir(&data,None,&probe).unwrap(),
            crate::paths::DataPreflight::DatabaseFault {error,..} if error.code == ErrorCode::Busy)
        );
        drop(held);
        assert!(matches!(
            crate::paths::check_data_dir(&data, None, &probe).unwrap(),
            crate::paths::DataPreflight::Verified(_)
        ));
        let path = data.join(name);
        let protected = data.join("renamed");
        fs::rename(&path, &protected).unwrap();
        fs::rename(&protected, &path).unwrap();
    }
    assert_eq!(file_metadata(&data), before);
}

#[test]
#[cfg(windows)]
fn wal_preflight_supports_read_only_long_paths_and_offline_manifest() {
    let (tmp, original) = uncheckpointed_db_with(
        r"INSERT INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,42,'Z:\',0);
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
        VALUES(1,1,'synthetic-offline','离线根',0);",
    );
    let data = (0..6).fold(tmp.path().to_path_buf(), |p, _| {
        p.join("合成資料庫".repeat(10))
    });
    fs::create_dir_all(&data).unwrap();
    let data = data.canonicalize().unwrap();
    for name in ["library.db", "library.db-wal"] {
        fs::copy(original.join(name), data.join(name)).unwrap();
    }
    crate::paths::write_roots_file(
        &data,
        &[crate::paths::RegisteredRoot {
            path: PathBuf::from(r"Z:\synthetic-offline"),
            volume_serial: 42,
            rel_path: "synthetic-offline".into(),
        }],
    )
    .unwrap();
    let mut permissions = Vec::new();
    for path in file_metadata(&data).into_keys() {
        let old = fs::metadata(&path).unwrap().permissions();
        let mut readonly = old.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly).unwrap();
        permissions.push((path, old));
    }
    let before = file_metadata(&data);
    let bytes: Vec<_> = before.keys().map(|p| (p, fs::read(p).unwrap())).collect();
    let result =
        crate::paths::check_data_dir(&data, None, &benzi_core::volumes::PlatformVolumeProbe);
    for (path, old) in permissions {
        fs::set_permissions(path, old).unwrap();
    }
    assert!(
        matches!(result, Ok(crate::paths::DataPreflight::Verified(ref roots)) if roots.len() == 1 && roots[0].volume_serial == 42),
        "{result:?}"
    );
    assert_eq!(file_metadata(&data), before);
    for (path, snapshot) in bytes {
        assert!(fs::read(path).unwrap() == snapshot);
    }
    let manifest = fs::read(data.join("roots.json")).unwrap();
    for _ in 0..2 {
        let state = AppState::open(app_config(&data), |_| {}).unwrap();
        assert!(state.service().is_ok());
        assert_eq!(fs::read(data.join("roots.json")).unwrap(), manifest);
    }
}

#[test]
fn uncheckpointed_database_without_roots_manifest_shows_fault_without_writes() {
    let (_temp, data) = uncheckpointed_db();
    let before = file_metadata(&data);
    let (app, window) = open_app(&data);
    let failure = startup_failure(&window);
    assert_eq!(failure.code, benzi_ipc::ErrorCode::Busy);
    assert!(failure.detail.unwrap().contains("WAL"));
    assert_eq!(fail(&window, "settings_get", json!({})), failure.code);
    assert!(app.state::<AppState>().webview_data_dir().is_none());
    assert_eq!(file_metadata(&data), before);
}

#[test]
fn corrupt_roots_manifest_shows_fault_without_writes() {
    let (_temp, data) = uncheckpointed_db();
    fs::write(data.join("roots.json"), b"[").unwrap();
    let before = file_metadata(&data);
    let (app, window) = open_app(&data);
    let failure = startup_failure(&window);
    assert_eq!(failure.code, benzi_ipc::ErrorCode::Database);
    assert!(failure.detail.unwrap().contains("roots.json"));
    assert_eq!(fail(&window, "settings_get", json!({})), failure.code);
    assert!(app.state::<AppState>().webview_data_dir().is_none());
    assert_eq!(file_metadata(&data), before);
}

#[test]
fn uncheckpointed_database_with_roots_manifest_is_recovered() {
    let (_temp, data) = uncheckpointed_db();
    crate::paths::write_roots_file(&data, &[]).unwrap();
    let (app, window) = open_app(&data);
    assert_eq!(
        call::<AppInfo>(&window, "app_info", json!({})).schema_version,
        24
    );
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    assert_eq!(
        service
            .db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT id FROM synthetic_wal_marker", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                )
            })
            .unwrap(),
        42
    );
    state.shutdown();
}

#[test]
fn volume_monitor_startup_failure_is_visible_in_app_info_and_event() {
    struct FailingProbe;
    impl VolumeProbe for FailingProbe {
        fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
            Err(PlatformError::PermissionDenied)
        }
        fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
            Err(PlatformError::PermissionDenied)
        }
    }

    let data = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let state = AppState::open_with_probe(
        app_config(data.path()),
        move |event| {
            if let crate::events::Event::Services(status) = event {
                tx.send(status).unwrap();
            }
        },
        Arc::new(FailingProbe),
    )
    .unwrap();
    let (app, window) = mock_app(state);
    let starting = call::<AppInfo>(&window, "app_info", json!({})).services;
    assert_eq!(starting.state, ServicesState::Starting);
    assert!(starting.error.is_none());
    let state = app.state::<AppState>();
    state.start();
    let event = rx.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    let failed = call::<AppInfo>(&window, "app_info", json!({})).services;
    assert_eq!(event, failed);
    assert_eq!(failed.state, ServicesState::Failed);
    assert_eq!(
        failed.error.unwrap().code,
        benzi_ipc::ErrorCode::PermissionDenied
    );
    let _: JobsSummary = call(&window, "jobs_summary", json!({}));
    state.shutdown();
    assert_eq!(
        rx.recv_timeout(BACKGROUND_TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[cfg(windows)]
#[track_caller]
fn wait_for(mut condition: impl FnMut() -> bool) {
    let timeout = Instant::now() + BACKGROUND_TIMEOUT;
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

fn query_body() -> Value {
    json!({ "args": {
        "text": null, "rootId": null, "includeTags": [], "excludeTags": [], "ratingMin": null,
        "ratingMax": null, "unrated": false, "formats": [], "seriesId": null,
        "status": "ok", "sort": "added", "descending": true, "randomSeed": null
    }})
}

#[test]
fn tag_merge_rechecks_saved_filters_after_preview_and_names_every_collection() {
    use benzi_core::db::repo::tags::{self, TagNamespace as Ns};
    let tmp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(tmp.path());
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    let (from, to) = service
        .db
        .write(|tx| {
            Ok((
                tags::get_or_create(tx, Ns::Content, "合成来源", 1)?.0,
                tags::get_or_create(tx, Ns::Content, "合成目标", 1)?.0,
            ))
        })
        .unwrap();
    let change = json!({"args":{"libraryUid":service.record.library_uid,"tagId":from,
        "oldNamespace":"content","oldName":"合成来源","namespace":"content","name":"合成目标","token":null}});
    let preview = call::<TagsChange>(&window, "tags_change", change.clone());
    let mut commit = change.clone();
    commit["args"]["token"] = json!(preview.token);
    for (field, name) in [("includeTags", "包含来源"), ("excludeTags", "排除来源")] {
        let mut query = query_body()["args"].take();
        query[field] = json!([from]);
        call::<CollectionArgs>(
            &window,
            "collections_create",
            json!({"args":{"name":name,"query":query}}),
        );
    }
    let read = || call::<Vec<SmartCollection>>(&window, "collections_list", json!({}));
    let before = read();
    for (method, body) in [
        ("tags_change", commit),
        ("tags_change", change),
        (
            "tags_merge",
            json!({"args":{"fromTagId":from,"toTagId":to}}),
        ),
        (
            "tags_rename",
            json!({"args":{"tagId":from,"name":"合成目标"}}),
        ),
    ] {
        let raw = get_ipc_response(&window, selected(&window, method, body)).unwrap_err();
        let error: IpcError = serde_json::from_value(raw).unwrap();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains("包含来源") && error.message.contains("排除来源"));
        assert_eq!(
            serde_json::to_value(read()).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
    }
    let renamed = call::<TagDto>(
        &window,
        "tags_rename",
        json!({"args":{"tagId":from,"name":"保留编号"}}),
    );
    assert_eq!(renamed.id.0, from);
    for (name, include) in [("包含来源", true), ("排除来源", false)] {
        let rows = read();
        let row = rows.iter().find(|r| r.name == name).unwrap();
        let ids = if include {
            &row.query.include_tags
        } else {
            &row.query.exclude_tags
        };
        assert_eq!(ids, [renamed.id].as_slice());
        assert!(row.missing_tags.is_empty());
    }
    state.shutdown();
}

#[test]
fn suggestions_accept_non_local_rechecks_origin_and_returns_actual_count() {
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::open(app_config(tmp.path()), |_| {}).unwrap();
    let service = state.service().unwrap();
    let (_app, window) = mock_app(state);
    service.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES (1,'合成','合成',0,0);
             INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
             VALUES (11,1,'author','甲','甲',0.8,'filename',1,1),
                    (12,1,'circle','乙','乙',0.8,'title',1,1),
                    (13,1,'character','丙','丙',0.7,'online',1,1),
                    (14,1,'author','丁','丁',0.8,'filename',1,1);",
        )?;
        Ok(())
    }).unwrap();
    let pending = || {
        call::<Vec<SuggestionDto>>(
            &window,
            "suggestions_for_work",
            json!({"args":{"workId":1}}),
        )
    };
    let ids = pending()
        .into_iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 4);
    // 服务已把原先的文件名建议转为本地来源，界面仍持有同一个 ID。
    service
        .db
        .write(|tx| {
            tx.execute(
                "UPDATE tag_suggestions SET origin='local',source_provider='local' WHERE id=11",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let cmd = "suggestions_accept_non_local";
    for invalid in [
        vec![],
        vec![0],
        vec![-1, 12],
        vec![12; benzi_core::db::MAX_BATCH_SIZE + 1],
    ] {
        assert_eq!(
            fail(&window, cmd, json!({"args":{"ids":invalid}})),
            ErrorCode::InvalidArgument
        );
    }
    assert_eq!(pending().len(), 4);
    assert_eq!(call::<u32>(&window, cmd, json!({"args":{"ids":ids}})), 3);
    let left = pending();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, 11);
    assert_eq!(left[0].origin, SuggestionOrigin::Local);
    assert_eq!(
        call::<u32>(&window, cmd, json!({"args":{"ids":[11,12,12,999]}})),
        0
    );
    assert_eq!(
        call::<u32>(&window, "suggestions_accept", json!({"args":{"ids":[11]}})),
        1
    );
    assert!(pending().is_empty());
}

#[cfg(windows)]
#[test]
fn pending_suggestions_leave_existing_query_payloads_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(tmp.path());
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| {
        service
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind='suggest_tags' AND state='done')",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap()
    });
    service.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,17,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic','合成',0);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES (1,'合成作品','合成作品',0,0);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,added_at,updated_at,seen_scan_id)
             VALUES (1,1,1,'synthetic-edition','[纸构署名] 合成作品 [English]','zip',100,20,4,0,0,1);",
        )?;
        Ok(())
    }).unwrap();
    let work_args = json!({"args":{"workId":1}});
    let existing = || {
        let mut tag_search = query_body();
        tag_search["args"]["text"] = json!("author:纸构署名");
        [
            call::<Value>(&window, "library_query", query_body()),
            call::<Value>(&window, "library_query", tag_search),
            call::<Value>(&window, "library_facets", query_body()),
            call::<Value>(&window, "work_get", work_args.clone()),
        ]
    };
    let before = existing();
    assert_eq!(
        call::<SuggestionsSummaryDto>(&window, "suggestions_summary", json!({})).total,
        0
    );
    let job = call::<JobId>(&window, "suggestions_rebuild", json!({}));
    assert!(job.0 > 0);
    wait_for(|| {
        call::<SuggestionsSummaryDto>(&window, "suggestions_summary", json!({})).total == 2
    });
    assert_eq!(existing(), before);

    let summary = call::<SuggestionsSummaryDto>(&window, "suggestions_summary", json!({}));
    assert_eq!((summary.total, summary.works), (2, 1));
    let page = call::<SuggestionsPage>(
        &window,
        "suggestions_list",
        json!({"args":{"namespace":null,"highOnly":false,"cursor":null,"limit":100}}),
    );
    let items = call::<Vec<SuggestionDto>>(&window, "suggestions_for_work", work_args.clone());
    assert_eq!(page.works[0].items, items);
    assert_eq!(
        page.works[0].cover_rev.as_deref(),
        before[3]["card"]["coverRev"].as_str()
    );
    assert_eq!(page.works[0].edition_id, Some(EditionId(1)));
    assert_eq!(page.next, None);

    let author = items
        .iter()
        .find(|item| item.namespace == TagNamespace::Author)
        .unwrap();
    let accepted = call::<u32>(
        &window,
        "suggestions_accept_where",
        json!({"args":{"namespace":"author","highOnly":true}}),
    );
    assert_eq!(accepted, 1);
    assert_eq!(
        call::<u32>(
            &window,
            "suggestions_accept",
            json!({"args":{"ids":[author.id,-1]}})
        ),
        0
    );
    let tags = call::<WorkDetail>(&window, "work_get", work_args.clone()).tags;
    assert_eq!(
        (tags[0].source, tags[0].confidence, tags[0].confirmed),
        (TagSource::Filename, 0.8, true)
    );

    let remaining = call::<Vec<SuggestionDto>>(&window, "suggestions_for_work", work_args);
    assert_eq!(
        call::<u32>(
            &window,
            "suggestions_reject",
            json!({"args":{"ids":[remaining[0].id,remaining[0].id]}})
        ),
        1
    );
    assert_eq!(
        call::<SuggestionsSummaryDto>(&window, "suggestions_summary", json!({})).total,
        0
    );
}

#[cfg(windows)]
#[test]
fn optional_index_copy_survives_fresh_app_and_runs_before_fingerprints() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic");
    let group = library.join("评分样本");
    fs::create_dir_all(group.join("合成作品")).unwrap();
    fs::write(group.join("合成作品/page.bmp"), synthetic_bmp()).unwrap();
    let data = temp.path().join("initial");
    {
        let (app, window) = open_app(&data);
        let state = app.state::<AppState>();
        let service = state.service().unwrap();
        wait_for(|| service.scheduler().is_ok());
        let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
        assert!(root.index_copy.is_none());
        wait_for(|| {
            service
                .db
                .read(|c| {
                    Ok(c.query_row(
                        "SELECT EXISTS(SELECT 1 FROM editions WHERE fp IS NOT NULL)",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .unwrap()
        });
        let mut settings: Settings = call(&window, "settings_get", json!({}));
        settings.library_index_copy = Some(true);
        call::<Settings>(&window, "settings_set", json!({"args":settings}));
        wait_for(|| library.join(".benzi/index.json.gz").is_file());
        service
            .db
            .write(|tx| {
                Ok(tx.execute_batch(
                    "UPDATE works SET rating=7,rating_source='manual';
                     INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at)
                     SELECT id,'评分样本','rating','8','manual',0 FROM roots;
                     INSERT INTO tags(id,namespace,name,name_norm,created_at)
                     VALUES(987,'ip','合成确认标签','合成确认标签',0);
                     INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at)
                     SELECT id,987,'folder',1,0 FROM works;",
                )?)
            })
            .unwrap();
        state.shutdown();
    }
    fs::create_dir(group.join("新合成作品")).unwrap();
    fs::write(group.join("新合成作品/page.bmp"), synthetic_bmp()).unwrap();
    for restore in [true, false] {
        let (app, window) = open_app(&temp.path().join(format!("fresh-{restore}")));
        let state = app.state::<AppState>();
        let service = state.service().unwrap();
        wait_for(|| service.scheduler().is_ok());
        let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
        assert_eq!(root.index_copy.unwrap().editions, 1);
        let args = if restore {
            json!({"rootId":root.id})
        } else {
            // 用本地规则确认释放待决时也会补排。直接入库避免规则编辑命令提前排任务。
            service
                .db
                .write(|tx| {
                    Ok(tx.execute_batch(
                        "INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at)
                     SELECT id,'评分样本','rating','9','manual',0 FROM roots",
                    )?)
                })
                .unwrap();
            json!({"rootId":root.id,"restore":false})
        };
        let job: JobId = call(&window, "roots_restore_index", json!({"args":args}));
        wait_for(|| {
            service
                .db
                .read(|c| {
                    Ok(
                        c.query_row("SELECT state='done' FROM jobs WHERE id=?1", [job.0], |r| {
                            r.get(0)
                        })?,
                    )
                })
                .unwrap()
        });
        let new_rating = if restore { 8 } else { 9 };
        wait_for(|| {
            service.db.read(|c| Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM works w JOIN editions e ON e.work_id=w.id
                               WHERE e.name='新合成作品' AND w.rating=?1 AND w.rating_source='folder')",
                [new_rating], |r| r.get(0),
            )?)).unwrap()
        });
        let (rated, hashed, confirmed) = service
            .db
            .read(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM works WHERE rating=7 AND rating_source='manual'),
                    EXISTS(SELECT 1 FROM jobs j JOIN editions e ON j.target_id=e.id
                           WHERE j.kind='fingerprint' AND e.name='合成作品'),
                    EXISTS(SELECT 1 FROM work_tags t JOIN tags ON t.tag_id=tags.id
                           WHERE tags.name='合成确认标签' AND t.source='folder' AND t.confirmed=1)",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!((rated, hashed, confirmed), (restore, !restore, restore));
        state.shutdown();
    }
}

#[cfg(windows)]
#[test]
fn disabling_index_copy_before_publish_lock_discards_temp() {
    check_index_copy_close_at_publish(false);
}

#[cfg(windows)]
#[test]
fn disabling_index_copy_after_publish_lock_waits_for_rename() {
    check_index_copy_close_at_publish(true);
}

#[cfg(windows)]
fn check_index_copy_close_at_publish(hold_read_lock: bool) {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic");
    fs::create_dir(&library).unwrap();
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    call::<RootDto>(&window, "roots_add", json!({"args":{"path":library}}));

    let temporary = library.join(".benzi/index.json.gz.tmp");
    let pending_file = temporary.clone();
    let (blocked, blocked_rx) = mpsc::channel();
    let (resume, resume_rx) = mpsc::channel();
    let resume_rx = std::sync::Mutex::new(resume_rx);
    assert!(service
        .copies
        .publish_hook
        .set(Box::new(move |locked| {
            if locked == hold_read_lock && pending_file.is_file() {
                blocked.send(()).unwrap();
                resume_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(BACKGROUND_TIMEOUT)
                    .unwrap();
            }
        }))
        .is_ok());

    let mut settings: Settings = call(&window, "settings_get", json!({}));
    settings.library_index_copy = Some(true);
    call::<Settings>(&window, "settings_set", json!({"args":settings}));
    blocked_rx.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    settings.library_index_copy = Some(false);
    let (closed, closed_rx) = mpsc::channel();
    let closing_service = service.clone();
    let index = library.join(".benzi/index.json.gz");
    let published = index.clone();
    let close = thread::spawn(move || {
        let settings = closing_service.settings_set(settings, false);
        closed.send((settings, published.is_file())).unwrap();
    });
    let closed_before_resume = if hold_read_lock {
        // 设置事务已经提交，关闭请求仍在等待发布闸。
        wait_for(|| {
            !service
                .db
                .read(benzi_core::db::repo::settings::get)
                .unwrap()
                .library_index_copy
        });
        closed_rx.recv_timeout(Duration::from_millis(250))
    } else {
        closed_rx.recv_timeout(Duration::from_secs(3))
    };
    resume.send(()).unwrap();
    close.join().unwrap();
    let (disabled, published_at_close) = if hold_read_lock {
        assert!(matches!(
            closed_before_resume,
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        closed_rx.recv_timeout(BACKGROUND_TIMEOUT).unwrap()
    } else {
        closed_before_resume.unwrap()
    };
    assert_eq!(disabled.unwrap().library_index_copy, Some(false));
    assert_eq!(published_at_close, hold_read_lock);
    state.shutdown();
    assert!(!temporary.exists());
    assert_eq!(index.is_file(), hold_read_lock);
}

#[cfg(windows)]
fn seed_synthetic_index_copy(temp: &Path, library: &Path) {
    use benzi_core::db::repo::{settings, RootId};

    let db = LibraryDb::open(temp.join("seed")).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(serial,last_seen_at) VALUES(1,0);
             INSERT INTO roots(volume_id,rel_path,display_name,added_at)
             VALUES(1,'','合成根',0);",
        )?;
        let mut opts = settings::get(tx)?;
        opts.library_index_copy = true;
        settings::set(tx, &opts, 0)
    })
    .unwrap();
    benzi_core::index_copy::save(&db, RootId(1), library).unwrap();
}

#[cfg(windows)]
#[test]
fn roots_list_reports_undecided_copies_until_answer_is_queued() {
    let temp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    wait_for(|| scheduler.summary().unwrap().paused);

    for restore in [true, false] {
        let fixture = temp.path().join(format!("copy-{restore}"));
        let library = fixture.join("synthetic");
        fs::create_dir_all(&library).unwrap();
        seed_synthetic_index_copy(&fixture, &library);
        let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
        let expected = root.index_copy.unwrap();
        let listed_root = || {
            call::<Vec<RootDto>>(&window, "roots_list", json!({}))
                .into_iter()
                .find(|listed| listed.id == root.id)
                .unwrap()
        };
        if restore {
            // 新登记的摘要已经持久化，列表无需再读取副本文件。
            fs::remove_file(library.join(".benzi/index.json.gz")).unwrap();
        } else {
            // 模拟升级时仍有旧版待决标记的根目录。
            let id = root.id.0;
            service
                .db
                .write(move |tx| {
                    tx.execute(
                        "UPDATE settings SET value='true' WHERE key='index.pending.'||?1",
                        [id],
                    )?;
                    Ok(())
                })
                .unwrap();
        }
        let listed = listed_root();
        assert!(listed.index_copy.is_none());
        let pending = listed.pending_index_copy.unwrap();
        assert_eq!(
            (pending.written_at, pending.works, pending.editions),
            (expected.written_at, expected.works, expected.editions),
        );
        let _: JobId = call(
            &window,
            "roots_restore_index",
            json!({"args":{"rootId":root.id,"restore":restore}}),
        );
        assert!(listed_root().pending_index_copy.is_none());
        let id = benzi_core::db::repo::RootId(root.id.0);
        assert!(service
            .db
            .read(|c| benzi_core::index_copy::pending(c, id))
            .unwrap());
    }
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn missing_selected_index_copy_releases_fingerprints_and_folder_rules() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic");
    let work = library.join("合成分组/合成作品");
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("page.bmp"), synthetic_bmp()).unwrap();
    seed_synthetic_index_copy(temp.path(), &library);
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
    assert!(root.index_copy.is_some());
    let root_id = benzi_core::db::repo::RootId(root.id.0);
    wait_for(|| {
        service
            .db
            .read(|c| Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind='scan_full' AND target_id=?1 AND state='done')",
                [root_id],
                |r| r.get(0),
            )?))
            .unwrap()
    });
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    wait_for(|| scheduler.summary().unwrap().paused);
    service
        .db
        .write(move |tx| {
            assert!(benzi_core::index_copy::pending(tx, root_id)?);
            let deferred: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM editions WHERE root_id=?1 AND fp IS NULL)
                 AND NOT EXISTS(SELECT 1 FROM jobs WHERE kind IN ('fingerprint','apply_folder_rules'))",
                [root_id],
                |r| r.get(0),
            )?;
            assert!(deferred);
            tx.execute(
                "INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at)
                 VALUES(?1,'合成分组','rating','9','manual',0)",
                [root_id],
            )?;
            Ok(())
        })
        .unwrap();
    let job: JobId = call(
        &window,
        "roots_restore_index",
        json!({"args":{"rootId":root.id}}),
    );
    fs::remove_file(library.join(".benzi/index.json.gz")).unwrap();
    scheduler.set_paused(false);
    wait_for(|| {
        service.db.read(|c| {
            let continued: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND attempts>0 AND last_error='not_found')
                 AND EXISTS(SELECT 1 FROM editions WHERE root_id=?2 AND fp IS NOT NULL)
                 AND EXISTS(SELECT 1 FROM works WHERE rating=9 AND rating_source='folder')",
                (job.0, root_id),
                |r| r.get(0),
            )?;
            Ok(continued && !benzi_core::index_copy::pending(c, root_id)?)
        }).unwrap()
    });
    let listed: Vec<RootDto> = call(&window, "roots_list", json!({}));
    assert_eq!(listed[0].index_copy_protected, Some(true));
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn corrupt_index_copy_is_visible_and_preserved() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic");
    fs::create_dir_all(library.join(".benzi")).unwrap();
    let file = library.join(".benzi/index.json.gz");
    fs::write(&file, b"broken").unwrap();
    let (app, window) = open_app(&temp.path().join("data"));
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
    assert_eq!(root.index_copy_protected, Some(true));
    let listed: Vec<RootDto> = call(&window, "roots_list", json!({}));
    assert_eq!(listed[0].index_copy_protected, Some(true));
    app.state::<AppState>().shutdown();
    assert_eq!(fs::read(&file).unwrap(), b"broken");
}

#[cfg(windows)]
#[test]
fn failed_first_scan_releases_pending_index_copy() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic");
    fs::create_dir(&library).unwrap();
    seed_synthetic_index_copy(temp.path(), &library);
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    wait_for(|| scheduler.summary().unwrap().paused);
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":library}}));
    assert!(root.index_copy.is_some());
    let root_id = benzi_core::db::repo::RootId(root.id.0);
    assert!(service
        .db
        .read(|c| benzi_core::index_copy::pending(c, root_id))
        .unwrap());
    service.stop_watching(root_id).unwrap();
    fs::rename(&library, temp.path().join("missing-root")).unwrap();
    scheduler.set_paused(false);
    wait_for(|| {
        service.db.read(|c| {
            let rules_queued: bool = c.query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind='apply_folder_rules' AND target_id=?1)",
                [root_id],
                |r| r.get(0),
            )?;
            Ok(rules_queued && !benzi_core::index_copy::pending(c, root_id)?)
        }).unwrap()
    });
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn queries_multiple_works_and_keeps_card_status_when_only_root_is_unavailable() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let data = temp.path().join("data");
    for i in 0..6 {
        let book = library.join(format!("合成作品 {i}"));
        fs::create_dir_all(&book).unwrap();
        fs::write(book.join("page.bmp"), synthetic_bmp()).unwrap();
    }

    let (app, window) = open_app(&data);
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args": {"path": library}}));
    wait_for(|| {
        let roots: Vec<RootDto> = call(&window, "roots_list", json!({}));
        roots[0].last_full_scan_at.is_some()
    });
    let mut query = query_body();
    query["args"]["sort"] = json!("title");
    query["args"]["descending"] = json!(false);
    let query_ids = |body| call::<LibraryQueryResult>(&window, "library_query", body).ids;
    let ids = query_ids(query.clone());
    let [first, second, third, fourth, fifth, alternate] = ids.try_into().unwrap();
    service
        .db
        .write(move |tx| {
            tx.execute(
                "UPDATE editions SET work_id=?1 WHERE work_id=?2",
                [first.0, alternate.0],
            )?;
            tx.execute("DELETE FROM works WHERE id=?1", [alternate.0])?;
            Ok(())
        })
        .unwrap();
    let live = [first, second, third, fourth, fifth];
    let cards_body = json!({"args": {"ids": live}});
    let cards: Vec<WorkCard> = call(&window, "library_cards", cards_body.clone());
    assert_eq!(cards.len(), 5);
    let detail: WorkDetail = call(&window, "work_get", json!({"args": {"workId": first}}));
    assert_eq!(detail.editions.len(), 2);

    query["args"]["sort"] = json!("random");
    query["args"]["randomSeed"] = json!(713);
    let random = query_ids(query.clone());
    assert_eq!(random, query_ids(query.clone()));
    assert!(live.iter().all(|id| random.contains(id)));
    query["args"]["randomSeed"] = json!(2741);
    assert_ne!(random, query_ids(query.clone()));

    for (id, rating) in [(fourth, 3), (second, 9)] {
        call::<()>(
            &window,
            "work_set_rating",
            json!({"args": {"workId": id, "rating": rating}}),
        );
    }
    for (card, time) in [(&cards[0], 20), (&cards[2], 10)] {
        let id = card.primary_edition_id;
        call::<()>(
            &window,
            "progress_set",
            json!({"args": {"editionId": id, "page": 0}}),
        );
        service
            .db
            .write(move |tx| {
                tx.execute(
                    "UPDATE progress SET updated_at=?1 WHERE edition_id=?2",
                    (time, id.0),
                )?;
                Ok(())
            })
            .unwrap();
    }
    for (sort, low, high) in [("rating", fourth, second), ("last_read", third, first)] {
        query["args"]["sort"] = json!(sort);
        query["args"]["descending"] = json!(false);
        assert_eq!(query_ids(query.clone())[..2], [low, high]);
        query["args"]["descending"] = json!(true);
        assert_eq!(query_ids(query.clone())[..2], [high, low]);
    }

    let add_tag = |work, name| {
        call::<WorkTagDto>(
            &window,
            "work_add_tag",
            json!({"args": {"workId": work, "namespace": "personal", "name": name}}),
        )
        .tag
        .id
    };
    let tag_a = add_tag(first, "合成甲");
    let tag_b = add_tag(first, "合成乙");
    assert_eq!(add_tag(second, "合成甲"), tag_a);
    assert_eq!(add_tag(third, "合成乙"), tag_b);
    query["args"]["includeTags"] = json!([tag_a, tag_b]);
    assert_eq!(query_ids(query), [first]);

    service
        .stop_watching(benzi_core::db::repo::RootId(root.id.0))
        .unwrap();
    // Windows 上正在读取作品的后台任务可能阻止目录改名。
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    wait_for(|| {
        let summary = scheduler.summary().unwrap();
        summary.paused && summary.running == 0
    });
    fs::rename(&library, temp.path().join("unavailable")).unwrap();
    service.monitor().unwrap().check_now().unwrap();
    let roots: Vec<RootDto> = call(&window, "roots_list", json!({}));
    assert!(!roots[0].online);
    let volumes: Vec<VolumeDto> = call(&window, "volumes_list", json!({}));
    assert!(volumes.iter().any(|v| v.id == root.volume_id && v.online));
    let cards: Vec<WorkCard> = call(&window, "library_cards", cards_body);
    assert_eq!(cards.len(), 5);
    assert!(cards.iter().all(|card| card.status == EditionStatus::Ok));
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn root_removal_cancels_a_job_claimed_after_the_running_list_and_clears_failed_marks() {
    use benzi_core::db::repo::RootId as DbRootId;

    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    fs::create_dir(&library).unwrap();
    let (app, window) = open_app(&temp.path().join("data"));
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    let root: RootDto = call(&window, "roots_add", json!({"args": {"path": library}}));
    let root = DbRootId(root.id.0);
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER synthetic_delete_failure BEFORE DELETE ON roots
                          BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(service.remove_root(root, || {}).is_err());
    assert!(!service.removing_roots.lock().unwrap().contains(&root));
    service
        .db
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER synthetic_delete_failure;")?;
            Ok(())
        })
        .unwrap();

    let job: DbJobId = service
        .db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM jobs WHERE kind='scan_full' AND target_id=?1",
                [root],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    let load_job = || {
        service
            .db
            .read(|conn| jobs::get(conn, job))
            .unwrap()
            .unwrap()
    };
    service
        .remove_root(root, || {
            assert!(service.removing_roots.lock().unwrap().contains(&root));
            assert_eq!(load_job().state, jobs::JobState::Queued);
            scheduler.set_paused(false);
            wait_for(|| load_job().state == jobs::JobState::Cancelled);
            let cancelled = load_job();
            assert!(cancelled.started_at.is_some());
            assert_eq!(cancelled.attempts, 0);
            let written = service
                .db
                .read(|conn| {
                    Ok(conn.query_row(
                        "SELECT (SELECT count(*) FROM scan_runs) + (SELECT count(*) FROM dirs)
                    + (SELECT count(*) FROM editions) + (SELECT count(*) FROM works)",
                        [],
                        |r| r.get::<_, i64>(0),
                    )?)
                })
                .unwrap();
            assert_eq!(written, 0);
        })
        .unwrap();
    assert!(!service.removing_roots.lock().unwrap().contains(&root));
    assert_eq!(load_job().state, jobs::JobState::Cancelled);
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn root_add_succeeds_after_manifest_failures_and_next_add_repairs_it() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let first = temp.path().join("synthetic-first");
    let second = temp.path().join("synthetic-second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let state = AppState::open(app_config(&data), |_| {}).unwrap();
    let service = state.service().unwrap();
    let (_app, window) = mock_app(state);
    let add = |path: &Path| call::<RootDto>(&window, "roots_add", json!({"args": {"path": path}}));
    let manifest = data.join("roots.json");

    assert!(manifest.is_file());
    service.roots_gate.lock().unwrap().write_failures = 2;
    let first_root = add(&first);
    {
        let manifest = service.roots_gate.lock().unwrap();
        assert!(manifest.is_pending());
        assert_eq!(manifest.write_failures, 0);
    }
    assert!(manifest_entries(&manifest).is_none());
    let roots = call::<Vec<RootDto>>(&window, "roots_list", json!({}));
    assert_eq!(
        roots.iter().map(|root| root.id).collect::<Vec<_>>(),
        [first_root.id]
    );

    service.roots_gate.lock().unwrap().write_failures = 1;
    add(&second);
    assert!(!service.roots_gate.lock().unwrap().is_pending());
    let registered = manifest_entries(&manifest).unwrap();
    let paths: Vec<_> = registered.into_iter().map(|root| root.path).collect();
    assert_eq!(
        paths,
        [
            first.canonicalize().unwrap(),
            second.canonicalize().unwrap()
        ]
    );
}

#[cfg(windows)]
#[test]
fn startup_upgrades_legacy_roots_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("synthetic-root");
    fs::create_dir(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let manifest = data.join("roots.json");
    {
        let state = AppState::open(app_config(&data), |_| {}).unwrap();
        state
            .service()
            .unwrap()
            .roots_add(AddRootArgs {
                path: path_string(&root).unwrap(),
            })
            .unwrap();
    }
    let (_, rel_path) = benzi_platform::split_volume_path(&root).unwrap();
    let serial = benzi_platform::volume_of(&root).unwrap().serial;
    fs::write(&manifest, serde_json::to_vec(&[&root]).unwrap()).unwrap();
    let state = AppState::open(app_config(&data), |_| {}).unwrap();
    assert!(state.service().is_ok());
    let registered: Value = serde_json::from_slice(&fs::read(manifest).unwrap()).unwrap();
    assert_eq!(
        registered,
        json!({"formatVersion":1,"roots":[{"path": root, "volumeSerial": serial, "relPath": rel_path}]})
    );
}

#[cfg(windows)]
#[test]
fn edition_reveal_passes_verified_folder_and_archive_to_explorer() {
    use benzi_platform::MountedVolume;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    };

    struct Probe {
        mount: PathBuf,
        online: AtomicBool,
    }

    impl VolumeProbe for Probe {
        fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
            let volumes = self.online.load(Ordering::Relaxed).then(|| MountedVolume {
                mount: self.mount.clone(),
                serial: 42,
            });
            Ok(MountedVolumes {
                volumes: volumes.into_iter().collect(),
                skipped: vec![],
            })
        }

        fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
            panic!("显示版本只应按序列号查询挂载点");
        }
    }

    static ARGUMENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic-library");
    let folder = library.join("合成, 文件夹");
    let archive = library.join("合成 压缩包.cbz");
    fs::create_dir_all(&folder).unwrap();
    // 空 ZIP 的中央目录结束记录，命令无需打开或解压它。
    let mut zip = [0; 22];
    zip[..4].copy_from_slice(b"PK\x05\x06");
    fs::write(&archive, zip).unwrap();
    let (mount, root_rel) =
        benzi_platform::split_volume_path(&library.canonicalize().unwrap()).unwrap();
    let probe = Arc::new(Probe {
        mount,
        online: AtomicBool::new(true),
    });
    let mut config = app_config(&temp.path().join("data"));
    let protected = temp.path().join("configured");
    fs::create_dir(&protected).unwrap();
    config.library = Some(protected.clone());
    let mut state = AppState::open_with_probe(config, |_| {}, probe.clone()).unwrap();
    state.explorer_launcher = Some(|arg| {
        ARGUMENTS.lock().unwrap().push(arg.to_owned());
        Ok(())
    });
    let service = state.service().unwrap();
    service
        .db
        .write(move |tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,42,0);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES (1,'合成作品','合成作品',0,0);",
            )?;
            tx.execute(
                "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES (1,1,?1,'合成根',0)",
                [root_rel],
            )?;
            tx.execute_batch(
                "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,
                                      mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                 VALUES (1,1,1,'合成, 文件夹','合成文件夹','folder',0,0,0,0,0,0),
                        (2,1,1,'合成 压缩包.cbz','合成压缩包','cbz',22,0,0,0,0,0);",
            )?;
            Ok(())
        })
        .unwrap();
    let (_app, window) = mock_app(state);
    let body = |id| json!({"args": {"editionId": id}});
    for (id, target) in [(1, &folder), (2, &archive)] {
        let canonical = target.canonicalize().unwrap();
        let expected = canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        call::<()>(&window, "edition_reveal", body(id));
        assert_eq!(
            ARGUMENTS.lock().unwrap().pop().unwrap(),
            format!("/select,\"{expected}\"")
        );
    }

    let image = folder.join("page.bmp");
    fs::write(&image, synthetic_bmp()).unwrap();
    let page = json!({"args":{"editionId":1,"page":0}});
    call::<()>(&window, "pages_reveal", page.clone());
    assert_eq!(
        ARGUMENTS.lock().unwrap().pop().unwrap(),
        format!(
            "/select,\"{}\"",
            crate::paths::display_path(&image.canonicalize().unwrap())
        )
    );
    let info = call::<benzi_ipc::PageInfo>(&window, "pages_info", page);
    assert_eq!(info.format, benzi_ipc::PageFormat::Bmp);
    assert_eq!(info.bytes, synthetic_bmp().len() as u64);
    let copy = |dir: &Path| json!({"args":{"editionId":1,"page":0,"dir":dir}});
    for dir in [&library, &folder, &protected] {
        assert_eq!(
            fail(&window, "pages_copy_to", copy(dir)),
            benzi_ipc::ErrorCode::TargetInLibrary
        );
    }
    let copied = call::<benzi_ipc::PageCopyResult>(&window, "pages_copy_to", copy(temp.path()));
    assert_eq!(fs::read(copied.path).unwrap(), synthetic_bmp());

    probe.online.store(false, Ordering::Relaxed);
    assert_eq!(
        fail(&window, "edition_reveal", body(1)),
        benzi_ipc::ErrorCode::LibraryOffline
    );
    probe.online.store(true, Ordering::Relaxed);
    fs::remove_file(&archive).unwrap();
    assert_eq!(
        fail(&window, "edition_reveal", body(2)),
        benzi_ipc::ErrorCode::NotFound
    );
    service
        .db
        .write(|tx| {
            tx.execute("UPDATE editions SET rel_path='../data' WHERE id=1", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        fail(&window, "edition_reveal", body(1)),
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    assert_eq!(
        fail(&window, "edition_reveal", body(3)),
        benzi_ipc::ErrorCode::NotFound
    );
    assert!(ARGUMENTS.lock().unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn page_probe_reports_image_and_resolution_errors_through_ipc() {
    use benzi_platform::MountedVolume;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Probe {
        mount: PathBuf,
        online: AtomicBool,
    }

    impl VolumeProbe for Probe {
        fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
            let volumes = self.online.load(Ordering::Relaxed).then(|| MountedVolume {
                mount: self.mount.clone(),
                serial: 42,
            });
            Ok(MountedVolumes {
                volumes: volumes.into_iter().collect(),
                skipped: vec![],
            })
        }

        fn volume_of(&self, path: &Path) -> Result<VolumeInfo, PlatformError> {
            assert_eq!(path, self.mount);
            Ok(VolumeInfo {
                mount: self.mount.clone(),
                serial: 42,
                guid_path: None,
                label: None,
                fs_name: None,
                bus_type: benzi_platform::BusType::Unknown,
                seek_penalty: None,
            })
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("synthetic-library");
    let component = "合成読頁".repeat(24);
    let book = format!("{component}/{component}/{component}");
    let folder = library.join(&book);
    assert!(folder.as_os_str().to_string_lossy().encode_utf16().count() > 260);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("01.bmp"), synthetic_bmp()).unwrap();
    fs::write(folder.join("02.bmp"), b"BM").unwrap();
    let (mount, root_rel) =
        benzi_platform::split_volume_path(&library.canonicalize().unwrap()).unwrap();
    let probe = Arc::new(Probe {
        mount,
        online: AtomicBool::new(true),
    });
    let state =
        AppState::open_with_probe(app_config(&temp.path().join("data")), |_| {}, probe.clone())
            .unwrap();
    let service = state.service().unwrap();
    service
        .db
        .write(move |tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,42,0);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES (1,'Synthetic','synthetic',0,0);",
            )?;
            tx.execute(
                "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,?1,'Synthetic',0)",
                [root_rel],
            )?;
            tx.execute(
                "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,
                                  mtime_ns,page_count,added_at,updated_at,seen_scan_id)
             VALUES (1,1,1,?1,'Synthetic','folder',100,0,2,0,0,0),
                    (2,1,1,'../outside','Synthetic outside','folder',100,0,2,0,0,0);",
                [book],
            )?;
            Ok(())
        })
        .unwrap();
    service.db.write(|tx| {
        tx.execute_batch("INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned) VALUES (1,0,10000,0,1,1,2,1);")?;
        Ok(())
    }).unwrap();
    let (app, window) = mock_app(state);
    app.state::<AppState>().start();
    wait_for(|| service.scheduler().is_ok());
    let page_probe = |id, index| {
        call::<Option<ErrorCode>>(
            &window,
            "page_probe",
            json!({"args": {"editionId": id, "index": index}}),
        )
    };
    assert_eq!(page_probe(1, 0), None);
    assert_eq!(page_probe(1, 1), Some(ErrorCode::CorruptFile));
    assert_eq!(page_probe(1, 2), Some(ErrorCode::InvalidArgument));
    assert_eq!(page_probe(1, -1), Some(ErrorCode::InvalidArgument));
    assert_eq!(
        page_probe(1, i64::from(u32::MAX) + 1),
        Some(ErrorCode::InvalidArgument)
    );
    assert_eq!(page_probe(2, 0), Some(ErrorCode::PathNotAllowed));
    assert_eq!(page_probe(3, 0), Some(ErrorCode::NotFound));
    let root_reason = || call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0].offline_reason;
    let history = || {
        call::<HistoryPage>(
            &window,
            "history_list",
            json!({"args": {"before": null, "limit": 10}}),
        )
        .entries
        .remove(0)
    };
    let assert_history = |expected| {
        let entry = history();
        assert_eq!(entry.unavailable, expected);
        assert_eq!(entry.available, expected.is_none());
    };
    assert_eq!(root_reason(), None);
    assert_history(None);

    let reader = json!({"args": {"editionId": 1}});
    service
        .stop_watching(benzi_core::db::repo::RootId(1))
        .unwrap();
    fs::rename(&library, temp.path().join("synthetic-renamed")).unwrap();
    service.monitor().unwrap().check_now().unwrap();
    assert_eq!(
        fail(&window, "edition_open", reader.clone()),
        ErrorCode::RootMissing
    );
    assert_eq!(page_probe(1, 0), Some(ErrorCode::RootMissing));
    assert_eq!(root_reason(), Some(RootOfflineReason::RootMissing));
    assert_history(Some(HistoryUnavailable::RootMissing));
    fs::write(&library, b"synthetic non-directory").unwrap();
    assert_eq!(page_probe(1, 0), Some(ErrorCode::RootMissing));
    let context = crate::protocol::Context(service.clone());
    for route in ["page/1/0", "cover/1", "thumb/1/0/128"] {
        let url = format!("http://benzi.localhost/{route}?v=0123456789abcdef");
        let response = protocol::handle(protocol::parse("GET", &url).unwrap(), &context);
        assert_eq!(response.status, 404);
        assert!(response
            .headers
            .contains(&("X-Benzi-Error".into(), "root_missing".into())));
    }
    let full: JobId = call(
        &window,
        "roots_rescan",
        json!({"args":{"rootId":1,"mode":"full"}}),
    );
    wait_for(|| {
        service
            .db
            .read(|conn| {
                Ok(jobs::get(conn, DbJobId(full.0))?.is_some_and(|job| {
                    job.state == jobs::JobState::Queued
                        && job.last_error == Some(CoreCode::RootMissing)
                        && job.attempts == 0
                }))
            })
            .unwrap()
    });

    probe.online.store(false, Ordering::Relaxed);
    service.monitor().unwrap().check_now().unwrap();
    assert_eq!(
        fail(&window, "edition_open", reader),
        ErrorCode::LibraryOffline
    );
    assert_eq!(page_probe(1, 0), Some(ErrorCode::LibraryOffline));
    assert_eq!(root_reason(), Some(RootOfflineReason::VolumeOffline));
    assert_history(Some(HistoryUnavailable::VolumeOffline));
    service
        .db
        .write(|tx| {
            tx.execute("UPDATE editions SET status='missing' WHERE id=1", [])?;
            Ok(())
        })
        .unwrap();
    assert_history(Some(HistoryUnavailable::Missing));
    app.state::<AppState>().shutdown();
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
        24
    );
    assert!(call::<Vec<RootDto>>(&window, "roots_list", json!({})).is_empty());
    assert_eq!(
        fail(&window, "roots_add", json!({"args": {"path": temp.path()}})),
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    let add = json!({"args": {"path": library}});
    let root: RootDto = call(&window, "roots_add", add.clone());
    assert!(root.online);
    let manifest = service.data_dir.join("roots.json");
    let registered = || manifest_entries(&manifest).unwrap();
    let entries = registered();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, library.canonicalize().unwrap());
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
    let saved = call::<CollectionArgs>(
        &window,
        "collections_create",
        json!({"args":{"name":"合成合集","query":query["args"]}}),
    );
    let rows = call::<Vec<SmartCollection>>(&window, "collections_list", json!({}));
    assert_eq!(rows.len(), 4);
    let collection = rows.iter().find(|row| row.id == saved.id).unwrap();
    assert_eq!(collection.preview_covers.as_ref().unwrap().len(), 1);
    assert_eq!(collection.count, result.total);
    call::<()>(
        &window,
        "collections_update",
        json!({"args":{"id":saved.id,"name":"改名"}}),
    );
    call::<()>(
        &window,
        "collections_move",
        json!({"args":{"id":saved.id,"position":0}}),
    );
    call::<()>(
        &window,
        "collections_delete",
        json!({"args":{"id":saved.id}}),
    );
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
        fail(&window, "work_set_rating", rating(json!(8.25))),
        benzi_ipc::ErrorCode::InvalidArgument
    );
    for (score, counts) in [
        (5, [0, 0, 0]),
        (6, [1, 0, 0]),
        (7, [1, 0, 0]),
        (8, [0, 1, 0]),
        (9, [0, 1, 0]),
        (10, [0, 0, 1]),
    ] {
        call::<()>(&window, "work_set_rating", rating(json!(score)));
        let rows = call::<Vec<SmartCollection>>(&window, "collections_list", json!({}));
        assert_eq!(rows.iter().map(|row| row.count).collect::<Vec<_>>(), counts);
    }
    call::<()>(&window, "work_set_rating", rating(json!(9)));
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
    query["args"]["ratingMin"] = json!(9);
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

    let save_notes = |notes: Value| {
        call::<WorkNotesDto>(
            &window,
            "work_set_notes",
            json!({"args":{"workId":work,"notes":notes}}),
        )
    };
    let saved = save_notes(json!("第一行\r\n第二行"));
    assert_eq!(saved.notes.as_deref(), Some("第一行\n第二行"));
    assert!(saved.notes_updated_at.is_some());
    let detail_body = json!({"args": {"workId": work}});
    let detail: WorkDetail = call(&window, "work_get", detail_body.clone());
    assert_eq!(detail.card.rating, Some(9));
    assert_eq!(detail.notes, saved.notes);
    assert_eq!(detail.notes_updated_at, saved.notes_updated_at);
    let cleared = save_notes(Value::Null);
    assert_eq!((cleared.notes, cleared.notes_updated_at), (None, None));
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
    // 扫描完成后文件夹指纹仍在后台计算。等版本号稳定再比较历史和卡片的封面。
    wait_for(|| {
        service
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT fp IS NOT NULL FROM editions WHERE id=?1",
                    [edition.0],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .unwrap()
    });
    // 对比视图的预览只取页数，不写阅读会话和阅读记录。
    let preview: OpenEditionResult = call(&window, "edition_preview", open_body.clone());
    assert_eq!((preview.page_count, preview.start_page), (1, 0));
    let sessions = service
        .db
        .read(|conn| {
            Ok(
                conn.query_row("SELECT COUNT(*) FROM reading_sessions", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(sessions, 0);
    let reading: OpenEditionResult = call(&window, "edition_open", open_body.clone());
    assert_eq!(reading.work_id, Some(work));
    assert_eq!((reading.page_count, reading.start_page), (1, 0));
    call::<()>(
        &window,
        "progress_set",
        json!({"args": {"editionId": edition, "page": 0}}),
    );
    let ready = call::<Vec<WorkCard>>(&window, "library_cards", cards_body.clone());
    assert_eq!(ready[0].progress_page, Some(0));
    // 固定会话的时长，无需等待心跳。
    service
        .db
        .write(move |tx| {
            assert_eq!(
                tx.execute(
                    "UPDATE reading_sessions SET started_at=ended_at-10000 WHERE edition_id=?1",
                    [edition.0],
                )?,
                1
            );
            Ok(())
        })
        .unwrap();
    let history_args = json!({"args": {"before": null, "limit": 50}});
    let history: HistoryPage = call(&window, "history_list", history_args.clone());
    assert_eq!(history.entries.len(), 1);
    let entry = &history.entries[0];
    assert_eq!(
        (entry.work_id, entry.edition_id, entry.pages_turned),
        (work, edition, 0)
    );
    assert_eq!(
        entry.cover_rev.as_deref(),
        Some(ready[0].cover_rev.as_str())
    );
    assert!(entry.available);
    assert!(history.next.is_none());

    let context = crate::protocol::Context(service.clone());
    let page_url = format!(
        "http://benzi.localhost/page/{}/0?v={}",
        edition.0, reading.rev
    );
    let response = protocol::handle(protocol::parse("GET", &page_url).unwrap(), &context);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, bmp);
    let thumb = |rev: &str, cache: &str| {
        let url = format!("http://benzi.localhost/thumb/{}/0/192?v={rev}", edition.0);
        let response = protocol::handle(protocol::parse("GET", &url).unwrap(), &context);
        assert_eq!(response.status, 200);
        assert_eq!(&response.body[8..12], b"WEBP");
        assert!(response
            .headers
            .contains(&("Cache-Control".into(), cache.into())));
    };
    thumb(&reading.rev, "public, max-age=31536000, immutable");
    let core_edition = benzi_core::db::repo::EditionId(edition.0);
    let (_, source) = service.edition_now(core_edition).unwrap().unwrap();
    let location = service.edition_location(&source).unwrap();
    assert_eq!(
        protocol::ProtocolContext::page_thumb(
            &context,
            &source,
            &location,
            core_edition,
            0,
            192,
            Instant::now(),
        ),
        Err(benzi_core::error::ErrorCode::Timeout)
    );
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
    let after_settings = call::<Vec<WorkCard>>(&window, "library_cards", cards_body.clone());
    assert_ne!(after_settings[0].cover_rev, ready[0].cover_rev);
    thumb(&reading.rev, "no-store");
    thumb(
        &after_settings[0].cover_rev,
        "public, max-age=31536000, immutable",
    );
    let updated_history: HistoryPage = call(&window, "history_list", history_args.clone());
    assert_eq!(
        updated_history.entries[0].cover_rev.as_deref(),
        Some(after_settings[0].cover_rev.as_str())
    );
    call::<()>(
        &window,
        "history_delete",
        json!({"args": {"sessionIds": [entry.session_id, -1]}}),
    );
    assert!(
        call::<HistoryPage>(&window, "history_list", history_args.clone())
            .entries
            .is_empty()
    );
    call::<()>(
        &window,
        "progress_set",
        json!({"args": {"editionId": edition, "page": 0}}),
    );
    let session_count = || {
        service
            .db
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT count(*) FROM reading_sessions", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                )
            })
            .unwrap()
    };
    assert_eq!(session_count(), 1);
    call::<()>(&window, "history_clear", json!({}));
    assert_eq!(session_count(), 0);
    assert_eq!(
        call::<Vec<WorkCard>>(&window, "library_cards", cards_body)[0].progress_page,
        Some(0)
    );
    settings.thumb_size = 1025;
    assert_eq!(
        fail(&window, "settings_set", json!({"args": settings})),
        benzi_ipc::ErrorCode::InvalidArgument
    );

    assert!(call::<Vec<FolderNodeDto>>(
        &window,
        "folders_list",
        json!({"args": {"rootId": root.id, "parent": null}}),
    )
    .is_empty());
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
        benzi_ipc::ErrorCode::RootMissing
    );
    let cached = protocol::handle(protocol::parse("GET", &cover_url).unwrap(), &context);
    assert_eq!(cached.status, 200);
    // 模拟迁移时离线版本已有首页广告标记，旧首图缓存不能作为回退封面。
    service.db.write(move |tx| {
        tx.execute("UPDATE editions SET page_count=2 WHERE id=?", [core_edition])?;
        tx.execute("INSERT INTO page_marks (edition_id,page_index,kind,source,created_at) VALUES(?,0,'ad','auto',1)", [core_edition])?;
        Ok(())
    }).unwrap();
    let cached_ad = protocol::handle(protocol::parse("GET", &cover_url).unwrap(), &context);
    assert_ne!(cached_ad.status, 200);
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
    assert!(registered().is_empty());
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", query_body()).total,
        0
    );
    app.state::<AppState>().shutdown();
}

#[test]
fn folder_expandability_matches_visible_ipc_children() {
    let temp = tempfile::tempdir().unwrap();
    let state = AppState::open(app_config(temp.path()), |_| {}).unwrap();
    let service = state.service().unwrap();
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,42,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES (1,1,'synthetic','合成根',0);
                 INSERT INTO dirs(id,root_id,parent_id,rel_path,mtime_ns,kind,seen_scan_id)
                 VALUES (1,1,NULL,'',0,'category',0),
                        (2,1,1,'合成无标题分类',0,'category',0),
                        (3,1,1,'散本',0,'category',0),
                        (4,1,1,'合成有效分类',0,'category',0),
                        (5,1,2,'合成无标题分类/[模拟署名]',0,'other',0),
                        (6,1,3,'散本/[模拟署名] 合成标题',0,'other',0),
                        (7,1,4,'合成有效分类/[模拟署名] 合成标题',0,'other',0),
                        (8,1,1,'合成有规则分类',0,'category',0),
                        (9,1,1,'合成无规则分类',0,'category',0),
                        (10,1,8,'合成有规则分类/合成普通目录',0,'other',0),
                        (11,1,9,'合成无规则分类/合成普通目录',0,'other',0);
                 INSERT INTO folder_rules(root_id,rel_path,meaning,source,updated_at)
                 VALUES (1,'合成有规则分类/合成普通目录','none','manual',0);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES (1,'合成作品','合成作品',0,0);
                 INSERT INTO editions(work_id,root_id,dir_id,rel_path,name,format,size_bytes,
                                      mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                 SELECT 1,1,d.id,d.rel_path || '/' || files.name || '.cbz',files.name,
                        'cbz',0,0,0,0,0,0
                 FROM dirs d CROSS JOIN (SELECT '合成甲' AS name UNION ALL SELECT '合成乙') files
                 WHERE d.id IN (5,6,7);",
            )?;
            Ok(())
        })
        .unwrap();
    let (app, window) = mock_app(state);
    let folders = |parent: Option<&str>| {
        call::<Vec<FolderNodeDto>>(
            &window,
            "folders_list",
            json!({"args": {"rootId": 1, "parent": parent}}),
        )
    };

    let parents = folders(None);
    assert_eq!(parents.len(), 5);
    for (parent, expected_child) in [
        ("合成无标题分类", None),
        ("散本", None),
        ("合成有效分类", Some("[模拟署名] 合成标题")),
        ("合成有规则分类", Some("合成普通目录")),
        ("合成无规则分类", None),
    ] {
        let node = parents.iter().find(|node| node.name == parent).unwrap();
        let children = folders(Some(&node.rel_path));
        assert_eq!(node.has_children, expected_child.is_some(), "{parent}");
        assert_eq!(
            children
                .iter()
                .map(|child| child.name.as_str())
                .collect::<Vec<_>>(),
            expected_child.into_iter().collect::<Vec<_>>(),
            "{parent}"
        );
    }
    app.state::<AppState>().shutdown();
}

#[cfg(windows)]
#[test]
fn series_suggestion_can_be_confirmed_and_used_as_a_library_filter() {
    const SERIES_DIR: &str = "[模拟社团 (模拟画师)] 星轨札记 (01-08)";

    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    for (directory, book) in [
        (SERIES_DIR, "星轨 Vol.2"),
        (SERIES_DIR, "星轨 第3巻"),
        ("合成分类", "单独读本"),
    ] {
        let book = library.join(directory).join(book);
        fs::create_dir_all(&book).unwrap();
        fs::write(book.join("synthetic.bmp"), synthetic_bmp()).unwrap();
    }
    let (app, window) = open_app(&temp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args": {"path": library}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });

    let nodes: Vec<FolderNodeDto> = call(
        &window,
        "folders_list",
        json!({"args": {"rootId": root.id, "parent": null}}),
    );
    let node = nodes
        .into_iter()
        .find(|node| node.name == SERIES_DIR)
        .unwrap();
    let suggestion = node.suggested.unwrap();
    assert!(node.rule.is_none());
    assert_eq!(suggestion.meaning, FolderMeaning::Series);
    assert_eq!(suggestion.value.as_deref(), Some("星轨札记"));
    assert_eq!(
        node.suggested_tags.unwrap(),
        ["circle:模拟社团", "author:模拟画师"]
    );

    call::<JobId>(
        &window,
        "folder_rule_set",
        json!({"args": {
            "rootId": root.id, "relPath": node.rel_path,
            "meaning": suggestion.meaning, "value": suggestion.value,
        }}),
    );
    let facets = || call::<LibraryFacets>(&window, "library_facets", query_body());
    wait_for(|| {
        facets()
            .series
            .iter()
            .any(|series| series.name == "星轨札记")
    });
    let result = facets();
    assert_eq!(result.total, 3);
    let series = result
        .series
        .iter()
        .find(|series| series.name == "星轨札记")
        .unwrap();
    let mut only_series = query_body();
    only_series["args"]["seriesId"] = json!(series.series_id);
    let result: LibraryQueryResult = call(&window, "library_query", only_series);
    assert_eq!(result.total, 2);
    let mut ordinals: Vec<_> = result
        .ids
        .iter()
        .copied()
        .map(|work| {
            let detail: WorkDetail = call(&window, "work_get", json!({"args": {"workId": work}}));
            detail.series[0].ordinal.unwrap() as i64
        })
        .collect();
    ordinals.sort_unstable();
    assert_eq!(ordinals, [2, 3]);

    // 正常数据库上的四条手动系列路由，以及归组后的详情和筛选结果。
    let [first, second] = result.ids.as_slice() else {
        panic!("应有两本合成作品");
    };
    let saved: WorkSeriesDto = call(
        &window,
        "work_set_series",
        json!({"args":{"workId":first,"name":" 手动测试系列 ","ordinal":2.5}}),
    );
    assert_eq!(saved.name, "手动测试系列");
    assert_eq!(saved.ordinal, Some(2.5));
    assert_eq!(saved.source, SeriesSource::Manual);
    let batch: SeriesDto = call(
        &window,
        "works_add_series",
        json!({"args":{"workIds":[second,first,second],"name":saved.name,"autoOrdinal":true}}),
    );
    assert_eq!(batch.series_id, saved.series_id);
    assert_eq!(batch.work_count, 2);
    assert_eq!(batch.preview_covers.as_ref().unwrap().len(), 2);
    let list = || {
        call::<Vec<SeriesDto>>(
            &window,
            "series_list",
            json!({"args":{"query":"测试系列","limit":20}}),
        )
    };
    assert_eq!(list(), [batch]);
    let renamed: SeriesRenameArgs = call(
        &window,
        "series_rename",
        json!({"args":{"seriesId":saved.series_id,"name":" 测试系列新名 "}}),
    );
    assert_eq!(renamed.name, "测试系列新名");
    assert_eq!(list()[0].name, renamed.name);
    let members: Vec<WorkId> = call(
        &window,
        "series_members",
        json!({"args":{"seriesId":saved.series_id}}),
    );
    assert_eq!(members.len(), 2);
    let _: SeriesRenameArgs = call(
        &window,
        "series_rename",
        json!({"args":{"seriesId":saved.series_id,"name":saved.name}}),
    );
    let mut manual_filter = query_body();
    manual_filter["args"]["seriesId"] = json!(saved.series_id);
    assert_eq!(
        call::<LibraryQueryResult>(&window, "library_query", manual_filter).total,
        2
    );
    let second_detail: WorkDetail = call(&window, "work_get", json!({"args":{"workId":second}}));
    let default_cover = list()[0].cover_edition_id;
    let second_edition = second_detail.card.primary_edition_id;
    assert_ne!(default_cover, Some(second_edition));
    call::<()>(
        &window,
        "series_set_cover",
        json!({"args":{"seriesId":saved.series_id,"editionId":second_edition}}),
    );
    assert_eq!(list()[0].cover_edition_id, Some(second_edition));
    call::<()>(
        &window,
        "series_set_cover",
        json!({"args":{"seriesId":saved.series_id,"editionId":null}}),
    );
    assert_eq!(list()[0].cover_edition_id, default_cover);
    for (work, ordinal) in [(first, 2.5), (second, 3.0)] {
        let detail: WorkDetail = call(&window, "work_get", json!({"args":{"workId":work}}));
        let series = detail
            .series
            .iter()
            .find(|s| s.series_id == saved.series_id)
            .unwrap();
        assert_eq!(series.ordinal, Some(ordinal));
        assert_eq!(series.source, SeriesSource::Manual);
        call::<()>(
            &window,
            "work_remove_series",
            json!({"args":{"workId":work,"seriesId":saved.series_id}}),
        );
    }
    assert!(list().is_empty());
    let recreated: SeriesDto = call(
        &window,
        "works_add_series",
        json!({"args":{"workIds":[first,second],"name":saved.name,"autoOrdinal":true}}),
    );
    call::<()>(
        &window,
        "series_delete",
        json!({"args":{"seriesId":recreated.series_id}}),
    );
    assert!(list().is_empty());
    for work in [first, second] {
        let detail: WorkDetail = call(&window, "work_get", json!({"args":{"workId":work}}));
        assert!(!detail
            .series
            .iter()
            .any(|s| s.series_id == recreated.series_id));
        assert_eq!(detail.card.status, EditionStatus::Ok);
        assert!(temp
            .path()
            .join("library")
            .join(&detail.editions[0].rel_path)
            .join("synthetic.bmp")
            .is_file());
    }
    app.state::<AppState>().shutdown();
}

#[cfg(windows)]
#[test]
fn folder_rules_list_save_and_apply_through_ipc_after_scan() {
    use std::os::windows::ffi::OsStrExt;

    let temp = tempfile::tempdir().unwrap();
    let library = temp
        .path()
        .canonicalize()
        .unwrap()
        .join("合成資料".repeat(32))
        .join("テスト分類".repeat(32));
    let book = library
        .join("C199")
        .join("♥♥")
        .join("３． 合成Ａ")
        .join("合成册");
    assert!(library.as_os_str().encode_wide().count() > 260);
    fs::create_dir_all(&book).unwrap();
    fs::write(book.join("synthetic.bmp"), synthetic_bmp()).unwrap();

    let (app, window) = open_app(&temp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args": {"path": library}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });

    let folders = |parent| {
        call::<Vec<FolderNodeDto>>(
            &window,
            "folders_list",
            json!({"args": {"rootId": root.id, "parent": parent}}),
        )
    };
    let categories = folders(None);
    assert_eq!(categories.len(), 1);
    let category = &categories[0];
    assert_eq!(category.name, "C199");
    assert_eq!(category.book_count, 1);
    assert!(category.has_children && category.rule.is_none());
    assert_eq!(
        category.suggested.as_ref().unwrap().meaning,
        FolderMeaning::Event
    );
    let children = folders(Some("C199"));
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].name, "♥♥");
    assert_eq!(children[0].book_count, 1);
    assert!(children[0].has_children);
    assert_eq!(
        children[0].suggested.as_ref().unwrap().value.as_deref(),
        Some("8")
    );
    let publication = folders(Some("C199/♥♥"));
    assert_eq!(publication.len(), 1);
    assert_eq!(publication[0].name, "３． 合成Ａ");
    assert_eq!(
        publication[0].suggested.as_ref().unwrap().meaning,
        FolderMeaning::Type
    );

    let query = call::<LibraryQueryResult>(&window, "library_query", query_body());
    assert_eq!(query.total, 1);
    let work = json!({"args": {"workId": query.ids[0]}});
    let detail = || call::<WorkDetail>(&window, "work_get", work.clone());
    assert!(detail().tags.is_empty() && detail().card.rating.is_none());

    let event =
        json!({"args": {"rootId": root.id, "relPath": "C199", "meaning": "event", "value": null}});
    let rating = |value| json!({"args": {"rootId": root.id, "relPath": "C199/♥♥", "meaning": "rating", "value": value}});
    assert_eq!(
        fail(&window, "folder_rule_set", rating("21")),
        benzi_ipc::ErrorCode::InvalidArgument
    );
    call::<JobId>(&window, "folder_rule_set", event);
    call::<JobId>(&window, "folder_rule_set", rating("7"));
    call::<JobId>(
        &window,
        "folder_rule_set",
        json!({"args": {
            "rootId": root.id, "relPath": publication[0].rel_path, "meaning": "type", "value": null
        }}),
    );
    wait_for(|| {
        let work = detail();
        work.card.rating == Some(7)
            && work.tags.iter().any(|tag| {
                tag.tag.namespace == TagNamespace::Source
                    && tag.tag.name == "C199"
                    && tag.source == TagSource::Folder
            })
            && work.tags.iter().any(|tag| {
                tag.tag.namespace == TagNamespace::Type
                    && tag.tag.name == "合成Ａ"
                    && tag.source == TagSource::Folder
            })
    });
    assert_eq!(detail().rating_source, Some(RatingSource::Folder));

    let after = folders(Some("C199"));
    assert_eq!(
        after[0].rule.as_ref().unwrap().source,
        FolderRuleSource::Manual
    );
    assert_eq!(after[0].rule.as_ref().unwrap().value.as_deref(), Some("7"));
    assert_eq!(
        after[0].suggested.as_ref().unwrap().value.as_deref(),
        Some("8")
    );
    call::<JobId>(
        &window,
        "folder_rule_set",
        json!({"args": {
            "rootId": root.id, "relPath": "C199/♥♥", "meaning": "none", "value": null
        }}),
    );
    wait_for(|| detail().card.rating.is_none());
    assert_eq!(
        folders(Some("C199"))[0].rule.as_ref().unwrap().meaning,
        FolderMeaning::None
    );

    let set_category = |meaning| {
        call::<JobId>(
            &window,
            "folder_rule_set",
            json!({"args": {
                "rootId": root.id, "relPath": "C199", "meaning": meaning, "value": null
            }}),
        )
    };
    set_category("ignore");
    wait_for(|| folders(None)[0].book_count == 0 && detail().tags.is_empty());
    assert_eq!(
        folders(None)[0].rule.as_ref().unwrap().meaning,
        FolderMeaning::Ignore
    );
    set_category("event");
    wait_for(|| {
        folders(None)[0].book_count == 1 && detail().tags.iter().any(|tag| tag.tag.name == "C199")
    });
}

#[cfg(windows)]
#[test]
fn removing_root_reprojects_shared_work_from_surviving_editions() {
    for surviving_rules in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let (app, window) = open_app(&temp.path().join("data"));
        let state = app.state::<AppState>();
        let service = state.service().unwrap();
        wait_for(|| service.scheduler().is_ok());
        let register = |name: &str, series: &str, date: &str, event: &str, fill: u8| {
            let path = temp.path().join(name);
            let book = path.join(format!("{series}/{date}/{event}/评分样本/合成册"));
            fs::create_dir_all(&book).unwrap();
            let mut page = synthetic_bmp();
            page[54] = fill;
            fs::write(book.join("synthetic.bmp"), page).unwrap();
            let root: RootDto = call(&window, "roots_add", json!({"args": {"path": path}}));
            wait_for(|| {
                call::<Vec<RootDto>>(&window, "roots_list", json!({}))
                    .iter()
                    .any(|r| r.id == root.id && r.last_full_scan_at.is_some())
            });
            root.id
        };
        let a = register("synthetic-a", "合成系列甲", "202302xx", "C197", 0x11);
        let b = register("synthetic-b", "合成系列乙", "202304xx", "C198", 0x22);

        // 手工合并两个已扫描版本，构造跨根共享作品。
        let work: i64 = service
            .db
            .write(move |tx| {
                let work = tx.query_row(
                    "SELECT work_id FROM editions WHERE root_id=?1",
                    [a.0],
                    |r| r.get::<_, i64>(0),
                )?;
                let alternate = tx.query_row(
                    "SELECT work_id FROM editions WHERE root_id=?1",
                    [b.0],
                    |r| r.get::<_, i64>(0),
                )?;
                tx.execute(
                    "UPDATE editions SET work_id=?1 WHERE root_id=?2",
                    [work, b.0],
                )?;
                tx.execute("DELETE FROM works WHERE id=?1", [alternate])?;
                Ok(work)
            })
            .unwrap();
        let detail = || call::<WorkDetail>(&window, "work_get", json!({"args": {"workId": work}}));
        assert_eq!(detail().editions.len(), 2);
        call::<WorkTagDto>(
            &window,
            "work_add_tag",
            json!({"args": {
                "workId": work, "namespace": "personal", "name": "手动样本标签"
            }}),
        );

        let pause = |paused| {
            call::<()>(
                &window,
                "jobs_set_paused",
                json!({"args": {"paused": paused}}),
            )
        };
        let save = |root, series, date, event, rating| {
            let period = format!("{series}/{date}");
            let convention = format!("{period}/{event}");
            let score = format!("{convention}/评分样本");
            for (path, meaning, value) in [
                (series, "series", None),
                (period.as_str(), "acquired", None),
                (convention.as_str(), "event", None),
                (score.as_str(), "rating", Some(rating)),
            ] {
                call::<JobId>(
                    &window,
                    "folder_rule_set",
                    json!({"args": {
                        "rootId": root, "relPath": path, "meaning": meaning, "value": value
                    }}),
                );
            }
        };
        let summary = || call::<JobsSummary>(&window, "jobs_summary", json!({}));
        pause(true);
        save(a, "合成系列甲", "202302xx", "C197", "6");
        if surviving_rules {
            save(b, "合成系列乙", "202304xx", "C198", "8");
        }
        pause(false);
        wait_for(|| !summary().applying_folder_rules);
        let before = detail();
        assert_eq!(before.card.rating, Some(6));
        assert_eq!(before.series[0].name, "合成系列甲");
        assert!(before.acquired_at.is_some());
        assert!(before.tags.iter().any(|tag| tag.tag.name == "C197"));

        pause(true);
        call::<()>(&window, "roots_remove", json!({"args": {"rootId": a}}));
        assert!(summary().applying_folder_rules);
        let queued = service
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT target_id,priority,dedupe_key FROM jobs
                 WHERE kind='apply_folder_rules' AND state='queued'",
                    [],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )?)
            })
            .unwrap();
        assert_eq!(queued, (b.0, 2, format!("apply_folder_rules:{}", b.0)));
        pause(false);
        wait_for(|| !summary().applying_folder_rules);
        let after = detail();
        assert_eq!(after.editions.len(), 1);
        assert_eq!(after.editions[0].root_id, b);
        assert!(after.tags.iter().any(|tag| {
            tag.tag.name == "手动样本标签" && tag.source == TagSource::Manual
        }));
        assert!(!after.tags.iter().any(|tag| tag.tag.name == "C197"));
        if surviving_rules {
            assert_eq!(after.card.rating, Some(8));
            assert_eq!(after.rating_source, Some(RatingSource::Folder));
            assert_eq!(after.series.len(), 1);
            assert_eq!(after.series[0].name, "合成系列乙");
            assert!(after.acquired_at.is_some() && after.acquired_at != before.acquired_at);
            assert!(after.tags.iter().any(|tag| tag.tag.name == "C198"));
        } else {
            assert_eq!(after.card.rating, None);
            assert_eq!(after.rating_source, None);
            assert_eq!(after.acquired_at, None);
            assert!(after.series.is_empty());
            assert_eq!(after.tags.len(), 1);
        }
        state.shutdown();
    }
}

fn read_logs(data: &Path) -> String {
    fs::read_dir(data.join("logs"))
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect()
}

#[test]
fn logging_survives_an_unavailable_database_after_path_verification() {
    if !in_log_test_child(
        "ipc::tests::logging_survives_an_unavailable_database_after_path_verification",
    ) {
        return;
    }

    let (_temp, unverified) = uncheckpointed_db();
    let before = file_metadata(&unverified);
    let state = AppState::open_logged(
        Ok(app_config(&unverified)),
        std::time::Instant::now(),
        |_| {},
    );
    let (app, window) = mock_app(state);
    assert!(app.state::<AppState>().verified_data_dir().is_none());
    assert_eq!(
        fail(&window, "app_open_logs", json!({})),
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    assert_eq!(file_metadata(&unverified), before);

    let data = tempfile::tempdir().unwrap();
    crate::paths::write_roots_file(data.path(), &[]).unwrap();
    fs::write(
        data.path().join("library.db"),
        b"synthetic invalid database",
    )
    .unwrap();
    let mut state = AppState::open_logged(
        Ok(app_config(data.path())),
        std::time::Instant::now(),
        |_| {},
    );
    let status = state.services_status();
    assert_eq!(status.state, ServicesState::Failed);
    let code = status.error.unwrap().code;
    let log = read_logs(data.path());
    assert!(
        log.lines().any(|line| {
            line.contains(" ERROR ")
                && line.contains(&format!(
                    "启动失败 步骤=打开或迁移主库 code={}",
                    crate::error::core_code(code).as_str()
                ))
        }),
        "{log}"
    );

    use std::sync::atomic::{AtomicBool, Ordering};
    static LAUNCHED: AtomicBool = AtomicBool::new(false);
    assert_eq!(
        state.verified_data_dir(),
        Some(data.path().canonicalize().unwrap().as_path())
    );
    state.logs_opener = |data| {
        crate::logging::open_with(data, |path| {
            assert_eq!(path, data.join("logs"));
            assert!(path.is_dir());
            LAUNCHED.store(true, Ordering::Relaxed);
            Ok(())
        })
    };
    let (_app, window) = mock_app(state);
    call::<()>(&window, "app_open_logs", json!({}));
    assert!(LAUNCHED.load(Ordering::Relaxed));
}

#[cfg(windows)]
#[test]
fn scan_logs_are_private_and_relabels_belong_to_the_fingerprint_batch() {
    if in_log_test_child(
        "ipc::tests::scan_logs_are_private_and_relabels_belong_to_the_fingerprint_batch",
    ) {
        synthetic_scan_and_fingerprints(false);
    }
}

#[cfg(windows)]
#[test]
fn fingerprint_retry_enqueues_cover_after_a_failed_transaction() {
    if in_log_test_child("ipc::tests::fingerprint_retry_enqueues_cover_after_a_failed_transaction")
    {
        synthetic_scan_and_fingerprints(true);
    }
}

#[cfg(windows)]
fn synthetic_scan_and_fingerprints(fail_enqueue: bool) {
    use crate::events::Event;
    use benzi_core::{
        db::repo::{editions, settings, thumbs as cache, EditionId as DbEditionId},
        jobs::JobPhase,
        thumbs::cover_rev,
    };

    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    let library = temp.path().join("synthetic-private-root");
    let names = [
        "synthetic-a-valid",
        "synthetic-b-miss",
        "synthetic-c-failure",
    ];
    let pages = [
        "synthetic-one.bmp",
        "synthetic-two.bmp",
        "synthetic-three.bmp",
    ];
    for (index, (book, page)) in names.iter().zip(pages).enumerate() {
        let dir = library.join(book);
        fs::create_dir_all(&dir).unwrap();
        let bytes = if index == 2 {
            b"invalid image".to_vec()
        } else {
            synthetic_bmp()
        };
        fs::write(dir.join(page), bytes).unwrap();
    }
    crate::logging::install(&data);
    let (send, received) = mpsc::channel();
    let state = AppState::open(app_config(&data), move |event| {
        let _ = send.send(event);
    })
    .unwrap();
    let (app, window) = mock_app(state);
    let state = app.state::<AppState>();
    state.start();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let scheduler = service.scheduler().unwrap();
    scheduler.set_reader_active(true);
    let _: RootDto = call(&window, "roots_add", json!({"args": {"path": library}}));

    let count_jobs = |condition: &str| {
        service
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    &format!("SELECT count(*) FROM jobs WHERE {condition}"),
                    [],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap()
    };
    wait_for(|| count_jobs("kind='cover' AND state='done' AND priority=2") == 3);
    assert_eq!(
        count_jobs("kind='fingerprint' AND state='queued' AND priority=3"),
        3
    );
    let ids = service
        .db
        .read(|conn| {
            let mut stmt = conn.prepare("SELECT id FROM editions ORDER BY rel_path")?;
            let ids = stmt.query_map([], |r| r.get::<_, DbEditionId>(0))?;
            Ok(ids.collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .unwrap();
    let [good, missing, broken]: [DbEditionId; 3] = ids.try_into().unwrap();
    let revisions = |id| {
        service
            .db
            .read(|conn| {
                let edition = editions::get(conn, id)?.unwrap();
                let opts = settings::get(conn)?;
                let rev = |fp| {
                    cover_rev(
                        fp,
                        edition.file.size_bytes,
                        edition.file.mtime_ns,
                        opts.thumb_size,
                        opts.thumb_quality as u8,
                    )
                };
                Ok((rev(None), edition.fingerprint.map(|fp| rev(Some(fp)))))
            })
            .unwrap()
    };
    let temporary = revisions(good).0;
    let previous = service
        .thumbs
        .read(|conn| cache::get(conn, good))
        .unwrap()
        .unwrap();
    assert_eq!(previous.rev, temporary);
    let failed_rev = revisions(broken).0;
    let failed = service
        .thumbs
        .read(|conn| cache::get_failure(conn, broken, &failed_rev))
        .unwrap()
        .unwrap();
    let summary = scheduler.summary().unwrap();
    assert!(summary
        .phases
        .iter()
        .any(|p| p.phase == JobPhase::Fingerprint));
    assert!(summary.phases.iter().all(|p| p.phase != JobPhase::Cover));
    assert_eq!(read_logs(&data).matches("批次结束 阶段=cover").count(), 1);

    if fail_enqueue {
        service
            .thumbs
            .write(move |tx| cache::delete(tx, missing))
            .unwrap();
        service
            .db
            .write(move |tx| {
                tx.execute_batch(&format!(
                    "CREATE TRIGGER reject_cover_enqueue BEFORE INSERT ON jobs
                 WHEN NEW.kind='cover' AND NEW.target_id={}
                 BEGIN SELECT RAISE(ABORT, 'synthetic enqueue failure'); END;",
                    missing.0
                ))?;
                Ok(())
            })
            .unwrap();
    }
    scheduler.set_reader_active(false);
    if fail_enqueue {
        wait_for(|| {
            count_jobs(&format!(
                "kind='fingerprint' AND target_id={} AND state='queued' AND attempts=1",
                missing.0
            )) == 1
        });
        assert!(revisions(missing).1.is_some());
        assert_eq!(count_jobs("kind='cover'"), 3);
        service
            .db
            .write(move |tx| {
                tx.execute_batch("DROP TRIGGER reject_cover_enqueue")?;
                tx.execute(
                    "UPDATE jobs SET not_before=0 WHERE kind='fingerprint' AND target_id=?1",
                    [missing],
                )?;
                Ok(())
            })
            .unwrap();
        scheduler.wake();
    }
    let cover_count = if fail_enqueue { 4 } else { 3 };
    wait_for(|| {
        count_jobs("kind='fingerprint' AND state='done'") == 3
            && count_jobs("kind='cover' AND state='done'") == cover_count
    });

    let current = revisions(good).1.unwrap();
    assert_ne!(current, temporary);
    let cover = service
        .thumbs
        .read(|conn| cache::get(conn, good))
        .unwrap()
        .unwrap();
    assert_eq!(cover.rev, current);
    assert_eq!(cover.bytes, previous.bytes);
    let final_failure_rev = revisions(broken).1.unwrap();
    let updated = service
        .thumbs
        .read(|conn| {
            assert!(cache::get_failure(conn, broken, &failed_rev)?.is_none());
            cache::get_failure(conn, broken, &final_failure_rev)
        })
        .unwrap()
        .unwrap();
    assert_eq!(
        (updated.code, updated.failed_at),
        (failed.code, failed.failed_at)
    );
    assert_eq!(
        count_jobs(&format!(
            "kind='cover' AND target_id={} AND priority=2",
            missing.0
        )),
        if fail_enqueue { 2 } else { 1 }
    );
    for id in [good, broken] {
        assert_eq!(
            count_jobs(&format!("kind='cover' AND target_id={}", id.0)),
            1
        );
    }
    wait_for(|| {
        received.try_iter().any(|event| {
            matches!(event, Event::Thumbs(ready) if ready.items.iter()
            .any(|item| item.edition_id.0 == good.0 && item.rev == current))
        })
    });

    let message = "字".repeat(2_001);
    call::<()>(
        &window,
        "app_log",
        json!({"args": {"level": "warn", "message": message}}),
    );
    assert!(scheduler
        .summary()
        .unwrap()
        .phases
        .iter()
        .all(|p| { !matches!(p.phase, JobPhase::Cover | JobPhase::Fingerprint) }));
    if !fail_enqueue {
        // 模拟指纹已写且缓存已是正式标签时，任务因重启再次运行。
        service
            .db
            .write(move |tx| {
                tx.execute(
                    "UPDATE jobs SET state='queued', finished_at=NULL
                 WHERE kind='fingerprint' AND target_id IN (?1, ?2)",
                    [good, broken],
                )?;
                Ok(())
            })
            .unwrap();
        scheduler.wake();
        wait_for(|| count_jobs("kind='fingerprint' AND state='done'") == 3);
        assert_eq!(count_jobs("kind='cover'"), 3);
        scheduler.summary().unwrap();
    }
    state.shutdown();
    let text = read_logs(&data);
    assert!(text.contains("扫描结束"));
    assert!(text.contains("批次结束 阶段=scan"));
    let cover_batches: Vec<_> = text
        .lines()
        .filter(|line| line.contains("批次结束 阶段=cover"))
        .collect();
    assert_eq!(cover_batches.len(), if fail_enqueue { 2 } else { 1 });
    assert!(cover_batches.iter().all(|line| !line.contains("改标签=")));
    let fingerprint_batches: Vec<_> = text
        .lines()
        .filter(|line| line.contains("批次结束 阶段=fingerprint"))
        .collect();
    let relabel_count = if fail_enqueue { 2 } else { 3 };
    assert_eq!(fingerprint_batches.len(), if fail_enqueue { 1 } else { 2 });
    assert!(fingerprint_batches[0].ends_with(&format!("改标签={relabel_count}")));
    if !fail_enqueue {
        assert!(fingerprint_batches[1].ends_with("改标签=0"));
    }
    assert!(text.find(cover_batches[0]).unwrap() < text.find(fingerprint_batches[0]).unwrap());
    assert!(text.contains(&format!("ui: {}\n", "字".repeat(2_000))));
    assert!(!text.contains(&message));
    assert!(!text.contains(library.to_str().unwrap()));
    assert!(!text.contains("synthetic-private-root"));
    for name in names.into_iter().chain(pages) {
        assert!(!text.contains(name));
    }
    for line in text
        .lines()
        .filter(|line| line.contains("扫描结束") || line.contains("批次结束"))
    {
        println!("{line}");
    }
}

#[test]
fn batch_commands_share_manual_rules_and_emit_one_library_change() {
    use crate::events::Event;
    use benzi_core::db::repo::{tags, TagId as DbTagId, WorkId as DbWorkId};

    let dir = tempfile::tempdir().unwrap();
    let (send, changes) = mpsc::channel();
    let state = AppState::open(app_config(dir.path()), move |e| {
        if let Event::Library(change) = e {
            let _ = send.send(change);
        }
    })
    .unwrap();
    let (app, window) = mock_app(state);
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    let tag_id = service
        .db
        .write(|tx| {
            tx.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1001)
             INSERT INTO works(id,title,title_norm,search_key,created_at,updated_at)
             SELECT i,'Synthetic','synthetic','synthetic',0,0 FROM n;",
            )?;
            let tag_id = tags::get_or_create(tx, tags::TagNamespace::Personal, "Synthetic tag", 0)?;
            for id in [1, 2, 4] {
                tags::add(
                    tx,
                    tags::WorkTag {
                        work_id: DbWorkId(id),
                        tag_id,
                        source: tags::TagSource::Filename,
                        confidence: 0.8,
                        confirmed: false,
                        created_at: 0,
                    },
                )?;
            }
            tags::add_manual(tx, DbWorkId(3), tag_id, 0)?;
            Ok(tag_id.0)
        })
        .unwrap();
    let assert_event = |ids: &[i64], reset| {
        let change = changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        assert_eq!(change.reset, reset);
        assert!(change.added.is_empty() && change.removed.is_empty());
        assert_eq!(
            change
                .updated
                .into_iter()
                .map(|id| id.0)
                .collect::<Vec<_>>(),
            ids
        );
        assert!(matches!(
            changes.recv_timeout(Duration::from_millis(325)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
    };
    let selected = json!([1, 2, 2, 3, 999_999]);
    let bulk_counts = || {
        call::<Vec<TagCount>>(
            &window,
            "works_tag_counts",
            json!({"args":{"workIds":selected}}),
        )
    };
    let counts = bulk_counts();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].count, 3);
    assert_eq!(counts[0].tag.work_count, 4);

    call::<()>(
        &window,
        "work_remove_tag",
        json!({"args":{"workId":4,"tagId":tag_id}}),
    );
    assert_event(&[4], false);
    call::<()>(
        &window,
        "works_remove_tag",
        json!({"args":{"workIds":selected,"tagId":tag_id}}),
    );
    assert_event(&[1, 2, 3], false);
    assert!(bulk_counts().is_empty());
    service
        .db
        .read(|conn| {
            let veto = |id| tags::is_vetoed(conn, DbWorkId(id), DbTagId(tag_id));
            assert!(veto(1)? && veto(2)? && veto(3)? && veto(4)?);
            assert_eq!(
                conn.query_row(
                    "SELECT count(DISTINCT work_id) FROM reading_denials WHERE tag_id=?1",
                    [tag_id],
                    |r| r.get::<_, i64>(0)
                )?,
                4
            );
            Ok(())
        })
        .unwrap();

    let added: TagDto = call(
        &window,
        "works_add_tag",
        json!({"args":{
            "workIds":selected,"namespace":"personal","name":"SYNTHETIC TAG"
        }}),
    );
    assert_eq!(added.id, TagId(tag_id));
    assert_eq!(added.work_count, 3);
    assert_event(&[1, 2, 3], false);
    assert_eq!(bulk_counts()[0].count, 3);
    service
        .db
        .read(|conn| {
            for id in 1..=3 {
                assert!(!tags::is_vetoed(conn, DbWorkId(id), DbTagId(tag_id))?);
                let rows = benzi_core::query::work_tags(conn, DbWorkId(id))?;
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].source, tags::TagSource::Manual);
                assert!(rows[0].confirmed);
                assert_eq!(rows[0].confidence, 1.0);
            }
            assert!(tags::is_vetoed(conn, DbWorkId(4), DbTagId(tag_id))?);
            assert_eq!(
                conn.query_row(
                    "SELECT group_concat(DISTINCT work_id) FROM reading_denials WHERE tag_id=?1",
                    [tag_id],
                    |r| r.get::<_, String>(0)
                )?,
                "4"
            );
            Ok(())
        })
        .unwrap();

    for (rating, stored, source) in [
        (json!(9), Some(9), Some("manual")),
        (Value::Null, None, None),
    ] {
        call::<()>(
            &window,
            "works_set_rating",
            json!({"args":{"workIds":selected,"rating":rating}}),
        );
        assert_event(&[1, 2, 3], false);
        service
            .db
            .read(|conn| {
                for id in 1..=4 {
                    let values: (Option<i64>, Option<String>) = conn.query_row(
                        "SELECT rating,rating_source FROM works WHERE id=?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    assert_eq!(
                        (values.0, values.1.as_deref()),
                        if id == 4 {
                            (None, None)
                        } else {
                            (stored, source)
                        }
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    for ids in [vec![], vec![1; 50_001]] {
        for (name, body) in [
            (
                "works_add_tag",
                json!({"workIds":ids,"namespace":"personal","name":"Synthetic"}),
            ),
            ("works_remove_tag", json!({"workIds":ids,"tagId":tag_id})),
            ("works_set_rating", json!({"workIds":ids,"rating":4})),
            ("works_tag_counts", json!({"workIds":ids})),
        ] {
            assert_eq!(
                fail(&window, name, json!({"args":body})),
                benzi_ipc::ErrorCode::InvalidArgument
            );
        }
    }

    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER reject_synthetic_batch BEFORE INSERT ON work_tags
             WHEN NEW.work_id=2 BEGIN SELECT RAISE(ABORT,'synthetic write failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        fail(
            &window,
            "works_add_tag",
            json!({"args":{
                "workIds":[1,2,3],"namespace":"personal","name":"Synthetic rollback"
            }})
        ),
        benzi_ipc::ErrorCode::Database,
    );
    assert_eq!(bulk_counts().len(), 1);
    service
        .db
        .read(|conn| {
            assert!(tags::list(conn, None, Some("Synthetic rollback"), 1)?.is_empty());
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        changes.recv_timeout(Duration::from_millis(325)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));

    call::<()>(
        &window,
        "works_set_rating",
        json!({"args":{
            "workIds":(1..=1001).collect::<Vec<_>>(),"rating":5
        }}),
    );
    assert_event(&[], true);
    state.shutdown();
}

#[test]
fn copied_roots_manifest_requires_recovery_and_clean_library_starts() {
    struct EmptyProbe;
    impl VolumeProbe for EmptyProbe {
        fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
            Ok(MountedVolumes {
                volumes: Vec::new(),
                skipped: Vec::new(),
            })
        }

        fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
            Err(PlatformError::PermissionDenied)
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source-data");
    let data = temp.path().join("fresh-data");
    let root = temp.path().join("synthetic-root");
    for dir in [&source, &data, &root] {
        fs::create_dir(dir).unwrap();
    }
    let library = LibraryDb::open(&source).unwrap();
    library
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,42,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic-root','Synthetic',0);",
            )?;
            Ok(())
        })
        .unwrap();
    crate::paths::write_roots_file(
        &source,
        &[crate::paths::RegisteredRoot {
            path: root.canonicalize().unwrap(),
            volume_serial: 42,
            rel_path: "synthetic-root".into(),
        }],
    )
    .unwrap();
    fs::copy(source.join("roots.json"), data.join("roots.json")).unwrap();
    assert!(!data.join("library.db").exists());
    let before = file_metadata(&data);
    let state = AppState::open_for_window(
        app_config(&data),
        |_| {},
        Arc::new(EmptyProbe),
        std::time::Instant::now(),
        |_| panic!("残缺资产应保持只读"),
        |_, _| {},
    );
    assert_eq!(state.service().err().unwrap().code, ErrorCode::Database);
    assert_eq!(file_metadata(&data), before);
    assert!(!data.join("library.db").exists());
    let data = temp.path().join("clean");
    drop(LibraryDb::open(&data).unwrap());
    let (tx, rx) = mpsc::channel();
    let state = AppState::open_for_window(
        app_config(&data),
        move |event| {
            if let crate::events::Event::Services(status) = event {
                let _ = tx.send(status);
            }
        },
        Arc::new(EmptyProbe),
        std::time::Instant::now(),
        |_| {},
        |step, error| panic!("{step}: {error}"),
    );
    let (app, window) = mock_app(state);
    let state = app.state::<AppState>();
    state.start();
    assert_eq!(
        rx.recv_timeout(BACKGROUND_TIMEOUT).unwrap().state,
        ServicesState::Ready
    );
    assert!(data.join("library.db").is_file());
    assert!(call::<Vec<RootDto>>(&window, "roots_list", json!({})).is_empty());
    assert!(manifest_entries(&data.join("roots.json"))
        .unwrap()
        .is_empty());
    let stats: StatsOverview = call(
        &window,
        "stats_overview",
        json!({"args":{"utcOffsetMinutes":840}}),
    );
    assert_eq!(stats.works, 0);
    assert_eq!(
        fail(
            &window,
            "stats_overview",
            json!({"args":{"utcOffsetMinutes":841}})
        ),
        ErrorCode::InvalidArgument
    );
    state.shutdown();
}

#[test]
fn startup_rejects_hardlinked_databases_before_v21_upgrade() {
    use benzi_core::db::migrate::{apply_library, library_migrations};

    for name in ["library.db", "thumbs.db"] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let tmp = tempfile::tempdir().unwrap();
            let data = tmp.path().join("data");
            let root = tmp.path().join("synthetic-root");
            fs::create_dir(&data).unwrap();
            fs::create_dir(&root).unwrap();
            let library = data.join("library.db");
            let mut conn = rusqlite::Connection::open(&library).unwrap();
            apply_library(&mut conn, &data, &library_migrations()[..21]).unwrap();
            drop(conn);
            let before = fs::read(&library).unwrap();
            let file = format!("{name}{suffix}");
            let target = data.join(&file);
            if target != library {
                fs::write(&target, b"synthetic").unwrap();
            }
            let protected = root.join("protected");
            fs::hard_link(&target, &protected).unwrap();
            let bytes = fs::read(&protected).unwrap();
            let entries = fs::read_dir(&data).unwrap().count();
            let mut config = app_config(&data);
            config.library = Some(root.clone());
            config.library_readable = true;
            let state = AppState::open_for_window(
                config,
                |_| {},
                Arc::new(benzi_core::volumes::PlatformVolumeProbe),
                std::time::Instant::now(),
                |_| {},
                |_, _| {},
            );
            let code = state.service().err().map(|e| e.code);
            drop(state);
            let actual = fs::read(&protected).unwrap();
            assert!(
                bytes == actual,
                "{file} 硬链接内容已改写，原长度 {}，现长度 {}，启动错误 {code:?}",
                bytes.len(),
                actual.len()
            );
            assert_eq!(code, Some(ErrorCode::PathNotAllowed), "{file}");
            assert!(before == fs::read(&library).unwrap());
            assert!(bytes == fs::read(target).unwrap());
            assert_eq!(fs::read_dir(&data).unwrap().count(), entries);
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        }
    }
}

#[test]
fn startup_preflight_failure_reaches_bootstrap_with_log_step() {
    let data = tempfile::tempdir().unwrap();
    fs::create_dir(data.path().join("library.db")).unwrap();
    let reports = std::cell::RefCell::new(Vec::new());
    let state = AppState::open_for_window(
        app_config(data.path()),
        |_| {},
        Arc::new(benzi_core::volumes::PlatformVolumeProbe),
        std::time::Instant::now(),
        |_| panic!("预检失败的数据目录须保持只读"),
        |step, error| reports.borrow_mut().push((step.to_owned(), error.code)),
    );
    assert!(state.webview_data_dir().is_none());
    assert_eq!(
        reports.into_inner(),
        [("主库与根目录清单预检".into(), ErrorCode::PathNotAllowed)]
    );
    let (_app, window) = mock_app(state);
    assert_eq!(startup_failure(&window).code, ErrorCode::PathNotAllowed);
    assert!(!data.path().join("benzi.lock").exists());
}

#[test]
fn startup_manifest_sync_failure_reaches_bootstrap_with_log_step() {
    let data = tempfile::tempdir().unwrap();
    drop(LibraryDb::open(data.path()).unwrap());
    let reports = std::cell::RefCell::new(Vec::new());
    let state = AppState::open_for_window(
        app_config(data.path()),
        |_| {},
        Arc::new(benzi_core::volumes::PlatformVolumeProbe),
        std::time::Instant::now(),
        |path| fs::create_dir(path.join("roots.json")).unwrap(),
        |step, error| reports.borrow_mut().push((step.to_owned(), error.code)),
    );
    assert_eq!(
        reports.into_inner(),
        [("打开或迁移主库".into(), ErrorCode::PathNotAllowed)]
    );
    let (_app, window) = mock_app(state);
    assert_eq!(startup_failure(&window).code, ErrorCode::PathNotAllowed);
}

#[test]
fn settings_set_validates_each_key_and_returns_effective_values() {
    if !in_log_test_child(
        "ipc::tests::settings_set_validates_each_key_and_returns_effective_values",
    ) {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    drop(LibraryDb::open(data.path()).unwrap());
    let state = AppState::open_logged(
        Ok(app_config(data.path())),
        std::time::Instant::now(),
        |_| {},
    );
    let (_app, window) = mock_app(state);
    let default: Settings = call(&window, "settings_get", json!({}));
    let valid = json!({
        "scanThreads": 64, "watchQuietSecs": 1, "thumbThreads": 1,
        "thumbSize": 1024, "thumbQuality": 100, "heartRatings": [1, 5, 10],
        "logLevel": "debug", "suggestAutoAccept": ["ip"], "libraryIndexCopy": true
    });
    for (field, key, invalid) in [
        ("libraryIndexCopy", "library.index_copy", json!(1)),
        ("scanThreads", "scan.threads", json!(65)),
        ("watchQuietSecs", "scan.watch_quiet_secs", json!(0)),
        ("thumbThreads", "thumbs.threads", json!(-1)),
        ("thumbSize", "thumbs.size", json!(127)),
        ("thumbQuality", "thumbs.quality", json!(256)),
        ("heartRatings", "folders.heart_ratings", json!([0, 10, 21])),
        ("logLevel", "log.level", json!("warn")),
        (
            "suggestAutoAccept",
            "suggest.auto_accept",
            json!(["ip", "invalid"]),
        ),
    ] {
        let mut args = valid.clone();
        args[field] = invalid;
        let response = get_ipc_response(
            &window,
            selected(&window, "settings_set", json!({"args": args})),
        )
        .unwrap_err();
        let error: IpcError = serde_json::from_value(response).unwrap();
        assert_eq!(error.code, ErrorCode::InvalidArgument, "{field}");
        assert!(error.detail.unwrap().contains(key), "{field}");
        assert_eq!(
            call::<Settings>(&window, "settings_get", json!({})),
            default
        );
    }
    let effective: Settings = call(&window, "settings_set", json!({"args": valid}));
    assert_eq!(serde_json::to_value(&effective).unwrap(), valid);
    assert_eq!(
        call::<Settings>(&window, "settings_get", json!({})),
        effective
    );
    let mut legacy = valid.clone();
    legacy.as_object_mut().unwrap().remove("suggestAutoAccept");
    legacy.as_object_mut().unwrap().remove("libraryIndexCopy");
    assert_eq!(
        call::<Settings>(&window, "settings_set", json!({"args": legacy})),
        effective
    );
    assert_eq!(log::max_level(), log::LevelFilter::Debug);
    log::debug!("测试调试日志");
    assert!(read_logs(data.path()).contains("测试调试日志"));
    call::<Settings>(&window, "settings_set", json!({"args": default}));
    assert_eq!(log::max_level(), log::LevelFilter::Info);
}

#[test]
fn tag_management_commands_preserve_wire_shapes_and_report_conflicts() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let args = |value| json!({"args": value});
    let alias: TagAliasDto = call(
        &window,
        "tag_aliases_upsert",
        args(json!({
            "id": null, "pattern": "测试别名", "namespace": "source", "name": "目标来源"
        })),
    );
    assert_eq!(
        call::<Vec<TagAliasDto>>(&window, "tag_aliases_list", json!({})),
        std::slice::from_ref(&alias)
    );
    assert_eq!(
        fail(
            &window,
            "tag_aliases_upsert",
            args(json!({
                "id": null, "pattern": " 测试别名 ", "namespace": null, "name": null
            }))
        ),
        ErrorCode::Conflict
    );
    assert_eq!(
        fail(
            &window,
            "tag_aliases_upsert",
            args(json!({
                "id": null, "pattern": "合成写法", "namespace": "ip", "name": null
            }))
        ),
        ErrorCode::InvalidArgument
    );

    let service = app.state::<AppState>().service().unwrap();
    let (from, to) = service
        .db
        .write(|tx| {
            use benzi_core::db::repo::tags::{get_or_create, TagNamespace};
            Ok((
                get_or_create(tx, TagNamespace::Source, "测试别名", 1)?,
                get_or_create(tx, TagNamespace::Source, "目标来源", 1)?,
            ))
        })
        .unwrap();
    let page: TagUsagePage = call(
        &window,
        "tags_usage",
        args(json!({
            "namespace": "source", "query": null, "limit": 1, "cursor": null
        })),
    );
    assert_eq!(page.items[0].alias_of.as_deref(), Some("目标来源"));
    let assist: SearchAssist = call(
        &window,
        "search_assist",
        args(json!({"text":"source:测试别名","limit":8})),
    );
    assert_eq!(assist.related, ["目标来源"]);
    assert!(assist
        .suggestions
        .iter()
        .any(|s| s.tag.id.0 == to.0 && s.matched_alias.as_deref() == Some("测试别名")));
    assert!(page.next.is_some());
    let tag: TagDto = call(
        &window,
        "tags_rename",
        args(json!({
            "tagId": to.0, "name": "新目标来源"
        })),
    );
    assert_eq!(tag.name, "新目标来源");
    assert_eq!(
        call::<u32>(
            &window,
            "tags_merge",
            args(json!({
                "fromTagId": from.0, "toTagId": to.0
            }))
        ),
        0
    );
    call::<()>(&window, "tag_aliases_delete", args(json!({"id": alias.id})));
    let remaining: Vec<TagAliasDto> = call(&window, "tag_aliases_list", json!({}));
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].pattern, "目标来源");
    assert_eq!(remaining[0].namespace, Some(TagNamespace::Source));
    assert_eq!(remaining[0].name.as_deref(), Some("新目标来源"));
}

#[test]
fn queued_full_scan_subsumes_full_and_incremental_requests_for_its_root() {
    let data = tempfile::tempdir().unwrap();
    let state = AppState::open(app_config(data.path()), |_| {}).unwrap();
    let service = state.service().unwrap();
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES
             (1,1,'a','Synthetic A',0),(2,1,'b','Synthetic B',0);",
            )?;
            Ok(())
        })
        .unwrap();
    let (_app, window) = mock_app(state);
    let rescan = |root, mode| {
        call::<JobId>(
            &window,
            "roots_rescan",
            json!({"args":{"rootId":root,"mode":mode}}),
        )
    };
    let full = rescan(1, "full");
    assert_eq!(rescan(1, "full"), full);
    assert_eq!(rescan(1, "incremental"), full);
    assert_ne!(rescan(2, "incremental"), full);
    let queued = service
        .db
        .read(|conn| {
            Ok(conn.query_row(
        "SELECT count(*) FROM jobs WHERE target_kind='root' AND target_id=1 AND state='queued'",
        [],
        |r| r.get::<_, i64>(0),
    )?)
        })
        .unwrap();
    assert_eq!(queued, 1);
}

#[cfg(windows)]
struct OnlineScanVolume;

#[cfg(windows)]
impl benzi_core::jobs::VolumeState for OnlineScanVolume {
    fn is_online(&self, _: benzi_core::db::repo::VolumeId) -> bool {
        true
    }

    fn generation(&self, _: benzi_core::db::repo::VolumeId) -> u64 {
        0
    }

    fn io_limit(&self, _: benzi_core::db::repo::VolumeId) -> usize {
        2
    }
}

#[cfg(windows)]
fn start_scan_test_jobs(service: &Arc<crate::state::Service>) -> benzi_core::jobs::Scheduler {
    benzi_core::jobs::Scheduler::start(
        service.db.clone(),
        crate::jobs::handlers(service),
        Arc::new(OnlineScanVolume),
        benzi_core::jobs::SchedulerConfig::default(),
        Box::new(|_| {}),
    )
    .unwrap()
}

#[cfg(windows)]
struct ScanTestProbe {
    volume: benzi_platform::MountedVolume,
    pause: std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}

#[cfg(windows)]
impl ScanTestProbe {
    fn pause_next(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered, ready) = mpsc::channel();
        let (release, pause) = mpsc::channel();
        *self.pause.lock().unwrap() = Some((entered, pause));
        (ready, release)
    }
}

#[cfg(windows)]
impl VolumeProbe for ScanTestProbe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        let pause = self.pause.lock().unwrap().take();
        if let Some((entered, pause)) = pause {
            entered.send(()).unwrap();
            pause.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        }
        Ok(MountedVolumes {
            volumes: vec![self.volume.clone()],
            skipped: vec![],
        })
    }

    fn volume_of(&self, path: &Path) -> Result<VolumeInfo, PlatformError> {
        benzi_platform::volume_of(path)
    }
}

#[cfg(windows)]
#[test]
fn favorites_round_trip_and_relocate_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("synthetic");
    for (folder, names) in [
        ("a", vec!["1", "2", "3"]),
        ("b", vec!["2", "4"]),
        ("c", vec!["3"]),
    ] {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        for name in names {
            fs::write(dir.join(format!("{name}.bmp")), synthetic_bmp()).unwrap();
        }
    }
    let (mount, rel) = benzi_platform::split_volume_path(&root.canonicalize().unwrap()).unwrap();
    let probe = Arc::new(ScanTestProbe {
        volume: benzi_platform::MountedVolume { mount, serial: 42 },
        pause: Default::default(),
    });
    let (changed, events) = mpsc::channel();
    let state = AppState::open_with_probe(
        app_config(&tmp.path().join("data")),
        move |event| {
            if matches!(event, crate::events::Event::Favorites) {
                let _ = changed.send(());
            }
        },
        probe,
    )
    .unwrap();
    let service = state.service().unwrap();
    service.db.write(move |tx| {
        tx.execute_batch("INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,42,0);
        INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'Synthetic','synthetic',0,0);")?;
        tx.execute("INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,?1,'Synthetic',0)",[rel])?;
        tx.execute_batch("INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        VALUES(1,1,1,'a','a','folder',100,0,3,0,0,0),(2,1,1,'b','b','folder',100,0,2,0,0,0),(3,1,1,'c','c','folder',100,0,1,0,0,0);")?;
        Ok(())
    }).unwrap();
    let (_app, window) = mock_app(state);
    let add = |edition, page| {
        call::<FavoriteDto>(
            &window,
            "favorites_add",
            json!({"args":{"editionId":edition,"page":page}}),
        )
    };
    let list = |offset| {
        call::<FavoritesPage>(
            &window,
            "favorites_list",
            json!({"args":{"offset":offset,"limit":1}}),
        )
    };
    let open = |id| {
        call::<Option<FavoriteTarget>>(&window, "favorites_open", json!({"args":{"id":id}}))
            .map(|t| (t.edition_id.0, t.page))
    };
    let change = |sql: &'static str| {
        service
            .db
            .write(move |tx| {
                tx.execute_batch(sql)?;
                Ok(())
            })
            .unwrap()
    };
    let first = add(1, 1);
    let last = add(1, 2);
    assert_eq!(first, add(2, 0));
    assert_eq!(list(0).total, 2);
    assert_eq!(list(0).items.as_slice(), std::slice::from_ref(&last));
    assert_eq!(list(1).items.as_slice(), std::slice::from_ref(&first));
    assert_eq!(open(last.id), Some((1, 2)));
    let pages: Vec<FavoritePage> = call(
        &window,
        "favorites_of_edition",
        json!({"args":{"editionId":1}}),
    );
    assert_eq!(pages.iter().map(|p| p.page).collect::<Vec<_>>(), [1, 2]);
    change("DELETE FROM editions WHERE id=1");
    assert_eq!(open(first.id), Some((2, 0)));
    assert_eq!(open(last.id), Some((3, 0)));
    change("DELETE FROM editions WHERE id=3");
    assert_eq!(open(last.id), None);
    let remaining: Vec<FavoritePage> = call(
        &window,
        "favorites_of_edition",
        json!({"args":{"editionId":2}}),
    );
    assert_eq!(
        remaining.iter().map(|p| (p.id, p.page)).collect::<Vec<_>>(),
        [(first.id, 0)]
    );
    fs::rename(root.join("b/2.bmp"), root.join("b/5.bmp")).unwrap();
    assert_eq!(open(first.id), None);
    change("UPDATE editions SET status='missing',missing_since=1");
    assert_eq!(open(last.id), None);
    assert!(!list(0).items[0].available);
    call::<()>(&window, "favorites_remove", json!({"args":{"id":last.id}}));
    assert_eq!(list(0).total, 1);
    // 两次新增和一次删除，跨版本的重复收藏不发事件。
    for _ in 0..3 {
        events.recv_timeout(Duration::from_secs(2)).unwrap();
    }
    assert!(events.try_recv().is_err());
    service
        .db
        .write(|tx| benzi_core::db::repo::roots::delete(tx, benzi_core::db::repo::RootId(1)))
        .unwrap();
    assert_eq!(list(0).total, 0);
}

#[cfg(windows)]
#[test]
fn contending_scans_retry_without_recording_an_offline_error() {
    use benzi_core::{
        db::repo::{RootId as DbRootId, VolumeId as DbVolumeId},
        scan::{self, ScanRequest},
    };
    use benzi_platform::MountedVolume;
    use std::sync::atomic::AtomicBool;

    let tmp = tempfile::tempdir().unwrap();
    let roots = ["synthetic-a", "synthetic-b"].map(|name| tmp.path().join(name));
    let [first_rel, second_rel] = roots.each_ref().map(|path| {
        fs::create_dir(path).unwrap();
        benzi_platform::split_volume_path(&path.canonicalize().unwrap())
            .unwrap()
            .1
    });
    let VolumeInfo { mount, serial, .. } = benzi_platform::volume_of(&roots[0]).unwrap();
    let (finished, summaries) = mpsc::channel();
    let probe = Arc::new(ScanTestProbe {
        volume: MountedVolume { mount, serial },
        pause: Default::default(),
    });
    let state = AppState::open_with_probe(
        app_config(&tmp.path().join("data")),
        move |event| {
            if let crate::events::Event::Finished(summary) = event {
                let _ = finished.send(summary);
            }
        },
        probe.clone(),
    )
    .unwrap();
    let service = state.service().unwrap();
    service
        .db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,?1,0)",
                [serial],
            )?;
            tx.execute(
                "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,?1,'合成甲',0),(2,1,?2,'合成乙',0)",
                [first_rel, second_rel],
            )?;
            Ok(())
        })
        .unwrap();
    let scheduler = start_scan_test_jobs(&service);
    let enqueue = |root| {
        scheduler
            .enqueue(crate::jobs::scan_job(
                DbRootId(root),
                DbVolumeId(1),
                ScanMode::Full,
                None,
            ))
            .unwrap()
    };
    let (ready, release) = probe.pause_next();
    let first = enqueue(1);
    ready.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    let second = enqueue(2);
    let load = |id| {
        service
            .db
            .read(|conn| jobs::get(conn, id))
            .unwrap()
            .unwrap()
    };
    wait_for(|| {
        let job = load(second);
        assert_eq!((job.attempts, job.last_error), (0, None));
        job.state == jobs::JobState::Queued && job.task.not_before.is_some()
    });
    assert_eq!(load(first).state, jobs::JobState::Running);
    release.send(()).unwrap();
    wait_for(|| {
        [first, second]
            .iter()
            .all(|&id| load(id).state == jobs::JobState::Done)
    });
    let job = load(second);
    assert_eq!(
        (job.attempts, job.last_error, job.task.not_before),
        (0, None, None)
    );

    // 直接运行核心扫描，覆盖绕过桌面入口时由核心扫描锁拒绝的情况。
    let third = std::thread::scope(|scope| {
        let (entered, ready) = mpsc::channel();
        let (release, pause) = mpsc::channel();
        let request = ScanRequest {
            root_id: DbRootId(1),
            root_path: roots[0].clone(),
            mode: scan::ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        };
        let db = &service.db;
        scope.spawn(move || {
            let pause = std::cell::Cell::new(Some(pause));
            scan::run_scan(db, &request, &AtomicBool::new(false), &|_| {
                if let Some(pause) = pause.take() {
                    entered.send(()).unwrap();
                    pause.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
                }
            })
            .unwrap();
        });
        ready.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        let third = enqueue(2);
        wait_for(|| {
            let job = load(third);
            assert_eq!((job.attempts, job.last_error), (0, None));
            job.state == jobs::JobState::Queued && job.task.not_before.is_some()
        });
        release.send(()).unwrap();
        third
    });
    wait_for(|| load(third).state == jobs::JobState::Done);
    loop {
        let summary = summaries.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
        if summary.job_id.0 == third.0 {
            assert_eq!(summary.status, benzi_ipc::ScanStatus::Ok);
            break;
        }
    }
    scheduler.shutdown(BACKGROUND_TIMEOUT).unwrap();
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn suggestions_wait_for_the_running_scan_and_keep_ids_when_an_edition_moves() {
    use benzi_core::{
        db::repo::{suggestions, RootId as DbRootId, VolumeId as DbVolumeId, WorkId as DbWorkId},
        scan::{self, ScanRequest},
    };
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::AtomicBool;

    let tmp = tempfile::tempdir().unwrap();
    let segment = "合成路径_日本語_全角Ａ_".repeat(4);
    let root = (0..8).fold(tmp.path().to_path_buf(), |path, _| path.join(&segment));
    assert!(root.as_os_str().encode_wide().count() > 260);
    let name = "[合成作者] 合成试册";
    let old = root.join("before").join(name);
    let new = root.join("after").join(name);
    fs::create_dir_all(&old).unwrap();
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    fs::write(old.join("page.bmp"), synthetic_bmp()).unwrap();

    let (_, rel) = benzi_platform::split_volume_path(&root.canonicalize().unwrap()).unwrap();
    let VolumeInfo { mount, serial, .. } = benzi_platform::volume_of(&root).unwrap();
    let probe = Arc::new(ScanTestProbe {
        volume: benzi_platform::MountedVolume { mount, serial },
        pause: Default::default(),
    });
    let state =
        AppState::open_with_probe(app_config(&tmp.path().join("data")), |_| {}, probe.clone())
            .unwrap();
    let service = state.service().unwrap();
    let deferred_scan = service
        .db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,?1,0)",
                [serial],
            )?;
            tx.execute(
                "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES (1,1,?1,'合成根',0)",
                [rel],
            )?;
            let mut queued =
                crate::jobs::scan_job(DbRootId(1), DbVolumeId(1), ScanMode::Verify, None);
            let now = crate::state::now_ms();
            queued.not_before = Some(now + 300_000);
            jobs::enqueue(tx, &queued, now)
        })
        .unwrap();
    let scan = |mode| {
        scan::run_scan(
            &service.db,
            &ScanRequest {
                root_id: DbRootId(1),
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
    assert_eq!(scan(scan::ScanMode::Full).stats.editions_added, 1);
    scan(scan::ScanMode::Verify);
    let scheduler = start_scan_test_jobs(&service);
    let suggestions = || {
        service
            .db
            .read(|conn| suggestions::for_work(conn, DbWorkId(1)))
            .unwrap()
    };
    wait_for(|| !suggestions().is_empty());
    let original = suggestions()[0].id;
    // 等初始任务结算，确保下一次卷探测来自移动后的扫描。
    wait_for(|| {
        service
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM jobs WHERE id<>?1
                     AND state IN ('queued','running'))",
                    [deferred_scan],
                    |row| row.get(0),
                )?)
            })
            .unwrap()
    });

    fs::rename(old, new).unwrap();
    let (ready, release) = probe.pause_next();
    let scan_job = scheduler
        .enqueue(crate::jobs::scan_job(
            DbRootId(1),
            DbVolumeId(1),
            ScanMode::Incremental,
            None,
        ))
        .unwrap();
    ready.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    let suggest_job = service
        .db
        .write(|tx| {
            let now = crate::state::now_ms();
            // 模拟扫描刚提交旧路径缺失、新路径尚未关联的事务边界。
            tx.execute(
                "UPDATE editions SET status='missing',missing_since=?1",
                [now],
            )?;
            jobs::enqueue_suggestions(tx, &[DbWorkId(1)], now)
        })
        .unwrap();
    let load = |id| {
        service
            .db
            .read(|conn| jobs::get(conn, id))
            .unwrap()
            .unwrap()
    };
    scheduler.wake();
    wait_for(|| {
        let job = load(suggest_job);
        assert_eq!((job.attempts, job.last_error), (0, None));
        job.state == jobs::JobState::Queued && job.task.not_before.is_some()
    });
    assert_eq!(suggestions()[0].id, original);
    // 模拟此前扫描的结算写入失败，留下没有执行者的 running 行。
    service
        .db
        .write(move |tx| {
            tx.execute(
                "UPDATE jobs SET state='running',started_at=?2,not_before=NULL WHERE id=?1",
                (deferred_scan, crate::state::now_ms()),
            )?;
            Ok(())
        })
        .unwrap();
    release.send(()).unwrap();
    wait_for(|| load(scan_job).state == jobs::JobState::Done);
    wait_for(|| load(suggest_job).state == jobs::JobState::Done);
    assert_eq!(load(deferred_scan).state, jobs::JobState::Running);
    let relinked = service
        .db
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM editions WHERE work_id=1 AND status='ok'
                 AND rel_path LIKE 'after/%')",
                [],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .unwrap();
    assert!(relinked);
    assert_eq!(suggestions()[0].id, original);
    scheduler.shutdown(BACKGROUND_TIMEOUT).unwrap();
    state.shutdown();
}

#[test]
fn suggestions_rebuild_returns_a_new_job_only_after_a_cancel_request() {
    use benzi_core::db::repo::{jobs, JobId as DbJobId, WorkId as DbWorkId};

    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::open(app_config(tmp.path()), |_| {}).unwrap();
    let service = state.service().unwrap();
    let (_app, window) = mock_app(state);
    let rebuild = || call::<JobId>(&window, "suggestions_rebuild", json!({}));
    let original = DbJobId(rebuild().0);
    let scope = service
        .db
        .write(|tx| jobs::enqueue_suggestions(tx, &[DbWorkId(1)], 1))
        .unwrap();
    assert_ne!(scope, original);
    assert_eq!(rebuild().0, original.0);
    service
        .db
        .write(move |tx| {
            assert_eq!(
                jobs::take_next(tx, &[jobs::JobResource::Cpu], 2)?
                    .unwrap()
                    .id,
                original
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(rebuild().0, original.0);
    service
        .db
        .write(move |tx| {
            jobs::request_cancel(tx, original, 3)?;
            assert_eq!(jobs::enqueue_suggestions(tx, &[DbWorkId(2)], 4)?, scope);
            Ok(())
        })
        .unwrap();

    let replacement = DbJobId(rebuild().0);
    assert_ne!(replacement, original);
    assert_ne!(replacement, scope);
    assert_eq!(rebuild().0, replacement.0);
    service
        .db
        .write(move |tx| {
            let old = jobs::get(tx, original)?.unwrap();
            assert_eq!(old.state, jobs::JobState::Running);
            assert_eq!(
                old.last_error,
                Some(benzi_core::error::ErrorCode::Cancelled)
            );
            assert_eq!(old.checkpoint, None);
            assert_eq!(jobs::active_id(tx, "suggest_tags:all")?, Some(replacement));
            let new = jobs::get(tx, replacement)?.unwrap();
            assert_eq!(new.state, jobs::JobState::Queued);
            assert_eq!(new.task.payload, Some(json!([])));
            // 重启落实旧全量任务的取消时，局部范围仍只保留一份。
            jobs::recover_cancellations(tx, 5)?;
            assert_eq!(
                jobs::get(tx, original)?.unwrap().state,
                jobs::JobState::Cancelled
            );
            assert_eq!(jobs::active_id(tx, "suggest_tags:all")?, Some(replacement));
            let local = jobs::take_next(tx, &[jobs::JobResource::Cpu], 5)?.unwrap();
            assert_eq!(local.id, scope);
            assert_eq!(local.task.payload, Some(json!([1, 2])));
            assert_eq!(local.task.dedupe_key, None);
            assert_eq!(
                jobs::take_next(tx, &[jobs::JobResource::Cpu], 5)?
                    .unwrap()
                    .id,
                replacement
            );
            assert!(jobs::take_next(tx, &[jobs::JobResource::Cpu], 5)?.is_none());
            Ok(())
        })
        .unwrap();
}

#[test]
fn panic_hook_records_location_and_message_in_the_daily_log() {
    if !in_log_test_child("ipc::tests::panic_hook_records_location_and_message_in_the_daily_log") {
        return;
    }
    let data = tempfile::tempdir().unwrap();
    crate::logging::install(data.path());
    crate::logging::install_panic_hook();
    assert!(std::panic::catch_unwind(|| panic!("合成启动测试异常")).is_err());
    let log = read_logs(data.path());
    assert!(
        log.lines()
            .any(|line| line.contains(" ERROR panic: 位置=tests.rs:")
                && line.contains("消息=合成启动测试异常")),
        "{log}"
    );
}

#[test]
fn online_commands_disabled_by_default() {
    let tmp = tempfile::tempdir().unwrap();
    let (_app, window) = open_app(tmp.path());
    assert_eq!(
        fail(&window, "gallery_search", json!({"args":{"query":"合成"}})),
        benzi_ipc::ErrorCode::OnlineDisabled
    );
    assert_eq!(
        fail(
            &window,
            "gallery_fetch",
            json!({"args":{"workId":1,"link":null}})
        ),
        benzi_ipc::ErrorCode::OnlineDisabled
    );
    assert_eq!(
        fail(&window, "ehtag_update", json!({})),
        benzi_ipc::ErrorCode::OnlineDisabled
    );
    assert!(call::<EhtagStatus>(&window, "ehtag_status", json!({}))
        .version
        .is_none());
}

#[test]
fn online_dictionary_and_mapping_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("ehtag");
    fs::create_dir(&dir).unwrap();
    fs::write(
        dir.join("db.text.json"),
        include_bytes!("../../../crates/core/tests/online.json"),
    )
    .unwrap();
    let (_app, window) = open_app(tmp.path());
    // 未授权在线查找时也应能显示本地已安装的词表。
    assert_eq!(
        call::<EhtagStatus>(&window, "ehtag_status", json!({}))
            .version
            .as_deref(),
        Some("6")
    );
    let settings = json!({"enabled":true,"newTagName":"zh","contentLimit":15});
    call::<OnlineSettings>(&window, "online_settings_set", json!({"args":settings}));
    assert_eq!(
        call::<Value>(&window, "online_settings_get", json!({})),
        settings
    );
    assert_eq!(
        call::<EhtagStatus>(&window, "ehtag_status", json!({}))
            .version
            .as_deref(),
        Some("6")
    );
    let list = |search: Option<&str>, unmapped: bool| {
        call::<Vec<OnlineTag>>(
            &window,
            "online_tags_map_list",
            json!({"args":{"search":search,"unmapped":unmapped}}),
        )
    };
    assert_eq!(list(Some("合成蓝"), false)[0].raw, "synthetic blue");
    let change = |action: &str, target: Option<&str>| {
        let args = json!({"action":action,"target":target,"namespace":"artist",
                  "raw":"synthetic blue","namespaceOverride":null});
        call::<()>(&window, "online_tags_map_set", json!({"args":args}))
    };
    change("add", None);
    assert_eq!(list(None, true)[0].encounters, 0);
    change("map", Some("合成甲"));
    change("map", Some("合成乙"));
    assert!(list(None, true).is_empty());
    assert_eq!(list(None, false)[0].target.as_ref().unwrap().name, "合成乙");
    let aliases = call::<Vec<TagAliasDto>>(&window, "tag_aliases_list", json!({}));
    assert_eq!(aliases.len(), 1);
    assert_eq!(aliases[0].pattern, "synthetic blue");
}

#[cfg(windows)]
#[test]
fn local_import_discovery_through_ipc() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("synthetic");
    let folder = root.join("subset").join("work");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("01.bmp"), synthetic_bmp()).unwrap();
    let xml =
        "<ComicInfo><Tags>artist:alpha, character:bravo</Tags><PageCount>1</PageCount></ComicInfo>";
    fs::write(folder.join("ComicInfo.xml"), xml).unwrap();
    let (app, window) = open_app(&tmp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":root}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });
    let status = || call::<LocalImportStatus>(&window, "local_import_status", json!({}));
    let initial = status();
    let uid = initial.library_uid;
    let mut rules = initial.rules;
    rules.author = LocalImportMode::Auto;
    call::<LocalImportStatus>(
        &window,
        "local_import_save",
        json!({"args":{"libraryUid":uid,"enabled":true,"onScan":false,"rules":rules,"confirmAuto":true}}),
    );
    let dirs: Vec<String> = call(
        &window,
        "local_import_folders",
        json!({"args":{"libraryUid":uid,"rootId":root.id}}),
    );
    assert_eq!(dirs, ["subset"]);
    let mut selection = json!({"libraryUid":uid,"rootId":root.id,"directory":"../outside","recursive":false,"workIds":[],"excludedRawTags":[]});
    assert_eq!(
        fail(&window, "local_import_discover", json!({"args":selection})),
        ErrorCode::InvalidArgument
    );
    selection["directory"] = json!("subset");
    selection["checkId"] = json!("first");
    let old: LocalImportDiscovery =
        call(&window, "local_import_discover", json!({"args":selection}));
    selection["checkId"] = json!("second");
    let first: LocalImportDiscovery =
        call(&window, "local_import_discover", json!({"args":selection}));
    assert_ne!(old.sample.token, first.sample.token);
    assert_eq!(
        fail(
            &window,
            "local_import_recalculate",
            json!({"args":{"selection":selection,"token":old.sample.token}})
        ),
        ErrorCode::Conflict
    );
    assert_eq!(
        fail(
            &window,
            "local_import_cancel_check",
            json!({"args":{"libraryUid":uid,"checkId":"first"}})
        ),
        ErrorCode::Conflict
    );
    let mut wrong = selection.clone();
    wrong["libraryUid"] = json!("foreign");
    assert_eq!(
        fail(
            &window,
            "local_import_recalculate",
            json!({"args":{"selection":wrong,"token":first.sample.token}})
        ),
        ErrorCode::Conflict
    );
    assert_eq!((first.valid_works, first.sample.counts.added), (1, 1));
    let progress: LocalImportProgress = call(&window, "local_import_progress", json!({}));
    assert_eq!((progress.checked, progress.total), (1, 1));
    selection["excludedRawTags"] = json!(["artist:alpha"]);
    let updated: LocalImportDiscovery = call(
        &window,
        "local_import_recalculate",
        json!({"args":{"selection":selection,"token":first.sample.token}}),
    );
    assert_eq!(
        (
            updated.sample.counts.added,
            updated.sample.counts.pending,
            updated.sample.counts.skipped
        ),
        (0, 1, 0)
    );
    assert!(updated.sample.works[0]
        .tags
        .iter()
        .any(|d| d.raw_tag == "artist:alpha" && d.action == "excluded" && d.namespace == "author"));
    assert!(status().batches.is_empty());
    let submit = |token: &str| json!({"args":{"selection":selection,"token":token,"full":false}});
    assert_eq!(
        fail(&window, "local_import_execute", submit(&first.sample.token)),
        ErrorCode::Conflict
    );
    let batch: LocalImportStarted = call(
        &window,
        "local_import_execute",
        submit(&updated.sample.token),
    );
    wait_for(|| status().batches[0].state == "completed");
    let result = status().batches.remove(0);
    assert_eq!((result.counts.added, result.counts.pending), (0, 1));
    assert_eq!(
        fail(
            &window,
            "local_import_execute",
            submit(&updated.sample.token)
        ),
        ErrorCode::Conflict
    );
    let undo: LocalImportUndo = call(
        &window,
        "local_import_undo",
        json!({"args":{"libraryUid":uid,"batchId":batch.batch_id,"confirm":true}}),
    );
    assert_eq!(undo.removable, 1);
    assert_eq!(
        fs::read_to_string(folder.join("ComicInfo.xml")).unwrap(),
        xml
    );
}

#[test]
fn local_import_preview_apply_and_undo_through_ipc() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("synthetic");
    let folder = root.join("sample");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("01.bmp"), synthetic_bmp()).unwrap();
    let xml =
        "<ComicInfo><Tags>artist:alpha, character:bravo</Tags><PageCount>1</PageCount></ComicInfo>";
    fs::write(folder.join("ComicInfo.xml"), xml).unwrap();
    let (app, window) = open_app(&tmp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":root}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });
    let status = || call::<LocalImportStatus>(&window, "local_import_status", json!({}));
    let initial = status();
    assert!(!initial.enabled);
    let uid = &initial.library_uid;
    let mut rules = initial.rules;
    rules.author = LocalImportMode::Auto;
    let save = |confirm| json!({"args":{"libraryUid":uid,"enabled":true,"onScan":false,"rules":rules,"confirmAuto":confirm}});
    assert_eq!(
        fail(&window, "local_import_save", save(false)),
        ErrorCode::InvalidArgument
    );
    assert!(call::<LocalImportStatus>(&window, "local_import_save", save(true)).auto_confirmed);
    let scope = json!({"args":{"libraryUid":uid,"rootId":root.id}});
    let sample: LocalImportSample = call(&window, "local_import_preview", scope);
    assert_eq!(
        (
            sample.counts.valid,
            sample.counts.added,
            sample.counts.pending
        ),
        (1, 1, 1)
    );
    assert!(status().batches.is_empty());
    let work = json!({"args":{"workId":sample.works[0].work_id}});
    let suggestions =
        || call::<Vec<sourced::SuggestionDto>>(&window, "suggestions_for_work", work.clone());
    assert!(!suggestions()
        .iter()
        .any(|s| s.origin == SuggestionOrigin::Local));
    let start = |token: &str| json!({"args":{"libraryUid":uid,"rootId":root.id,"token":token,"full":false}});
    assert_eq!(
        fail(&window, "local_import_start", start("expired")),
        ErrorCode::Conflict
    );
    let batch = call::<LocalImportStarted>(&window, "local_import_start", start(&sample.token));
    wait_for(|| status().batches[0].state == "completed");
    assert!(suggestions()
        .iter()
        .any(|s| s.origin == SuggestionOrigin::Local
            && s.source_provider.as_deref() == Some("local")));
    let undo = |confirm: bool| {
        call::<LocalImportUndo>(
            &window,
            "local_import_undo",
            json!({"args":{"libraryUid":uid,"batchId":batch.batch_id,"confirm":confirm}}),
        )
    };
    assert_eq!(undo(false).removable, 2);
    assert_eq!(undo(true).removable, 2);
    assert_eq!(undo(true).removable, 0);
    assert!(!suggestions()
        .iter()
        .any(|s| s.origin == SuggestionOrigin::Local));
    assert_eq!(
        fs::read_to_string(folder.join("ComicInfo.xml")).unwrap(),
        xml
    );
}

#[test]
fn local_mapping_batch_and_rescan_through_ipc() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let root = tmp.path().join("synthetic");
    let folder = root.join("sample");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(data.join("ehtag")).unwrap();
    fs::write(
        data.join("ehtag/db.text.json"),
        include_bytes!("../../../crates/core/tests/online.json"),
    )
    .unwrap();
    fs::write(folder.join("01.bmp"), synthetic_bmp()).unwrap();
    let xml="<ComicInfo><Tags>artist:Synthetic Blue, plain, hidden, nextword</Tags><PageCount>1</PageCount></ComicInfo>";
    fs::write(folder.join("ComicInfo.xml"), xml).unwrap();
    let (app, window) = open_app(&data);
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    let status = || call::<LocalImportStatus>(&window, "local_import_status", json!({}));
    let init = status();
    let uid = &init.library_uid;
    let mut rules = init.rules;
    rules.author = LocalImportMode::Auto;
    rules.content = LocalImportMode::Auto;
    let args = json!({"args":{"libraryUid":uid,"enabled":true,"onScan":true,"rules":rules,"confirmAuto":true}});
    call::<LocalImportStatus>(&window, "local_import_save", args);
    let list = || {
        call::<Vec<LocalMapping>>(
            &window,
            "local_mapping_list",
            json!({"args":{"libraryUid":uid}}),
        )
    };
    let save = |changes: Value| json!({"args":{"libraryUid":uid,"changes":changes}});
    let map = |raw: &str, name: &str| json!({"rawTag":raw,"action":"map","namespace":"content","name":name});
    let block = json!({"rawTag":"hidden","action":"block","namespace":null,"name":null});
    let mut wrong = save(json!([block]));
    wrong["args"]["libraryUid"] = json!("wrong");
    assert_eq!(
        fail(&window, "local_mapping_save", wrong),
        ErrorCode::Conflict
    );
    assert_eq!(
        fail(
            &window,
            "local_mapping_save",
            save(json!([block, map("plain", " ")]))
        ),
        ErrorCode::InvalidArgument
    );
    assert!(list().is_empty());
    let saved = call::<Vec<LocalMapping>>(
        &window,
        "local_mapping_save",
        save(json!([block, map("ＰＬＡＩＮ", "通用词")])),
    );
    assert_eq!(saved.len(), 2);
    assert_eq!(list(), saved);
    let root: RootDto = call(&window, "roots_add", json!({"args":{"path":root}}));
    wait_for(|| {
        status()
            .batches
            .first()
            .is_some_and(|b| b.state == "completed" && b.counts.added == 2 && b.counts.blocked == 1)
    });
    let scope = json!({"args":{"libraryUid":uid,"rootId":root.id}});
    let old = call::<LocalImportSample>(&window, "local_import_preview", scope.clone());
    let work = json!({"args":{"workId":old.works[0].work_id}});
    let names = || {
        call::<WorkDetail>(&window, "work_get", work.clone())
            .tags
            .into_iter()
            .map(|t| t.tag.name)
            .collect::<Vec<_>>()
    };
    assert!(names().contains(&"合成蓝".to_owned()));
    assert!(names().contains(&"通用词".to_owned()));
    let clear = json!({"rawTag":"hidden","action":"clear","namespace":null,"name":null});
    call::<Vec<LocalMapping>>(
        &window,
        "local_mapping_save",
        save(json!([clear, map("nextword", "新增词")])),
    );
    assert_eq!(list().len(), 2);
    assert_eq!(
        fail(
            &window,
            "local_import_start",
            json!({"args":{"libraryUid":uid,"rootId":root.id,"token":old.token,"full":false}})
        ),
        ErrorCode::Conflict
    );
    let sample = call::<LocalImportSample>(&window, "local_import_preview", scope);
    assert_eq!(sample.counts.blocked, 0);
    assert_eq!(sample.counts.added, 1);
    call::<JobId>(
        &window,
        "roots_rescan",
        json!({"args":{"rootId":root.id,"mode":"full"}}),
    );
    wait_for(|| names().contains(&"新增词".to_owned()));
    assert_eq!(names().len(), 3);
    let vocab = || {
        call::<LocalVocabulary>(
            &window,
            "local_vocabulary",
            json!({"args":{"libraryUid":uid}}),
        )
    };
    wait_for(|| vocab().cancellable_batch_ids.is_empty());
    let before = vocab();
    let term = before
        .rows
        .iter()
        .find(|r| r.raw_tag == "artist:Synthetic Blue")
        .unwrap();
    assert_eq!(term.translation.as_deref(), Some("合成蓝"));
    assert_eq!(term.work_count, 1);
    let id = term.target.as_ref().unwrap().id;
    let mut request = json!({"args":{"libraryUid":uid,"tagId":id,"oldNamespace":"author","oldName":"合成蓝","namespace":"circle","name":"新蓝","token":null}});
    let first = call::<TagsChange>(&window, "tags_change", request.clone());
    assert_eq!(first.raw_tags, ["artist:Synthetic Blue"]);
    assert_eq!(first.tag.work_count, 1);
    assert!(first.conflict.is_none());
    let block =
        json!({"rawTag":"artist:Synthetic Blue","action":"block","namespace":null,"name":null});
    call::<Vec<LocalMapping>>(&window, "local_mapping_save", save(json!([block])));
    request["args"]["token"] = json!(first.token);
    assert_eq!(
        fail(&window, "tags_change", request.clone()),
        ErrorCode::Conflict
    );
    assert!(names().contains(&"合成蓝".to_string()));
    request["args"]["token"] = Value::Null;
    let next = call::<TagsChange>(&window, "tags_change", request.clone());
    request["args"]["token"] = json!(next.token);
    let result = call::<TagsChange>(&window, "tags_change", request);
    assert_eq!(result.tag.id, id);
    assert_eq!(result.tag.namespace, TagNamespace::Circle);
    assert!(names().contains(&"新蓝".to_string()));
    let scope = json!({"args":{"libraryUid":uid,"rootId":root.id}});
    let after = call::<LocalImportSample>(&window, "local_import_preview", scope.clone());
    assert!(after.works[0]
        .tags
        .iter()
        .any(|t| t.action == "blocked" && t.name == "新蓝"));
    let restore =
        json!({"rawTag":"artist:Synthetic Blue","action":"clear","namespace":null,"name":null});
    call::<Vec<LocalMapping>>(&window, "local_mapping_save", save(json!([restore])));
    let after = call::<LocalImportSample>(&window, "local_import_preview", scope);
    assert!(after.works[0]
        .tags
        .iter()
        .any(|t| t.action == "existing" && t.name == "新蓝"));
    assert_eq!(after.counts.added, 0);
    assert!(call::<Vec<WorkOnlineRefDto>>(&window, "metadata_refs_list", work).is_empty());
    assert_eq!(
        fs::read_to_string(folder.join("ComicInfo.xml")).unwrap(),
        xml
    );
}

#[test]
fn plugin_config_round_trip_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let (_app, window) = open_app(tmp.path());
    let defaults = call::<Value>(&window, "plugins_list", json!({}));
    assert_eq!(defaults["onlineEnabled"], false);
    assert_eq!(defaults["timeoutSecs"], 15);
    assert_eq!(defaults["plugins"][0]["id"], "eh");
    assert_eq!(defaults["plugins"][2]["id"], "hitomi");
    assert_eq!(defaults["plugins"][2]["enabled"], true);
    assert_eq!(defaults["plugins"][2]["supportsSearch"], true);
    for (secs, url) in [
        (4, ""),
        (61, ""),
        (15, "file:///tmp"),
        (15, "https://"),
        (15, "http:///bad"),
        (15, "socks5://localhost:5"),
        (15, "https://proxy.invalid/path"),
        (15, "broken"),
    ] {
        assert_eq!(
            fail(
                &window,
                "plugins_set_config",
                json!({"args":{"sources":[],"timeoutSecs":secs,"proxyUrl":url}})
            ),
            benzi_ipc::ErrorCode::InvalidArgument
        );
    }
    assert_eq!(call::<Value>(&window, "plugins_list", json!({})), defaults);
    let args = json!({"sources":[{"id":"hitomi","enabled":true},{"id":"unknown","enabled":true},{"id":"eh","enabled":false},{"id":"eh","enabled":true}],"timeoutSecs":60,"proxyUrl":" http://127.0.0.1:8888 "});
    let result = call::<Value>(&window, "plugins_set_config", json!({"args":args}));
    assert_eq!(result["plugins"].as_array().unwrap().len(), 4);
    assert_eq!(result["plugins"][0]["id"], "hitomi");
    assert_eq!(result["plugins"][1]["enabled"], false);
    assert_eq!(result["plugins"][2]["id"], "chaika");
    assert_eq!(result["plugins"][2]["supportedKinds"], json!(["comic"]));
    assert_eq!(result["timeoutSecs"], 60);
    assert_eq!(result["proxyUrl"], "http://127.0.0.1:8888");
    assert_eq!(call::<Value>(&window, "plugins_list", json!({})), result);
    call::<OnlineSettings>(
        &window,
        "online_settings_set",
        json!({"args":{"enabled":true,"newTagName":"zh","contentLimit":10}}),
    );
    assert_eq!(
        call::<Value>(&window, "plugins_list", json!({}))["onlineEnabled"],
        true
    );
}

#[test]
fn offline_pack_round_trip_preserves_tags_and_history() {
    use benzi_core::db::repo::{settings, tags::TagNamespace};
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let library = tmp.path().join("library");
    fs::create_dir(&library).unwrap();
    fs::create_dir(&data).unwrap();
    let source = library.join("sample.json");
    let content = r#"[{"gid":123,"title":"合成作品","tags":["artist:synthetic","group:example"]}]"#;
    fs::write(&source, content).unwrap();
    let state = AppState::open(
        config::AppInfo {
            library: Some(library.clone()),
            library_readable: true,
            ..app_config(&data)
        },
        |_| {},
    )
    .unwrap();
    let (app, window) = mock_app(state);
    let service = app.state::<AppState>().service().unwrap();
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,17,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES (1,1,'synthetic','合成',0);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at)
                 VALUES (1,'合成','合成',0,0),(2,'合成二','合成二',0,0);
                 INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                      page_count,added_at,updated_at,seen_scan_id)
                 VALUES (1,1,1,'synthetic-edition','合成','zip',100,20,4,0,0,1);",
            )?;
            let mut opts = settings::get(tx)?;
            opts.suggest_auto_accept = vec![TagNamespace::Author];
            settings::set(tx, &opts, 1)
        })
        .unwrap();
    let work = json!({"args":{"workId":1}});
    let query = |id: &str| json!({"args":{"workId":1,"query":"合成","providers":[id]}});
    let preview = json!({"args":{"workId":1,"provider":"offline_eh","externalId":"123","extraJson":null,"directInput":null}});
    assert_eq!(
        call::<Value>(&window, "offline_packs_list", json!({}))[0]["installed"],
        false
    );
    assert_eq!(
        call::<Value>(&window, "metadata_search", query("offline_eh"))["errors"][0]["message"],
        "尚未导入离线数据包"
    );
    assert_eq!(
        fail(&window, "metadata_preview", preview.clone()),
        benzi_ipc::ErrorCode::NotFound
    );
    assert!(!data.join("offline_packs").exists());
    assert_eq!(
        fail(
            &window,
            "offline_packs_uninstall",
            json!({"args":{"packId":"../library"}})
        ),
        benzi_ipc::ErrorCode::InvalidArgument
    );
    assert_eq!(
        call::<Value>(
            &window,
            "offline_packs_import",
            json!({"args":{"packId":"offline_eh","path":source}})
        )["itemCount"],
        1
    );
    for provider in ["eh", "chaika"] {
        assert_eq!(
            fail(&window, "metadata_search", query(provider)),
            benzi_ipc::ErrorCode::OnlineDisabled
        );
    }
    let result = call::<Value>(&window, "metadata_search", query("offline_eh"));
    assert_eq!(result["candidates"][0]["externalId"], "123");
    let change = |action: &str| {
        call::<()>(
            &window,
            "online_tags_map_set",
            json!({"args":{"namespace":"artist","raw":"synthetic","action":action,
                           "target":null,"namespaceOverride":null}}),
        );
        let rows = call::<Vec<OnlineTag>>(
            &window,
            "online_tags_map_list",
            json!({"args":{"search":null,"unmapped":false}}),
        );
        rows.into_iter()
            .find(|row| row.namespace == "artist" && row.raw == "synthetic")
            .unwrap()
            .pref
    };
    assert_eq!(change("skip").as_deref(), Some("skip"));
    let blocked = call::<Value>(&window, "metadata_preview", preview.clone());
    let artist = |diff: &Value| {
        diff["tags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tag| tag["rawTag"] == "artist:synthetic")
            .unwrap()
            .clone()
    };
    let tag = artist(&blocked);
    assert_eq!(tag["status"], "skipped");
    assert_eq!(tag["reason"], "不导入");
    assert_eq!(tag["defaultSelected"], false);
    let mut other = preview.clone();
    other["args"]["workId"] = json!(2);
    let other_diff = call::<Value>(&window, "metadata_preview", other);
    assert_eq!(artist(&other_diff)["status"], "skipped");
    let stale_apply = call::<MetadataApplyResult>(
        &window,
        "metadata_apply",
        json!({"args":{"workId":2,"provider":"offline_eh","externalId":"123","extraJson":other_diff["extraJson"],"tags":[{"rawTag":"artist:synthetic"}]}}),
    );
    assert_eq!(stale_apply.skipped, 1);
    assert_eq!(
        (stale_apply.auto_accepted, stale_apply.added_suggestions),
        (0, 0)
    );
    assert_eq!(change("clear"), None);
    let diff = call::<Value>(&window, "metadata_preview", preview);
    assert_eq!(artist(&diff)["status"], "new");
    assert_eq!(artist(&diff)["defaultSelected"], true);
    assert_eq!(diff["tags"].as_array().unwrap().len(), 2);
    let selected: Vec<_> = diff["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| json!({"rawTag":t["rawTag"]}))
        .collect();
    let applied = call::<MetadataApplyResult>(
        &window,
        "metadata_apply",
        json!({"args":{"workId":1,"provider":"offline_eh","externalId":"123","extraJson":diff["extraJson"],"tags":selected}}),
    );
    assert_eq!((applied.auto_accepted, applied.added_suggestions), (1, 1));
    let read = || {
        let tags = call::<WorkDetail>(&window, "work_get", work.clone()).tags;
        let suggestions = call::<Value>(&window, "suggestions_for_work", work.clone());
        let refs = call::<Value>(&window, "metadata_refs_list", work.clone());
        assert_eq!(tags.len(), 1);
        assert_eq!(suggestions[0]["sourceProvider"], "offline_eh");
        assert_eq!(refs[0]["provider"], "offline_eh");
        json!([tags, suggestions, refs])
    };
    let before = read();
    assert_eq!(
        call::<Value>(
            &window,
            "offline_packs_uninstall",
            json!({"args":{"packId":"offline_eh"}})
        )["installed"],
        false
    );
    assert_eq!(read(), before);
    assert!(!data.join("offline_packs").exists());
    assert_eq!(fs::read_to_string(source).unwrap(), content);
    assert_eq!(fs::read_dir(library).unwrap().count(), 1);
}

#[test]
fn metadata_confirmation_exposes_source_on_both_suggestion_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let (app, window) = open_app(tmp.path());
    let service = app.state::<AppState>().service().unwrap();
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'合成','合成',0,0)",
            )?;
            Ok(())
        })
        .unwrap();
    let work = json!({"args":{"workId":1}});
    assert_eq!(
        call::<Value>(&window, "metadata_refs_list", work.clone()),
        json!([])
    );
    assert_eq!(
        fail(
            &window,
            "metadata_search",
            json!({"args":{"workId":1,"query":"合成","providers":["eh"]}})
        ),
        benzi_ipc::ErrorCode::OnlineDisabled
    );
    call::<OnlineSettings>(
        &window,
        "online_settings_set",
        json!({"args":{"enabled":true,"newTagName":"zh","contentLimit":15}}),
    );
    let args = json!({"args":{"workId":1,"provider":"chaika","externalId":"21","extraJson":null,"tags":[{"rawTag":"artist:synthetic"}]}});
    assert_eq!(
        fail(&window, "metadata_apply", args.clone()),
        ErrorCode::Conflict
    );
    // 模拟在线来源返回的预览，全程离线。真实离线包预览在同文件的前一用例覆盖。
    let context = app
        .state::<AppState>()
        .desktop()
        .unwrap()
        .context("main")
        .unwrap()
        .unwrap();
    let receipt = Receipt::new(context, app.state::<Arc<Credentials>>().inner().clone());
    receipt
        .remember_metadata(
            WorkId(1),
            &MetadataPreviewDto {
                provider: "chaika".into(),
                external_id: "21".into(),
                extra_json: None,
                title: "合成".into(),
                title_jpn: None,
                category: None,
                page_count: None,
                tags: vec![MetadataTagDiffDto {
                    raw_tag: "artist:synthetic".into(),
                    name: "synthetic".into(),
                    namespace: Some(TagNamespace::Author),
                    status: MetadataTagStatus::New,
                    reason: String::new(),
                    provider: "chaika".into(),
                    default_selected: true,
                    online_alias: None,
                }],
            },
        )
        .unwrap();
    assert_eq!(
        call::<MetadataApplyResult>(&window, "metadata_apply", args.clone()).added_suggestions,
        1
    );
    assert_eq!(
        call::<MetadataApplyResult>(&window, "metadata_apply", args).skipped,
        1
    );
    assert_eq!(
        call::<Value>(&window, "metadata_refs_list", work.clone())[0]["provider"],
        "chaika"
    );
    let items = call::<Value>(&window, "suggestions_for_work", work);
    assert_eq!(items[0]["sourceProvider"], "chaika");
    let page = call::<Value>(
        &window,
        "suggestions_list",
        json!({"args":{"namespace":null,"highOnly":false,"cursor":null,"limit":100}}),
    );
    assert_eq!(page["works"][0]["items"], items);
}

#[cfg(windows)]
#[test]
fn prune_missing_collects_only_orphan_thumbnails() {
    use benzi_core::db::repo::{thumbs as cache, EditionId as DbEditionId};
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,1);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES(1,1,'a','a',1),(2,1,'b','b',1);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'a','a',1,1),(2,'b','b',1,1);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,
                 size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
             VALUES(1,1,1,'a','a','folder',1,1,1,'missing',1,1,1),
                   (2,2,2,'b','b','folder',1,1,1,'ok',1,1,1);",
            )?;
            Ok(())
        })
        .unwrap();
    service
        .thumbs
        .write(|tx| {
            for id in [1, 2] {
                cache::put(
                    tx,
                    &cache::NewCover {
                        edition_id: DbEditionId(id),
                        cover: cache::Cover {
                            rev: "0123456789abcdef".into(),
                            bytes: vec![1],
                        },
                        page_index: 0,
                        width: 1,
                        height: 1,
                        created_at: 1,
                    },
                )?;
            }
            cache::record_failure(
                tx,
                &cache::CoverFailure {
                    edition_id: DbEditionId(1),
                    rev: "fedcba9876543210".into(),
                    code: benzi_core::error::ErrorCode::Internal,
                    failed_at: 2,
                },
            )
        })
        .unwrap();
    for kind in ["scan_full", "scan_incremental", "verify", "restore_index"] {
        let job_id = service
            .db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO jobs(kind,priority,state,resource,target_kind,target_id,created_at,updated_at)
                     VALUES(?1,1,'running','cpu','root',1,1,1)",
                    [kind],
                )?;
                Ok(tx.last_insert_rowid())
            })
            .unwrap();
        for root in [None, Some(1)] {
            assert_eq!(
                fail(
                    &window,
                    "roots_prune_missing",
                    json!({"args":{"rootId":root}})
                ),
                benzi_ipc::ErrorCode::Busy,
                "{kind}"
            );
        }
        let other: benzi_ipc::PruneMissingResult =
            call(&window, "roots_prune_missing", json!({"args":{"rootId":2}}));
        assert_eq!(other.editions_removed, 0, "{kind}");
        service
            .db
            .write(move |tx| {
                tx.execute("UPDATE jobs SET state='done' WHERE id=?1", [job_id])?;
                Ok(())
            })
            .unwrap();
    }
    let result: benzi_ipc::PruneMissingResult = call(
        &window,
        "roots_prune_missing",
        json!({"args":{"rootId":null}}),
    );
    assert_eq!((result.editions_removed, result.works_removed), (1, 1));
    let cover = |id| {
        service
            .thumbs
            .read(|conn| cache::get(conn, DbEditionId(id)))
            .unwrap()
    };
    wait_for(|| cover(1).is_none());
    assert!(cover(2).is_some());
    assert!(service
        .thumbs
        .read(|conn| cache::get_failure(conn, DbEditionId(1), "fedcba9876543210"))
        .unwrap()
        .is_none());
    state.shutdown();
}
