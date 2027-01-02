//! 数据与接口契约定义的错误码。

use thiserror::Error;

macro_rules! error_codes {
    ($($variant:ident => $wire:literal),+ $(,)?) => {
        /// S002 定义的稳定错误码。
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum ErrorCode {
            $($variant),+
        }

        impl ErrorCode {
            /// 返回错误码在数据库和接口中的字符串。
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            /// 从数据库或接口字符串解析错误码。
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($wire => Some(Self::$variant)),+,
                    _ => None,
                }
            }
        }
    };
}

error_codes! {
    InvalidArgument => "invalid_argument",
    NotFound => "not_found",
    AlreadyExists => "already_exists",
    Conflict => "conflict",
    TargetInLibrary => "target_in_library",
    PathNotAllowed => "path_not_allowed",
    LibraryOffline => "library_offline",
    RootOffline => "root_offline",
    RootMissing => "root_missing",
    PermissionDenied => "permission_denied",
    Io => "io",
    UnsupportedFormat => "unsupported_format",
    CorruptFile => "corrupt_file",
    PathNotUnicode => "path_not_unicode",
    Database => "database",
    DbTooNew => "db_too_new",
    MigrationFailed => "migration_failed",
    Busy => "busy",
    Cancelled => "cancelled",
    Timeout => "timeout",
    NotImplemented => "not_implemented",
    Network => "network",
    RegionBlocked => "region_blocked",
    RateLimited => "rate_limited",
    ParseFailed => "parse_failed",
    OnlineDisabled => "online_disabled",
    Internal => "internal",
}

impl ErrorCode {
    /// 返回该错误是否允许重试。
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

/// 打开数据库或执行数据库操作时发生的错误。
#[derive(Debug, Error)]
pub enum DbError {
    #[error("{1}")]
    Recycle(ErrorCode, &'static str),
    #[error("数据库操作失败")]
    Sqlite(#[from] rusqlite::Error),
    #[error("无法访问数据库文件")]
    Io(#[from] std::io::Error),
    #[error("数据库文件不属于本程序")]
    WrongApplication,
    #[error("数据库版本 {found} 高于程序支持的版本 {supported}")]
    TooNew { found: i32, supported: i32 },
    #[error("数据库迁移失败")]
    Migration(#[source] Box<DbError>),
    #[error("数据库迁移记录与程序不符")]
    MigrationHistory,
    #[error("数据库迁移列表不连续")]
    MigrationOrder,
    #[error("SQLite 未能完成在线备份")]
    BackupIncomplete,
    #[error("数据库写线程或读连接池已停止")]
    Closed,
    #[error("不能在数据库写线程内再次向自身提交写操作")]
    ReentrantWrite,
    #[error("数据库参数无效：{0}")]
    InvalidArgument(&'static str),
    #[error("未找到数据库记录")]
    NotFound,
    #[error("关联记录冲突：{0}")]
    Conflict(&'static str),
    // 名称仅供桌面提示，不写入错误日志。
    #[error("智能合集仍在使用来源标签，不能合并")]
    TagCollections(Vec<String>),
    #[error("无法生成数据库标识")]
    Random(#[source] getrandom::Error),
}

impl DbError {
    /// 将数据库错误映射到接口错误码。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Recycle(code, _) => *code,
            Self::Sqlite(rusqlite::Error::SqliteFailure(error, _)) => match error.code {
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                    ErrorCode::Busy
                }
                _ => ErrorCode::Database,
            },
            Self::Io(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                ErrorCode::PermissionDenied
            }
            Self::Io(_) => ErrorCode::Io,
            Self::TooNew { .. } => ErrorCode::DbTooNew,
            Self::Migration(_) | Self::MigrationHistory | Self::MigrationOrder => {
                ErrorCode::MigrationFailed
            }
            Self::InvalidArgument(_) => ErrorCode::InvalidArgument,
            Self::NotFound => ErrorCode::NotFound,
            Self::Conflict(_) | Self::TagCollections(_) => ErrorCode::Conflict,
            _ => ErrorCode::Database,
        }
    }
}
