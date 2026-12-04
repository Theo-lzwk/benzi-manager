use crate::error::{DbError, ErrorCode};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ScanError {
    #[error("路径解析到资料根目录以外")]
    OutsideRoot,
    #[error("主库已有扫描在运行")]
    Busy,
    #[error("扫描参数无效")]
    Invalid,
    #[error("文件路径不是 Unicode")]
    Unicode,
    #[error("压缩包损坏或索引越界")]
    Corrupt,
    #[error("根目录不可用")]
    Offline,
    #[error("扫描发布已取消")]
    Cancelled,
    #[error("文件系统操作失败")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] DbError),
    #[error("无法启动扫描线程")]
    Pool(#[from] rayon::ThreadPoolBuildError),
}
impl ScanError {
    /// 返回该错误的稳定契约代码。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::OutsideRoot => ErrorCode::PathNotAllowed,
            Self::Busy => ErrorCode::Busy,
            Self::Invalid => ErrorCode::InvalidArgument,
            Self::Unicode => ErrorCode::PathNotUnicode,
            Self::Corrupt => ErrorCode::CorruptFile,
            Self::Offline => ErrorCode::LibraryOffline,
            Self::Cancelled => ErrorCode::Cancelled,
            Self::Database(err) => err.code(),
            Self::Pool(_) => ErrorCode::Internal,
            Self::Io(err) => match err.kind() {
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
                    ErrorCode::NotFound
                }
                std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
                _ => ErrorCode::Io,
            },
        }
    }
}
