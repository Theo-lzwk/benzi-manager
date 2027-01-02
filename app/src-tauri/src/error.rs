use benzi_core::error::{DbError, ErrorCode as CoreCode};
use benzi_ipc::{ErrorCode, IpcError};
use std::{error::Error, io, path::Path};

macro_rules! map_codes {
    ($($code:ident => $message:literal),+ $(,)?) => {
        pub(crate) fn wire_code(code: CoreCode) -> ErrorCode {
            match code {
                $(CoreCode::$code => ErrorCode::$code),+
            }
        }

        pub(crate) fn core_code(code: ErrorCode) -> CoreCode {
            match code {
                $(ErrorCode::$code => CoreCode::$code),+
            }
        }

        pub(crate) fn error(code: CoreCode) -> IpcError {
            let message = match code {
                $(CoreCode::$code => $message),+
            };
            IpcError::new(wire_code(code), message)
        }

        #[test]
        fn core_and_ipc_error_codes_match() {
            $(
                let core = CoreCode::$code;
                let ipc = wire_code(core);
                assert_eq!(serde_json::to_value(ipc).unwrap(), core.as_str());
                assert_eq!(ipc.is_retryable(), core.is_retryable());
                assert_eq!(core_code(ipc), core);
            )+
        }
    }
}

map_codes! {
    InvalidArgument => "参数无效",
    NotFound => "找不到指定的项目",
    AlreadyExists => "目录已经在资料库中",
    Conflict => "数据存在冲突",
    TargetInLibrary => "不能复制到资料库里面",
    PathNotAllowed => "目录与运行数据或已有根目录重叠，或不在允许访问的范围内",
    LibraryOffline => "资料库所在卷当前不可用",
    RootOffline => "根目录离线",
    RootMissing => "找不到资料库根目录：磁盘已连接，但这个目录被移动或改名了",
    PermissionDenied => "没有权限读取指定的项目",
    Io => "无法访问文件",
    UnsupportedFormat => "不支持这种文件格式",
    CorruptFile => "文件已损坏",
    PathNotUnicode => "目录路径不是有效的 Unicode",
    Database => "数据库操作失败",
    DbTooNew => "数据库由较新的程序创建，请升级程序",
    MigrationFailed => "无法升级数据库",
    Busy => "后台服务正在启动或资源正忙，请重试",
    Cancelled => "操作已取消",
    Timeout => "操作超时",
    NotImplemented => "此功能尚未实现",
    Network => "网络请求失败或超时，请稍后重试",
    RegionBlocked => "E-Hentai 在你所在的地区不可用（HTTP 451）。可以改用粘贴画廊链接。",
    RateLimited => "请求过于频繁，请稍后再试",
    ParseFailed => "无法解析画廊数据",
    OnlineDisabled => "在线标签已关闭",
    Internal => "应用内部错误",
}

pub(crate) fn with_cause(code: CoreCode, cause: &dyn Error) -> IpcError {
    let mut detail = cause.to_string();
    let mut current = cause.source();
    while let Some(source) = current {
        detail.push_str(" / ");
        detail.push_str(&source.to_string());
        current = source.source();
    }
    error(code).with_detail(detail)
}

pub(crate) fn database(cause: DbError) -> IpcError {
    if let DbError::TagCollections(names) = &cause {
        let message = format!(
            "无法合并。请先在智能合集「{}」中移除来源标签的引用。",
            names.join("」、「")
        );
        return IpcError::new(ErrorCode::Conflict, message);
    }
    with_cause(cause.code(), &cause)
}

pub(crate) fn job(cause: benzi_core::jobs::JobError) -> IpcError {
    with_cause(cause.code(), &cause)
}

pub(crate) fn io(cause: io::Error) -> IpcError {
    let code = match cause.kind() {
        io::ErrorKind::NotFound => CoreCode::NotFound,
        io::ErrorKind::PermissionDenied => CoreCode::PermissionDenied,
        io::ErrorKind::NotADirectory | io::ErrorKind::InvalidInput => CoreCode::InvalidArgument,
        _ => CoreCode::Io,
    };
    with_cause(code, &cause)
}

pub(crate) fn platform(cause: benzi_platform::PlatformError) -> IpcError {
    let code = CoreCode::parse(cause.code()).unwrap_or(CoreCode::Io);
    with_cause(code, &cause)
}

pub(crate) fn path_string(path: &Path) -> Result<String, IpcError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| error(CoreCode::PathNotUnicode))
}
