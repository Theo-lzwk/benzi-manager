#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod ads;
mod backup;
mod bench;
mod collections;
mod dto;
mod error;
mod events;
mod favorites;
mod folders;
mod gloss;
mod index_copies;
mod ipc;
mod jobs;
mod libraries;
mod library;
mod local_import;
mod local_mapping;
mod logging;
mod management;
mod online;
mod page_actions;
mod partition;
mod paths;
mod protocol;
pub mod registry;
mod remote;
mod reveal;
mod roots;
mod selection;
mod state;
mod suggestions;
mod updater;
mod watch;
mod window;

use benzi_core::config;
use events::Event;
use state::AppState;
use std::time::Instant;
use tauri::{Emitter, Manager, RunEvent, WebviewWindowBuilder};

#[derive(Clone, serde::Serialize)]
struct LibraryEvent {
    context: benzi_ipc::LibraryContext,
    payload: Event,
}

fn main() -> anyhow::Result<()> {
    if bench::run(std::env::args_os().skip(1))? {
        return Ok(());
    }
    let started = Instant::now();
    logging::install_panic_hook();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            window::show_main(app)
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateManager::default())
        .plugin(tauri_plugin_dialog::init());
    // 唯一强引用随事件循环释放。后台事件与共享服务不得通过 AppHandle 持有宿主。
    let lifetime = std::sync::Arc::new(std::sync::OnceLock::new());
    let setup = lifetime.clone();
    let app = ipc::register(protocol::register(builder))
        .setup(move |app| {
            let handle = setup.get_or_init(|| std::sync::Arc::new(app.handle().clone()));
            let updater = std::sync::Arc::downgrade(handle);
            let events = updater.clone();
            let state = AppState::open_logged(config::app_info(), started, move |delivery| {
                let Some(handle) = events.upgrade() else {
                    return;
                };
                let name = match &delivery.event {
                    Event::Progress(_) => "scan:progress",
                    Event::Finished(_) => "scan:finished",
                    Event::Gloss(_) => "gloss:updated",
                    Event::Favorites => "favorites:changed",
                    Event::Library(_) => "library:changed",
                    Event::Suggestions(_) => "suggestions:changed",
                    Event::Thumbs(_) => "thumb:ready",
                    Event::Jobs(_) => "jobs:summary",
                    Event::Volume(_) => "volume:changed",
                    Event::Services(_) => "app:services",
                };
                let result = handle.emit_to(
                    tauri::EventTarget::webview_window(selection::MAIN),
                    name,
                    LibraryEvent {
                        context: (&delivery.context).into(),
                        payload: delivery.event,
                    },
                );
                if result.is_err() {
                    log::warn!("无法发出应用事件 code=internal");
                }
            });
            let directory = state.webview_data_dir();
            app.manage(state);
            let state = app.state::<AppState>();
            state.attach_updater(updater);
            let create_window = |directory| {
                let window = app.config().app.windows.first().ok_or_else(|| {
                    crate::error::error(benzi_core::error::ErrorCode::Internal)
                        .with_detail("缺少主窗口配置")
                })?;
                let builder = WebviewWindowBuilder::from_config(app, window)
                    .map_err(window::ipc_error)?
                    .on_page_load(|window, payload| {
                        window
                            .state::<AppState>()
                            .page_load(window.label(), payload.event());
                    });
                match directory {
                    Some(directory) => builder.data_directory(directory),
                    // 错误页不触碰未通过预检或无法使用的数据目录。
                    None => builder.incognito(true),
                }
                .build()
                .map_err(window::ipc_error)
            };
            let main_window = match create_window(directory.clone()) {
                Err(error) if directory.is_some() => {
                    logging::startup_error("打开 WebView 数据目录", &error);
                    state.set_window_fault(error);
                    create_window(None)
                }
                result => result,
            };
            let main_window = match main_window {
                Ok(window) => window,
                Err(error) => {
                    logging::startup_error("创建主窗口", &error);
                    app.handle().exit(1);
                    return Ok(());
                }
            };
            if let Err(cause) = window::install(&main_window) {
                let error = crate::error::with_cause(
                    benzi_core::error::ErrorCode::Internal,
                    cause.as_ref(),
                );
                logging::startup_error("初始化主窗口", &error);
                state.set_window_fault(error);
            }
            log::info!(
                "应用启动 版本={} 数据目录={} 主库版本={} 窗口出现={:.3}s",
                state.info.version,
                paths::display_path(&state.info.data_dir),
                state.schema_version,
                started.elapsed().as_secs_f64(),
            );
            state.start_for_window(main_window.label());
            Ok(())
        })
        .build(tauri::generate_context!())
        .inspect_err(|cause| {
            logging::startup_error(
                "初始化应用运行时",
                &crate::error::with_cause(benzi_core::error::ErrorCode::Internal, cause),
            )
        })?;
    app.run(move |app, event| {
        if matches!(event, RunEvent::ExitRequested { .. }) {
            window::restore_on_exit(app);
        }
        if matches!(event, RunEvent::Exit) {
            app.state::<AppState>().shutdown();
            log::info!("应用退出 运行时长={:.3}s", started.elapsed().as_secs_f64());
        }
    });
    drop(lifetime);
    Ok(())
}
