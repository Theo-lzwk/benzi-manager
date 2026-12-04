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
mod paths;
mod protocol;
mod roots;
mod state;
mod watch;

use benzi_core::config;
use events::Event;
use state::AppState;
use std::io;
use tauri::{Emitter, Manager, RunEvent, WebviewWindowBuilder};

fn main() -> anyhow::Result<()> {
    if bench::run(std::env::args_os().skip(1))? {
        return Ok(());
    }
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
        .setup(|app| {
            let handle = app.handle().clone();
            let state = AppState::open(config::app_info()?, move |event| {
                let result = match event {
                    Event::Progress(event) => handle.emit("scan:progress", event),
                    Event::Finished(event) => handle.emit("scan:finished", event),
                    Event::Library(event) => handle.emit("library:changed", event),
                    Event::Thumbs(event) => handle.emit("thumb:ready", event),
                    Event::Jobs(event) => handle.emit("jobs:summary", event),
                    Event::Volume(event) => handle.emit("volume:changed", event),
                    Event::Services(event) => handle.emit("app:services", event),
                };
                if let Err(e) = result {
                    log::warn!("无法发出应用事件：{e}");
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
            app.state::<AppState>().start();
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|app, event| {
        if matches!(event, RunEvent::Exit) {
            app.state::<AppState>().shutdown();
        }
    });
    Ok(())
}
