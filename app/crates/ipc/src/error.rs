use serde::{Deserialize, Serialize};
use thiserror::Error;
use ts_rs::TS;

macro_rules! error_codes {
    ($($variant:ident),+ $(,)?) => {
        /// IPC 线上错误码。
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
        #[serde(rename_all = "snake_case")]
        pub enum ErrorCode {
            $($variant),+
        }

        impl ErrorCode {
            pub(crate) const ALL: &[Self] = &[$(Self::$variant),+];
        }
    };
}

error_codes! {
    InvalidArgument, NotFound, AlreadyExists, Conflict, PathNotAllowed, TargetInLibrary,
    LibraryOffline, RootOffline, RootMissing, PermissionDenied, Io, UnsupportedFormat, CorruptFile,
    PathNotUnicode, Database, DbTooNew, MigrationFailed, Busy, Cancelled,
    Timeout, NotImplemented, Network, RegionBlocked, RateLimited, ParseFailed, OnlineDisabled, Internal,
}

impl ErrorCode {
    /// 返回此错误是否允许重试。
    pub const fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::Network
                | Self::RateLimited
                | Self::Io
                | Self::Busy
                | Self::Timeout
                | Self::LibraryOffline
                | Self::RootOffline
                | Self::RootMissing
        )
    }
}

/// 命令失败时返回的线上形状。
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, TS)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct IpcError {
    pub code: ErrorCode,
    pub message: String,
    pub detail: Option<String>,
    pub retryable: bool,
}

impl IpcError {
    /// 创建错误，并根据错误码设定是否允许重试。
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
            retryable: code.is_retryable(),
        }
    }

    /// 添加用于日志和详情展示的底层信息。
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}
