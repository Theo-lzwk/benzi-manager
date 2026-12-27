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
mod library;
mod local_import;
mod local_mapping;
mod logging;
mod online;
mod page_actions;
mod paths;
mod protocol;
mod remote;
mod reveal;
mod roots;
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
    let app = ipc::register(protocol::register(builder))
        .setup(move |app| {
            let handle = app.handle().clone();
            let state = AppState::open_logged(config::app_info(), started, move |event| {
                let result = match event {
                    Event::Progress(event) => handle.emit("scan:progress", event),
                    Event::Finished(event) => handle.emit("scan:finished", event),
                    Event::Gloss(event) => handle.emit("gloss:updated", event),
                    Event::Favorites => handle.emit("favorites:changed", ()),
                    Event::Library(event) => handle.emit("library:changed", event),
                    Event::Suggestions(event) => handle.emit("suggestions:changed", event),
                    Event::Thumbs(event) => handle.emit("thumb:ready", event),
                    Event::Jobs(event) => handle.emit("jobs:summary", event),
                    Event::Volume(event) => handle.emit("volume:changed", event),
                    Event::Services(event) => handle.emit("app:services", event),
                };
                if result.is_err() {
                    log::warn!("无法发出应用事件 code=internal");
                }
            });
            let directory = state.webview_data_dir();
            app.manage(state);
            let state = app.state::<AppState>();
            if let Ok(service) = state.service() {
                service.attach_updater(app.handle().clone());
            }
            let create_window = |directory| {
                let window = app.config().app.windows.first().ok_or_else(|| {
                    crate::error::error(benzi_core::error::ErrorCode::Internal)
                        .with_detail("缺少主窗口配置")
                })?;
                let builder =
                    WebviewWindowBuilder::from_config(app, window).map_err(window::ipc_error)?;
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
            state.start();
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
    Ok(())
}
