#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod bench;
mod dto;
mod error;
mod events;
mod folders;
mod ipc;
mod jobs;
mod library;
mod logging;
mod paths;
mod protocol;
mod reveal;
mod roots;
mod state;
mod watch;

use benzi_core::config;
use events::Event;
use state::AppState;
use std::{io, time::Instant};
use tauri::{Emitter, Manager, RunEvent, WebviewWindowBuilder};

fn main() -> anyhow::Result<()> {
    if bench::run(std::env::args_os().skip(1))? {
        return Ok(());
    }
    let started = Instant::now();
    logging::install_panic_hook();
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init());
    let app = ipc::register(protocol::register(builder))
        .setup(move |app| {
            let handle = app.handle().clone();
            let state = AppState::open_logged(config::app_info()?, started, move |event| {
                let result = match event {
                    Event::Progress(event) => handle.emit("scan:progress", event),
                    Event::Finished(event) => handle.emit("scan:finished", event),
                    Event::Library(event) => handle.emit("library:changed", event),
                    Event::Thumbs(event) => handle.emit("thumb:ready", event),
                    Event::Jobs(event) => handle.emit("jobs:summary", event),
                    Event::Volume(event) => handle.emit("volume:changed", event),
                    Event::Services(event) => handle.emit("app:services", event),
                };
                if result.is_err() {
                    log::warn!("无法发出应用事件 code=internal");
                }
            })?;
            let window = app
                .config()
                .app
                .windows
                .first()
                .ok_or_else(|| io::Error::other("缺少主窗口配置"))?;
            let directory = state.webview_data_dir();
            app.manage(state);
            let builder = WebviewWindowBuilder::from_config(app, window)?;
            match directory {
                Some(directory) => builder.data_directory(directory),
                // 预检故障时，WebView 使用系统配置位置，不触碰尚未确认安全的数据目录。
                None => builder.incognito(true),
            }
            .build()?;
            let state = app.state::<AppState>();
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
        .build(tauri::generate_context!())?;
    app.run(move |app, event| {
        if matches!(event, RunEvent::Exit) {
            app.state::<AppState>().shutdown();
            log::info!("应用退出 运行时长={:.3}s", started.elapsed().as_secs_f64());
        }
    });
    Ok(())
}
