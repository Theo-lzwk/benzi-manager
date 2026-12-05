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
    (reveal_command $name:ident($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn $name(state: State<'_, AppState>, args: $args) -> Result<$returns, IpcError> {
            let launch = state
                .explorer_launcher
                .ok_or_else(|| error(CoreCode::NotImplemented))?;
            background(state.service()?, move |service| {
                reveal::edition(service, args, launch)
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
    (state $name:ident() -> $returns:ty) => {
        #[tauri::command]
        fn $name(state: State<'_, AppState>) -> Result<$returns, IpcError> {
            let info = &state.info;
            Ok(AppInfo {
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
mod tests;
