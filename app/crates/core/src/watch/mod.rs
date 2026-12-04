//! 递归接收只读目录通知，在候选子树停止变化后发出增量扫描范围。
//!
//! Windows 上 `notify` 可能静默丢失溢出通知或停止订阅。定期重建订阅后，立即请求一次全根增量检查。
//! 根目录仍可列出时，重订阅失败会每 30 秒重试。根目录不可列出时，结束监控并通知调用方。
//!
//! 回调只应做入队等短操作。停止或释放会丢弃待投递事件。停止返回后，最多还有一个已经取得投递权的
//! 回调可能进入用户函数。已开始的回调可以完成。

pub(crate) mod callback;

#[cfg(windows)]
mod inbox;

#[cfg(windows)]
mod windows;

use crate::{
    db::{repo::RootId, LibraryDb},
    error::DbError,
    scan::{ScanMode, ScanRequest},
};
use std::{io, path::PathBuf, sync::Arc, time::Duration};
use thiserror::Error;

/// 某个根目录中已静默的扫描范围。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WatchBatch {
    pub root_id: RootId,
    pub scope: WatchScope,
}

/// 定向检查若干目录，或检查整个根。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WatchScope {
    /// 根相对路径，空字符串表示根目录本身收到定向通知。
    Directories(Vec<String>),
    /// 通知丢失，需要全根增量检查，现有监控继续运行。
    Overflow,
    /// 根目录无法列出，监控已终止。根目录重新在线时需重新挂监控并全根检查。
    Terminated,
}

impl WatchBatch {
    /// 使用调用方刚解析的根路径和卷身份构造增量扫描请求。
    pub fn into_scan_requests(
        self,
        root_path: PathBuf,
        threads: usize,
        expected_serial: Option<u32>,
    ) -> Vec<ScanRequest> {
        let scopes = match self.scope {
            WatchScope::Directories(paths) => paths.into_iter().map(Some).collect(),
            WatchScope::Overflow | WatchScope::Terminated => vec![None],
        };
        scopes
            .into_iter()
            .map(|subtree| ScanRequest {
                root_id: self.root_id,
                root_path: root_path.clone(),
                mode: ScanMode::Incremental,
                threads,
                subtree,
                expected_serial,
            })
            .collect()
    }
}

/// 根监控启动失败。
#[derive(Debug, Error)]
pub enum WatchError {
    #[error("无法监控资料根目录")]
    Io(#[from] io::Error),
    #[cfg(windows)]
    #[error("无法订阅资料根目录的变动通知")]
    Notify(#[from] notify::Error),
    #[error(transparent)]
    Database(#[from] DbError),
    #[error("当前平台不支持根目录监控")]
    Unsupported,
}

/// 持有一个根目录的递归监控。
pub struct RootWatcher {
    #[cfg(windows)]
    worker: Option<windows::Worker>,
}

type Ready = Box<dyn Fn(WatchBatch) + Send + Sync>;

/// 根监控的静默与周期重订阅设置。
#[derive(Clone, Copy, Debug)]
pub struct WatchOptions {
    /// 静默时间。为空时读取主库设置，未提供主库时用 3 秒。
    pub quiet: Option<Duration>,
    /// 重建订阅的间隔，必须大于零，默认为 10 分钟。
    pub rearm_interval: Duration,
}

impl Default for WatchOptions {
    fn default() -> Self {
        Self {
            quiet: None,
            rearm_interval: Duration::from_secs(10 * 60),
        }
    }
}

impl RootWatcher {
    /// 监控一个绝对目录。没有目录快照时，按新目录的规则合并候选。
    pub fn start(
        root_id: RootId,
        root_path: PathBuf,
        quiet: Duration,
        on_ready: Ready,
    ) -> Result<Self, WatchError> {
        Self::start_with_options(
            root_id,
            root_path,
            None,
            WatchOptions {
                quiet: Some(quiet),
                ..WatchOptions::default()
            },
            on_ready,
        )
    }

    /// 根据主库快照识别已知的书和多卷目录。静默时间为空时读取应用设置。
    pub fn start_with_db(
        root_id: RootId,
        root_path: PathBuf,
        db: Arc<LibraryDb>,
        quiet: Option<Duration>,
        on_ready: Ready,
    ) -> Result<Self, WatchError> {
        Self::start_with_options(
            root_id,
            root_path,
            Some(db),
            WatchOptions {
                quiet,
                ..WatchOptions::default()
            },
            on_ready,
        )
    }

    /// 按指定设置监控根目录，可提供主库以识别已知书和多卷目录。
    pub fn start_with_options(
        root_id: RootId,
        root_path: PathBuf,
        db: Option<Arc<LibraryDb>>,
        options: WatchOptions,
        on_ready: Ready,
    ) -> Result<Self, WatchError> {
        if options.rearm_interval.is_zero() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "重订阅间隔必须大于零").into());
        }
        let quiet = match (options.quiet, &db) {
            (Some(quiet), _) => quiet,
            (None, Some(db)) => Duration::from_secs(u64::from(
                db.read(crate::db::repo::settings::get)?.watch_quiet_secs,
            )),
            (None, None) => Duration::from_secs(3),
        };
        #[cfg(windows)]
        {
            Ok(Self {
                worker: Some(windows::Worker::start(
                    root_id,
                    root_path,
                    quiet,
                    options.rearm_interval,
                    db,
                    on_ready,
                )?),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (root_id, root_path, quiet, db, on_ready);
            Err(WatchError::Unsupported)
        }
    }

    /// 请求停止监控，最多等待 900 毫秒。已经取得投递权的回调仍可以执行。
    pub fn stop(&mut self) {
        #[cfg(windows)]
        if let Some(worker) = self.worker.take() {
            worker.stop();
        }
    }
}

impl Drop for RootWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}
