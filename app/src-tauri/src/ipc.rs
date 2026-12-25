use crate::{
    error::{error, path_string, wire_code, with_cause},
    logging, protocol, reveal,
    state::{AppState, Service},
};
use benzi_core::{db::repo::EditionId as DbEditionId, error::ErrorCode as CoreCode};
use benzi_ipc::*;
use std::sync::Arc;
use tauri::{Builder, Runtime, State};

macro_rules! tauri_command {
    (updater_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            app: tauri::AppHandle<R>,
            state: State<'_, AppState>,
        ) -> Result<$returns, IpcError> {
            crate::updater::$name(&app, &state).await
        }
    };
    (async remote_settings_set($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn remote_settings_set(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            let service = state.service()?;
            tauri::async_runtime::spawn_blocking(move || service.remote_settings_set(args))
                .await
                .map_err(|e| with_cause(CoreCode::Internal, &e))?
        }
    };
    (async remote_pin_regenerate($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn remote_pin_regenerate(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            let service = state.service()?;
            tauri::async_runtime::spawn_blocking(move || service.remote_pin_regenerate(args))
                .await
                .map_err(|e| with_cause(CoreCode::Internal, &e))?
        }
    };
    (async suggestions_list($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn suggestions_list(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            background(state.service()?, move |service| {
                crate::dto::sourced_page(service, service.suggestions_list(args)?)
            })
            .await
        }
    };
    (async suggestions_for_work($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn suggestions_for_work(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            background(state.service()?, move |service| {
                crate::dto::sourced_items(service, service.suggestions_for_work(args)?)
            })
            .await
        }
    };
    (window_command window_set_fullscreen($args:ty) -> $returns:ty) => {
        // 在窗口线程内连贯执行全屏切换与 DWM 圆角更新。
        #[tauri::command]
        fn window_set_fullscreen<R: Runtime>(
            app: tauri::AppHandle<R>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            crate::window::window_set_fullscreen(app, args)
        }
    };
    (window_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            app: tauri::AppHandle<R>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            crate::window::$name(app, args)
        }
    };
    (window_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(app: tauri::AppHandle<R>) -> Result<$returns, IpcError> {
            crate::window::$name(app)
        }
    };
    (log_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(args: $args) -> Result<$returns, IpcError> {
            tauri::async_runtime::spawn_blocking(move || logging::report(args))
                .await
                .map_err(|e| with_cause(CoreCode::Internal, &e))
        }
    };
    (open_logs_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let data = state
                .verified_data_dir()
                .ok_or_else(|| error(CoreCode::PathNotAllowed))?
                .to_owned();
            let open_logs = state.logs_opener;
            tauri::async_runtime::spawn_blocking(move || open_logs(&data))
                .await
                .map_err(|e| with_cause(CoreCode::Internal, &e))?
        }
    };
    (open_data_dir_command $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let path = state.info.data_dir.clone();
            let open = state.data_dir_opener;
            tauri::async_runtime::spawn_blocking(move || open(&path))
                .await
                .map_err(|e| with_cause(CoreCode::Internal, &e))?
        }
    };
    (reveal_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>, args: $args) -> Result<$returns, IpcError> {
            let launch = state
                .explorer_launcher
                .ok_or_else(|| error(CoreCode::NotImplemented))?;
            background(state.service()?, move |service| {
                reveal::$name(service, args, launch)
            })
            .await
        }
    };
    (page_probe_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>, args: $args) -> Result<$returns, IpcError> {
            let Ok(index) = u32::try_from(args.index) else {
                return Ok(Some(ErrorCode::InvalidArgument));
            };
            let service = match state.service() {
                Ok(service) => service,
                Err(error) => return Ok(Some(error.code)),
            };
            let result = tauri::async_runtime::spawn_blocking(move || {
                benzi_core::protocol::page_probe(
                    &protocol::Context(service),
                    DbEditionId(args.edition_id.0),
                    index,
                )
            })
            .await;
            Ok(match result {
                Ok(probe) => probe.err().map(wire_code),
                Err(_) => Some(ErrorCode::Internal),
            })
        }
    };
    (restart_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name<R: Runtime>(
            app: tauri::AppHandle<R>,
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            background(state.service()?, move |service| service.$name(args)).await?;
            app.request_restart();
            Ok(())
        }
    };
    (settings_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(
            state: State<'_, AppState>,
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
            background(state.service()?, move |service| {
                service.$name(settings, keep_auto_accept)
            })
            .await
        }
    };
    // 评分小数无法反序列化为整数，仍须按 IPC 契约返回结构化参数错误。
    (rating_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(
            state: State<'_, AppState>,
            args: serde_json::Value,
        ) -> Result<$returns, IpcError> {
            let args: $args =
                serde_json::from_value(args).map_err(|_| error(CoreCode::InvalidArgument))?;
            background(state.service()?, move |service| service.$name(args)).await
        }
    };
    (state $name:ident() -> $returns:ty) => {
        #[tauri::command]
        fn $name(state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let info = &state.info;
            Ok(AppInfo {
                install_mode: Some(crate::updater::mode(info.install_mode)),
                version: info.version.into(),
                data_dir: path_string(&info.data_dir)?,
                library: info.library.as_deref().map(path_string).transpose()?,
                library_readable: info.library_readable,
                schema_version: state.schema_version,
                services: state.services_status(),
            })
        }
    };
    ($kind:ident $name:ident() -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>) -> Result<$returns, IpcError> {
            background(state.service()?, Service::$name).await
        }
    };
    ($kind:ident $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>, args: $args) -> Result<$returns, IpcError> {
            background(state.service()?, move |service| service.$name(args)).await
        }
    };
}

async fn background<T: Send + 'static>(
    service: Arc<Service>,
    operation: impl FnOnce(&Service) -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(move || operation(&service))
        .await
        .map_err(|e| with_cause(CoreCode::Internal, &e))?
}

// 仅主窗口外观使用，不经过核心服务。
#[tauri::command]
fn sync_caption<R: Runtime>(
    window: tauri::WebviewWindow<R>,
    dark: bool,
    backdrop: Option<String>,
    sharp_corners: Option<bool>,
) -> bool {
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
    ($($kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        $(tauri_command!($kind $name($($args)?) -> $returns);)+

        /// 为正式应用和模拟运行时注册相同的命令。
        pub(super) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
            builder.invoke_handler(tauri::generate_handler![sync_caption, $($name),+])
        }
    };
}

benzi_ipc::ipc_commands!(register_commands);

#[cfg(test)]
mod tests;
