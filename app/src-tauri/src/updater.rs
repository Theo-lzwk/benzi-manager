//! 仅宿主访问配置中的更新源，前端不能指定下载地址或签名。
use crate::{
    selection::{Context, Request},
    state::{AppState, Service},
};
use benzi_ipc::{
    ErrorCode, InstallMode, IpcError, UpdateCheckResult, UpdatePhase, UpdateProgressEvent,
    UpdateStatus,
};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, Runtime, Url};
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Default)]
pub(crate) struct UpdateManager {
    cached: Mutex<Option<(Context, Update)>>,
    busy: AtomicBool,
    automatic: AtomicBool,
}

struct Guard<'a>(&'a AtomicBool);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl UpdateManager {
    fn enter(&self) -> Result<Guard<'_>, IpcError> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| IpcError::new(ErrorCode::Busy, "正在检查或安装更新，请稍候"))?;
        Ok(Guard(&self.busy))
    }
}

fn manager<R: Runtime>(app: &AppHandle<R>) -> Result<tauri::State<'_, UpdateManager>, IpcError> {
    app.try_state::<UpdateManager>()
        .filter(|_| !cfg!(test))
        .ok_or_else(|| IpcError::new(ErrorCode::NotImplemented, "当前环境不支持更新"))
}

pub(crate) fn mode(value: benzi_core::config::InstallMode) -> InstallMode {
    use benzi_core::config::InstallMode as Core;
    match value {
        Core::Installed => InstallMode::Installed,
        Core::Portable => InstallMode::Portable,
    }
}

fn proxy(raw: &str) -> Option<Url> {
    let (scheme, authority) = raw.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        || authority
            .trim_end_matches('/')
            .contains(['/', '\\', '@', '?', '#'])
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.has_host() && url.port() != Some(0) && url.path() == "/").then_some(url)
}

pub(crate) fn network_settings(service: &Service) -> Result<(Duration, Option<Url>), IpcError> {
    if service.is_stopping() {
        return Err(IpcError::new(ErrorCode::OnlineDisabled, "资料库正在关闭"));
    }
    network_settings_for(&service.db)
}

fn network_settings_for(
    db: &benzi_core::db::LibraryDb,
) -> Result<(Duration, Option<Url>), IpcError> {
    let invalid = || {
        IpcError::new(
            ErrorCode::OnlineDisabled,
            "无法验证更新网络设置，请先检查网络和代理配置",
        )
    };
    let config = db
        .read(benzi_core::plugins::config)
        .map_err(|_| invalid())?;
    if !crate::online::validate_update_config(&config) {
        return Err(invalid());
    }
    let proxy = config
        .proxy_url
        .as_deref()
        .map(|text| proxy(text).ok_or_else(invalid))
        .transpose()?;
    Ok((Duration::from_secs(config.timeout_secs.into()), proxy))
}

fn update_error(error: tauri_plugin_updater::Error) -> IpcError {
    use tauri_plugin_updater::Error;
    match error {
        Error::Reqwest(e) if e.is_timeout() => {
            IpcError::new(ErrorCode::Timeout, "连接更新服务超时，请稍后重试")
        }
        Error::Reqwest(_) | Error::Network(_) | Error::ReleaseNotFound => {
            IpcError::new(ErrorCode::Network, "无法获取更新，请检查网络或代理后重试")
        }
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => {
            IpcError::new(ErrorCode::CorruptFile, "更新包签名校验失败，已停止安装")
        }
        Error::Io(_) | Error::PackageInstallFailed => {
            IpcError::new(ErrorCode::Io, "无法安装更新，请检查磁盘空间和安装权限")
        }
        _ => IpcError::new(ErrorCode::Internal, "无法处理更新包或版本信息，请稍后重试"),
    }
}

async fn check<R: Runtime>(
    app: &AppHandle<R>,
    (timeout, proxy): (Duration, Option<Url>),
) -> Result<Option<Update>, IpcError> {
    let mut builder = app.updater_builder().timeout(timeout);
    if let Some(url) = proxy {
        builder = builder.proxy(url);
    }
    builder
        .build()
        .map_err(|_| IpcError::new(ErrorCode::Internal, "无法加载更新配置"))?
        .check()
        .await
        .map_err(update_error)
}

// 只读检查，不替换桌面等待用户确认的更新包。
pub(crate) async fn remote_check(
    app: &AppHandle,
    db: &benzi_core::db::LibraryDb,
) -> Result<serde_json::Value, IpcError> {
    let manager = manager(app)?;
    let _guard = manager.enter()?;
    let state = app.state::<AppState>();
    let update = check(app, network_settings_for(db)?).await?;
    let current = state.info.version;
    let version = update.as_ref().map_or(current, |u| u.version.as_str());
    let releases = "https://github.com/Theo-lzwk/benzi-manager/releases";
    Ok(serde_json::json!({
        "serverVersion":current,"latestVersion":version,"hasUpdate":update.is_some(),
        "releaseUrl":format!("{releases}/latest"),
        "apkUrl":format!("{releases}/download/v{version}/benzi-manager-{version}-android.apk"),
        "notes":update.as_ref().and_then(|u|u.body.as_ref())
    }))
}

pub(crate) async fn app_update_check<R: Runtime>(
    app: &AppHandle<R>,
    state: &AppState,
    request: Request,
    context: Context,
) -> Result<UpdateCheckResult, IpcError> {
    let manager = manager(app)?;
    let _guard = manager.enter()?;
    let update = check(app, network_settings(request.service())?).await?;
    let result = UpdateCheckResult {
        current_version: state.info.version.into(),
        install_mode: mode(state.info.install_mode),
        status: if update.is_some() {
            UpdateStatus::Available
        } else {
            UpdateStatus::UpToDate
        },
        version: update.as_ref().map(|u| u.version.clone()),
        body: update.as_ref().and_then(|u| u.body.clone()),
        date: update.as_ref().and_then(|u| u.date.map(|d| d.to_string())),
    };
    *manager.cached.lock().unwrap_or_else(|e| e.into_inner()) = update.map(|u| (context, u));
    Ok(result)
}

pub(crate) async fn app_update_check_automatic<R: Runtime>(
    app: &AppHandle<R>,
    state: &AppState,
    request: Request,
    context: Context,
) -> Result<Option<UpdateCheckResult>, IpcError> {
    if manager(app)?.automatic.swap(true, Ordering::AcqRel) {
        return Ok(None);
    }
    app_update_check(app, state, request, context)
        .await
        .map(Some)
}

pub(crate) async fn app_update_install<R: Runtime>(
    app: &AppHandle<R>,
    state: &AppState,
    request: Request,
    context: Context,
) -> Result<(), IpcError> {
    let manager = manager(app)?;
    let _guard = manager.enter()?;
    let (timeout, proxy) = network_settings(request.service())?;
    let (_, mut update) = manager
        .cached
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take_if(|(owner, _)| *owner == context)
        .ok_or_else(|| IpcError::new(ErrorCode::Conflict, "请在当前窗口重新检查并确认更新"))?;
    // 仅允许 HTTPS 更新包地址，避免明文传输风险。
    if update.download_url.scheme() != "https" {
        return Err(IpcError::new(
            ErrorCode::Network,
            "更新包下载地址未使用 HTTPS，已停止安装",
        ));
    }
    // 插件 2.14.1 不会把检查的 timeout 传入 Update；下载前重新读取网络设置。
    // 未显式配置本地代理时保持 no_proxy=false，允许回退 Windows 系统代理。
    update.timeout = Some(timeout);
    update.no_proxy = false;
    update.proxy = proxy;
    let progress = Mutex::new(UpdateProgressEvent {
        downloaded: 0,
        total: None,
        phase: UpdatePhase::Downloading,
    });
    let mut last = None;
    let emit = |event: &UpdateProgressEvent| {
        let _ = app.emit("update:progress", event);
    };
    // 先下载并完成 Ed25519 签名校验，通过后再优雅停止后台任务并拉起安装程序。
    let bytes = match update
        .download(
            |size, total| {
                let mut event = progress.lock().unwrap_or_else(|e| e.into_inner());
                event.downloaded += size as u64;
                event.total = total;
                if last.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(80))
                    || total == Some(event.downloaded)
                {
                    emit(&event);
                    last = Some(Instant::now());
                }
            },
            || {
                let mut event = progress.lock().unwrap_or_else(|e| e.into_inner());
                if event.total != Some(event.downloaded) {
                    emit(&event);
                }
                event.phase = UpdatePhase::Installing;
                emit(&event);
            },
        )
        .await
    {
        Ok(bytes) => bytes,
        Err(error) => {
            // 下载或验签失败不关闭服务，保留已确认版本供重试。
            *manager.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some((context, update));
            return Err(update_error(error));
        }
    };
    // 下载和签名校验结束才能释放请求。停服会排空写入，不能持有自己的写屏障。
    drop(request);
    state.shutdown();
    if let Err(error) = update.install(&bytes) {
        crate::window::show_main(app);
        *manager.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some((context, update));
        return Err(update_error(error));
    }
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signature_errors_are_redacted() {
        let error = update_error(tauri_plugin_updater::Error::SignatureUtf8(
            "sensitive".into(),
        ));
        assert_eq!(error.code, ErrorCode::CorruptFile);
        assert!(!error.message.contains("sensitive"));
    }
    #[test]
    fn proxy_validation() {
        assert!(proxy("http://127.0.0.1:7890").is_some());
        assert!(proxy("https://localhost/").is_some());
        for invalid in [
            "file:///tmp",
            "http:///host",
            "http://a:b@host",
            "https://host/path",
            "http://host:0",
            "http://host?q",
            "http://bad host",
        ] {
            assert!(proxy(invalid).is_none());
        }
    }
    #[test]
    fn concurrent_access_is_busy_until_guard_drops() {
        let manager = UpdateManager::default();
        let guard = manager.enter().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| assert_eq!(manager.enter().err().unwrap().code, ErrorCode::Busy));
        });
        drop(guard);
        assert!(manager.enter().is_ok());
    }
}
