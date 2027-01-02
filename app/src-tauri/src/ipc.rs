use crate::{
    error::{error, path_string, wire_code, with_cause},
    logging, protocol, reveal,
    state::{AppState, Service},
};
use benzi_core::{db::repo::EditionId as DbEditionId, error::ErrorCode as CoreCode};
use benzi_ipc::*;
use std::sync::Arc;
use tauri::{Builder, Manager, Runtime, State};

mod caller;
mod credentials;
mod reading_tags;
use caller::{Bound, Caller};
use credentials::{Credentials, Operation, Receipt};

macro_rules! tauri_command {
    (bootstrap $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(caller: Caller<R>) -> Result<$returns, IpcError> {
            background(move || {
                let host = caller.window.state::<AppState>();
                Ok(crate::management::bootstrap(&host, caller.window.label()))
            }).await
        }
    };
    (management $name:ident($($args:ty)?) -> $returns:ty, $invoke:ident) => {
        caller::dispatch($invoke, stringify!($name), tauri_command!(@parse $($args)?),
            |m, _args| -> Result<$returns, IpcError> { m.$name($(tauri_command!(@argument _args $args))?) })
    };
    (@parse) => { |_| Ok(()) };
    (@parse $args:ty) => { |item| <$args as tauri::ipc::CommandArg<'_, _>>::from_command(item) };
    (@argument $arg:ident $args:ty) => { $arg };
    (updater_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            bound: Bound,
            app: tauri::AppHandle<R>,
            state: State<'_, AppState>,
        ) -> Result<$returns, IpcError> {
            crate::updater::$name(&app, &state, bound.request, bound.receipt.context).await
        }
    };
    (window_command window_set_fullscreen($args:ty) -> $returns:ty) => {
        // 在窗口线程内连贯执行全屏切换与 DWM 圆角更新。
        #[tauri::command]
        fn window_set_fullscreen<R: Runtime>(
            caller: Caller<R>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            crate::window::window_set_fullscreen(caller.window.app_handle().clone(), args)
        }
    };
    (window_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            caller: Caller<R>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            crate::window::$name(caller.window.app_handle().clone(), args)
        }
    };
    (window_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(caller: Caller<R>) -> Result<$returns, IpcError> {
            crate::window::$name(caller.window.app_handle().clone())
        }
    };
    (log_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(_caller: Caller<R>, args: $args) -> Result<$returns, IpcError> {
            background(move || Ok(logging::report(args))).await
        }
    };
    (open_logs_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(_caller: Caller<R>, state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let data = state.verified_data_dir().ok_or_else(|| error(CoreCode::PathNotAllowed))?.to_owned();
            let open_logs = state.logs_opener;
            background(move || open_logs(&data)).await
        }
    };
    (open_data_dir_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(_caller: Caller<R>, state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let path = state.verified_data_dir().ok_or_else(|| error(CoreCode::PathNotAllowed))?.to_owned();
            let open = state.data_dir_opener;
            background(move || open(&path)).await
        }
    };
    (reveal_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(bound: Bound, state: State<'_, AppState>, args: $args) -> Result<$returns, IpcError> {
            let launch = state.explorer_launcher.ok_or_else(|| error(CoreCode::NotImplemented))?;
            bound.run(move |op| reveal::$name(op.service, args, launch)).await
        }
    };
    (page_probe_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(bound: Bound, args: $args) -> Result<$returns, IpcError> {
            let Ok(index) = u32::try_from(args.index) else {
                return Ok(Some(ErrorCode::InvalidArgument));
            };
            let result = tauri::async_runtime::spawn_blocking(move || {
                benzi_core::protocol::page_probe(
                    &protocol::bound(bound.request),
                    DbEditionId(args.edition_id.0),
                    index,
                )
            }).await;
            Ok(match result {
                Ok(probe) => probe.err().map(wire_code),
                Err(_) => Some(ErrorCode::Internal),
            })
        }
    };
    (restart_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            bound: Bound,
            app: tauri::AppHandle<R>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            background(move || caller::restore(app,bound,args)).await
        }
    };
    (settings_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(
            bound: Bound,
            args: serde_json::Value,
        ) -> Result<$returns, IpcError> {
            fn field<T: serde::de::DeserializeOwned>(
                args: &serde_json::Value,
                field: &str,
                key: &str,
            ) -> Result<T, IpcError> {
                args.get(field)
                    .and_then(|value| serde_json::from_value(value.clone()).ok())
                    .ok_or_else(|| error(CoreCode::InvalidArgument).with_detail(key))
            }
            let keep_auto_accept = args.get("suggestAutoAccept").is_none();
            let settings = Settings {
                library_index_copy: args
                    .get("libraryIndexCopy")
                    .map(|_| field(&args, "libraryIndexCopy", "library.index_copy"))
                    .transpose()?,
                scan_threads: field(&args, "scanThreads", "scan.threads")?,
                watch_quiet_secs: field(&args, "watchQuietSecs", "scan.watch_quiet_secs")?,
                thumb_threads: field(&args, "thumbThreads", "thumbs.threads")?,
                thumb_size: field(&args, "thumbSize", "thumbs.size")?,
                thumb_quality: field(&args, "thumbQuality", "thumbs.quality")?,
                heart_ratings: field(&args, "heartRatings", "folders.heart_ratings")?,
                log_level: field(&args, "logLevel", "log.level")?,
                suggest_auto_accept: args
                    .get("suggestAutoAccept")
                    .map(|_| field(&args, "suggestAutoAccept", "suggest.auto_accept"))
                    .transpose()?
                    .unwrap_or_default(),
            };
            bound.run(move |op| op.$name(settings, keep_auto_accept)).await
        }
    };
    // 评分小数无法反序列化为整数，仍须按 IPC 契约返回结构化参数错误。
    (rating_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(
            bound: Bound,
            args: serde_json::Value,
        ) -> Result<$returns, IpcError> {
            let args: $args =
                serde_json::from_value(args).map_err(|_| error(CoreCode::InvalidArgument))?;
            bound.run(move |op| op.$name(args)).await
        }
    };
    (state $name:ident() -> $returns:ty) => {
        #[tauri::command]
        fn $name(bound: Bound, state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let service = bound.request.service();
            let library = service.catalog.default_root.as_deref()
                .filter(|_| service.record.is_original_layout());
            Ok(AppInfo {
                install_mode: Some(crate::updater::mode(state.info.install_mode)),
                version: state.info.version.into(),
                data_dir: path_string(&service.data_dir)?,
                library: library.map(path_string).transpose()?,
                library_readable: library.is_some_and(|path| path.is_dir()),
                schema_version: service.db.read(crate::paths::schema_version).map_err(crate::error::database)?,
                services: service.services_status(),
            })
        }
    };
    ($kind:ident $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name(bound: Bound) -> Result<$returns, IpcError> {
            bound.run(move |op| op.$name()).await
        }
    };
    ($kind:ident $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(bound: Bound, args: $args) -> Result<$returns, IpcError> {
            bound.run(move |op| op.$name(args)).await
        }
    };
}

async fn background<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(operation)
        .await
        .map_err(|e| with_cause(CoreCode::Internal, &e))?
}

// 仅主窗口外观使用，不经过核心服务。
#[tauri::command]
fn sync_caption<R: Runtime>(
    caller: Caller<R>,
    dark: bool,
    backdrop: Option<String>,
    sharp_corners: Option<bool>,
) -> bool {
    let window = caller.window;
    #[cfg(windows)]
    {
        use benzi_platform::WindowBackdrop;
        use tauri::Manager;
        let kind = match backdrop.as_deref() {
            Some("acrylic") => WindowBackdrop::Acrylic,
            Some("mica") => WindowBackdrop::Mica,
            Some("gradient") => WindowBackdrop::Gradient,
            _ => WindowBackdrop::None,
        };
        match window.hwnd() {
            Ok(hwnd) => match window
                .state::<crate::window::WindowMode>()
                .sync_corners(sharp_corners.unwrap_or_default(), |sharp| {
                    benzi_platform::set_window_appearance(hwnd, dark, kind, sharp)
                }) {
                Ok(applied) => return applied,
                Err(error) => log::debug!("无法同步窗口外观: {error}"),
            },
            Err(error) => log::debug!("无法取得窗口句柄: {error}"),
        }
    }
    #[cfg(not(windows))]
    let _ = (window, dark, backdrop, sharp_corners);
    false
}

macro_rules! register_commands {
    (prepare $prepare:ident($target:ty) -> $ticket:ty;
     bootstrap $boot:ident() -> $bootstrap:ty;
     $(management $management:ident($($parameters:ty)?) -> $result:ty;)+
     state $info:ident() -> $state:ty;
     $($kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        tauri_command!(bootstrap $boot() -> $bootstrap);
        tauri_command!(state $info() -> $state);
        $(tauri_command!($kind $name($($args)?) -> $returns);)+

        /// 为正式应用和模拟运行时注册相同的命令。
        pub(super) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
            let commands: fn(tauri::ipc::Invoke<R>) -> bool =
                tauri::generate_handler![sync_caption, $boot, $info, $($name),+];
            builder
                .manage(Arc::new(Credentials::default()))
                .manage(crate::management::Confirmations::default())
                // 管理命令必须在进入异步队列前记录宿主文档，避免旧请求借用重载后的空选择。
                .invoke_handler(move |invoke| match invoke.message.command() {
                    stringify!($prepare) => {
                        caller::prepare(invoke);
                        true
                    }
                    $(stringify!($management) => {
                        tauri_command!(management $management($($parameters)?) -> $result, invoke);
                        true
                    })+
                    _ => commands(invoke)
                })
        }
    };
}

benzi_ipc::ipc_commands!(register_commands);

#[cfg(test)]
mod tests;
