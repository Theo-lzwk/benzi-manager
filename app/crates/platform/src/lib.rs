//! 查询路径所在卷及当前挂载的盘符。

use std::path::{Path, PathBuf};

use thiserror::Error;

#[cfg(windows)]
mod win;

/// 卷所在设备的总线类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusType {
    Usb,
    Sata,
    Nvme,
    Sas,
    Scsi,
    Virtual,
    Unknown,
}

/// 路径所在卷的标识和设备属性。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    pub mount: PathBuf,
    pub serial: u32,
    pub guid_path: Option<String>,
    pub label: Option<String>,
    pub fs_name: Option<String>,
    pub bus_type: BusType,
    pub seek_penalty: Option<bool>,
}

/// 已挂载盘符与对应的卷序列号。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountedVolume {
    pub mount: PathBuf,
    pub serial: u32,
}

/// 平台查询失败的原因。
#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("找不到指定路径或卷")]
    NotFound,
    #[error("没有权限访问指定路径或卷")]
    PermissionDenied,
    #[error("无效路径：{0}")]
    InvalidArgument(&'static str),
    #[error("{context}（系统错误 {code}）")]
    Os { code: u32, context: &'static str },
    #[error("当前平台不支持卷查询")]
    Unsupported,
}

impl PlatformError {
    /// 返回与 S002 §6.1 对应的错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::PermissionDenied => "permission_denied",
            Self::InvalidArgument(_) | Self::Unsupported => "invalid_argument",
            Self::Os { .. } => "io",
        }
    }
}

/// 查询路径所在卷的完整信息，尝试以查询权限读取设备属性。
pub fn volume_of(path: &Path) -> Result<VolumeInfo, PlatformError> {
    #[cfg(windows)]
    {
        win::volume_of(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(PlatformError::Unsupported)
    }
}

/// 按 A–Z 查询有介质的盘符及卷序列号，无需打开卷设备。
pub fn mounted_volumes() -> Result<Vec<MountedVolume>, PlatformError> {
    #[cfg(windows)]
    {
        win::mounted_volumes()
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// 按卷序列号返回第一个匹配的盘符挂载点。
pub fn find_mount_by_serial(serial: u32) -> Result<Option<PathBuf>, PlatformError> {
    Ok(mounted_volumes()?
        .into_iter()
        .find(|volume| volume.serial == serial)
        .map(|volume| volume.mount))
}

/// 拆分绝对路径，返回挂载点和以 '/' 分隔的 Unicode 相对路径。
/// 路径段不能含有相对导航符号，卷根的相对路径为空。
pub fn split_volume_path(path: &Path) -> Result<(PathBuf, String), PlatformError> {
    #[cfg(windows)]
    {
        win::split_volume_path(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(PlatformError::Unsupported)
    }
}
