use crate::error::{error, with_cause};
use benzi_core::error::ErrorCode;
use benzi_ipc::{CloseAction, IpcError};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Runtime, WebviewWindow, WindowEvent,
};

#[derive(Default)]
pub(super) struct CloseRequests(Mutex<Option<Instant>>);

impl CloseRequests {
    fn should_exit(&self, now: Instant) -> bool {
        let mut pending = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let first = pending.get_or_insert(now);
        now.saturating_duration_since(*first) >= Duration::from_secs(5)
    }

    fn acknowledge(&self) {
        *self.0.lock().unwrap_or_else(|err| err.into_inner()) = None;
    }
}

pub(super) fn main_window<R: Runtime>(app: &AppHandle<R>) -> Result<WebviewWindow<R>, IpcError> {
    app.get_webview_window("main")
        .ok_or_else(|| error(ErrorCode::NotFound))
}

pub(super) fn ipc_error(error: tauri::Error) -> IpcError {
    with_cause(ErrorCode::Internal, &error)
}

fn apply_close<E>(
    pending: &CloseRequests,
    action: CloseAction,
    hide: impl FnOnce() -> Result<(), E>,
    exit: impl FnOnce(),
) -> Result<(), E> {
    pending.acknowledge();
    match action {
        CloseAction::Tray => hide(),
        CloseAction::Exit => {
            exit();
            Ok(())
        }
        CloseAction::Cancel => Ok(()),
    }
}

pub(super) fn app_window_close<R: Runtime>(
    app: AppHandle<R>,
    args: benzi_ipc::WindowCloseArgs,
) -> Result<(), IpcError> {
    apply_close(
        &app.state::<CloseRequests>(),
        args.action,
        || {
            main_window(&app)?.hide().map_err(ipc_error)?;
            log::info!("主窗口已隐藏到托盘");
            Ok(())
        },
        || app.exit(0),
    )
}

#[derive(Default)]
pub(crate) struct WindowMode {
    #[cfg(any(windows, test))]
    corners: Mutex<CornerState>,
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct CornerState {
    sharp: bool,
    fullscreen: bool,
}

#[cfg(any(windows, test))]
impl WindowMode {
    pub(crate) fn sync_corners<T>(&self, sharp: bool, apply: impl FnOnce(bool) -> T) -> T {
        let mut state = self.corners.lock().unwrap_or_else(|err| err.into_inner());
        state.sharp = sharp;
        apply(state.fullscreen || sharp)
    }

    fn fullscreen_changed(&self, fullscreen: bool, apply: impl FnOnce(bool)) {
        let mut state = self.corners.lock().unwrap_or_else(|err| err.into_inner());
        state.fullscreen = fullscreen;
        apply(fullscreen || state.sharp);
    }
}

// 保留主程序退出钩子和旧阅读器命令。无边框窗口始终由前端绘制标题栏。
pub(super) fn restore_on_exit<R: Runtime>(_app: &AppHandle<R>) {}

pub(super) fn app_window_decorations<R: Runtime>(
    _app: AppHandle<R>,
    _args: benzi_ipc::WindowDecorationsArgs,
) -> Result<(), IpcError> {
    Ok(())
}

pub(super) fn window_set_fullscreen<R: Runtime>(
    app: AppHandle<R>,
    args: benzi_ipc::SetFullscreenArgs,
) -> Result<(), IpcError> {
    let window = main_window(&app)?;
    #[cfg(windows)]
    let hwnd = window.hwnd().map_err(ipc_error)?;
    window.set_fullscreen(args.fullscreen).map_err(ipc_error)?;
    #[cfg(windows)]
    app.state::<WindowMode>()
        .fullscreen_changed(args.fullscreen, |sharp| {
            benzi_platform::set_window_corners(hwnd, sharp);
        });
    Ok(())
}

pub(super) fn window_is_fullscreen<R: Runtime>(app: AppHandle<R>) -> Result<bool, IpcError> {
    main_window(&app)?.is_fullscreen().map_err(ipc_error)
}

pub(super) fn show_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let result = window
            .unminimize()
            .and_then(|()| window.show())
            .and_then(|()| window.set_focus());
        match result {
            Ok(()) => log::info!("主窗口已显示"),
            Err(err) => log::warn!("无法显示主窗口：{err}"),
        }
    }
}

pub(super) fn install<R: Runtime>(window: &WebviewWindow<R>) -> anyhow::Result<()> {
    let app = window.app_handle();
    app.manage(WindowMode::default());
    app.manage(CloseRequests::default());
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if handle.state::<CloseRequests>().should_exit(Instant::now()) {
                handle.exit(0);
            } else if handle.emit_to("main", "app:close-requested", ()).is_err() {
                log::warn!("无法发出关窗事件 code=internal");
            }
        }
    });

    let show = MenuItem::with_id(app, "tray-show", "显示主窗口", true, None::<&str>)?;
    let exit = MenuItem::with_id(app, "tray-exit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &exit])?;
    let icon = app
        .default_window_icon()
        .ok_or_else(|| anyhow::anyhow!("缺少应用图标"))?;
    TrayIconBuilder::new()
        .icon(icon.clone())
        .tooltip("本子管理器")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => show_main(app),
            "tray-exit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn fullscreen_forces_sharp_and_restores_latest_preference() {
        let mode = WindowMode::default();
        for sharp in [true, false] {
            mode.sync_corners(!sharp, |value| assert_ne!(value, sharp));
            mode.fullscreen_changed(true, |value| assert!(value));
            mode.sync_corners(sharp, |value| assert!(value));
            mode.fullscreen_changed(false, |value| assert_eq!(value, sharp));
        }
    }

    #[test]
    fn close_dispatches_only_the_requested_action() {
        let calls = RefCell::new(Vec::new());
        let pending = CloseRequests::default();
        let now = Instant::now();
        for (index, action) in [CloseAction::Cancel, CloseAction::Tray, CloseAction::Exit]
            .into_iter()
            .enumerate()
        {
            let requested = now + Duration::from_secs(20 * index as u64);
            assert!(!pending.should_exit(requested));
            apply_close(
                &pending,
                action,
                || {
                    calls.borrow_mut().push("hide");
                    Ok::<(), ()>(())
                },
                || calls.borrow_mut().push("exit"),
            )
            .unwrap();
        }
        assert_eq!(*calls.borrow(), ["hide", "exit"]);
        assert!(!pending.should_exit(now + Duration::from_secs(60)));
    }

    #[test]
    fn fallback_uses_the_first_unanswered_request() {
        let pending = CloseRequests::default();
        let now = Instant::now();
        assert!(!pending.should_exit(now));
        assert!(!pending.should_exit(now + Duration::from_millis(4999)));
        assert!(pending.should_exit(now + Duration::from_secs(5)));
    }
}
