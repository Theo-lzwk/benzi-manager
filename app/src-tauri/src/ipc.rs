use benzi_ipc::*;
use std::path::Path;
use tauri::{Builder, Runtime, State};

fn path_string(path: &Path) -> Result<String, IpcError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| IpcError::new(ErrorCode::PathNotUnicode, "目录路径不是有效的 Unicode"))
}

fn app_info_dto(info: &benzi_core::config::AppInfo) -> Result<AppInfo, IpcError> {
    Ok(AppInfo {
        version: info.version.into(),
        data_dir: path_string(&info.data_dir)?,
        library: info.library.as_deref().map(path_string).transpose()?,
        library_readable: info.library_readable,
        schema_version: 0,
    })
}

fn not_implemented() -> IpcError {
    IpcError::new(ErrorCode::NotImplemented, "此功能尚未实现")
}

macro_rules! tauri_command {
    (state $name:ident() -> $returns:ty) => {
        #[tauri::command]
        fn $name(info: State<'_, benzi_core::config::AppInfo>) -> Result<$returns, IpcError> {
            app_info_dto(info.inner())
        }
    };
    (sync $name:ident($($args:ty)?) -> $returns:ty) => {
        tauri_command!(@stub [] $name($($args)?) -> $returns);
    };
    (async $name:ident($($args:ty)?) -> $returns:ty) => {
        tauri_command!(@stub [async] $name($($args)?) -> $returns);
    };
    (@stub [$($qualifier:tt)*] $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        $($qualifier)* fn $name(args: $args) -> Result<$returns, IpcError> {
            let _ = args;
            Err(not_implemented())
        }
    };
    (@stub [$($qualifier:tt)*] $name:ident() -> $returns:ty) => {
        #[tauri::command]
        $($qualifier)* fn $name() -> Result<$returns, IpcError> {
            Err(not_implemented())
        }
    };
}

macro_rules! register_commands {
    ($($kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        $(tauri_command!($kind $name($($args)?) -> $returns);)+

        /// 为正式应用和模拟运行时注册相同的命令。
        pub(super) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
            builder.invoke_handler(tauri::generate_handler![$($name),+])
        }
    };
}

benzi_ipc::ipc_commands!(register_commands);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use tauri::{
        ipc::CallbackFn,
        test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY},
        webview::InvokeRequest,
        WebviewWindowBuilder,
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

    #[cfg(windows)]
    #[test]
    fn windows_paths_preserve_long_unicode_names_and_reject_unpaired_surrogates() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

        let path = format!(r"\\?\C:\{}全角", r"テスト\数据\".repeat(50));
        assert_eq!(path_string(Path::new(&path)).unwrap(), path);

        let invalid = PathBuf::from(OsString::from_wide(&[0xd800]));
        assert_eq!(
            path_string(&invalid).unwrap_err().code,
            ErrorCode::PathNotUnicode
        );
    }

    #[test]
    fn main_window_can_listen_and_unlisten_with_app_permissions() {
        let app = mock_builder()
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .data_directory(std::env::temp_dir())
            .build()
            .unwrap();
        let event = EVENTS[0].name;
        let id: u32 = get_ipc_response(
            &webview,
            request(
                "plugin:event|listen",
                json!({
                    "event": event, "target": { "kind": "Any" }, "handler": 1
                }),
            ),
        )
        .unwrap()
        .deserialize()
        .unwrap();
        get_ipc_response(
            &webview,
            request(
                "plugin:event|unlisten",
                json!({ "event": event, "eventId": id }),
            ),
        )
        .unwrap();
    }

    #[test]
    fn invokes_every_command_through_the_registered_handler() {
        let info = benzi_core::config::AppInfo {
            version: "0.0.5-test",
            data_dir: "测试/数据".into(),
            library: Some("测试/资料".into()),
            library_readable: true,
        };
        let fixtures: Value =
            serde_json::from_str(include_str!("../../crates/ipc/tests/wire-fixtures.json"))
                .unwrap();
        let app = register(mock_builder())
            .manage(info)
            .build(mock_context(noop_assets()))
            .unwrap();
        let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let stub = json!({
            "code": "not_implemented",
            "message": "此功能尚未实现",
            "detail": null,
            "retryable": false,
        });

        for command in COMMANDS {
            let body = match command.args_type() {
                Some(args) => json!({
                    "args": fixtures.get(&args).unwrap_or_else(|| panic!("缺少 {args} 的测试数据")),
                }),
                None => json!({}),
            };
            let result = get_ipc_response(&webview, request(command.name, body));
            if command.name == "app_info" {
                let value: Value = result.unwrap().deserialize().unwrap();
                assert_eq!(
                    value,
                    json!({
                        "version": "0.0.5-test",
                        "dataDir": "测试/数据",
                        "library": "测试/资料",
                        "libraryReadable": true,
                        "schemaVersion": 0,
                    })
                );
            } else {
                assert_eq!(result.unwrap_err(), stub, "{}", command.name);
            }
        }
    }
}
