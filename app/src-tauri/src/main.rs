#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use benzi_core::config::{self, AppInfo};
use std::{io, path};
use tauri::{Manager, State, WebviewWindowBuilder};

#[tauri::command]
fn app_info(info: State<'_, AppInfo>) -> AppInfo {
    info.inner().clone()
}

fn webview_data_dir(info: &AppInfo) -> io::Result<path::PathBuf> {
    let directory = path::absolute(info.data_dir.join("webview2"))?;

    if let Some(library) = &info.library {
        let library = path::absolute(library)?;
        let overlaps = directory.starts_with(&library) || library.starts_with(&directory);
        let resolved_overlap = library.canonicalize().is_ok_and(|library| {
            if let Ok(directory) = directory.canonicalize() {
                directory.starts_with(&library) || library.starts_with(&directory)
            } else {
                directory
                    .ancestors()
                    .skip(1)
                    .find_map(|ancestor| ancestor.canonicalize().ok())
                    .is_some_and(|ancestor| ancestor.starts_with(library))
            }
        });
        if overlaps || resolved_overlap {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "WebView2 数据目录不能与只读资料库重叠",
            ));
        }
    }

    Ok(directory)
}

fn main() -> tauri::Result<()> {
    tauri::Builder::default()
        .setup(|app| {
            let info = config::app_info()?;
            let data_directory = webview_data_dir(&info)?;
            let window = app
                .config()
                .app
                .windows
                .first()
                .ok_or_else(|| io::Error::other("缺少主窗口配置"))?;
            app.manage(info);
            WebviewWindowBuilder::from_config(app, window)?
                .data_directory(data_directory)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![app_info])
        .run(tauri::generate_context!())
}
