use crate::{
    error::{error, path_string, with_cause},
    state::{AppState, Service},
};
use benzi_core::error::ErrorCode;
use benzi_ipc::*;
use std::sync::Arc;
use tauri::{Builder, Runtime, State};

fn not_implemented<T>() -> Result<T, IpcError> {
    Err(error(ErrorCode::NotImplemented))
}

macro_rules! tauri_command {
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
    (async folders_list($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn folders_list(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            let _ = (state.service()?, args);
            not_implemented()
        }
    };
    (async folder_rule_set($args:ty) -> $returns:ty) => {
        #[tauri::command]
        async fn folder_rule_set(
            state: State<'_, AppState>,
            args: $args,
        ) -> Result<$returns, IpcError> {
            let _ = (state.service()?, args);
            not_implemented()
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
        .map_err(|e| with_cause(ErrorCode::Internal, &e))?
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
