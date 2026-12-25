//! 查询路径所在卷及当前挂载的盘符。

use std::path::{Path, PathBuf};

use thiserror::Error;

#[cfg(windows)]
mod win;

pub mod recycle;
mod secret;
pub use secret::{protect_secret, unprotect_secret};

#[cfg(windows)]
mod caption;
#[cfg(windows)]
pub use caption::{set_caption_colors, set_window_appearance, set_window_corners, WindowBackdrop};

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

/// 一次盘符轮询返回的卷和单盘错误诊断。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MountedVolumes {
    /// 按盘符排序，每个卷序列号保留第一个真实盘符。
    pub volumes: Vec<MountedVolume>,
    /// 查询失败的盘符和对应的 `PlatformError::code()`。
    pub skipped: Vec<(PathBuf, &'static str)>,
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

/// 按 A–Z 查询真实盘符及卷序列号，无需打开卷设备。
/// 排除替代盘符和网络盘。单盘查询失败时记录诊断并继续轮询。
pub fn mounted_volumes() -> Result<MountedVolumes, PlatformError> {
    #[cfg(windows)]
    {
        win::mounted_volumes()
    }
    #[cfg(not(windows))]
    {
        Err(PlatformError::Unsupported)
    }
}

/// 给已存在的文件或文件夹加上隐藏属性，保留其他属性。Windows 以外什么都不做。
/// 路径先规范化成扩展形式，不受 260 字符限制。
pub fn set_hidden(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        win::set_hidden(path)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Ok(())
    }
}

/// 按卷序列号返回第一个匹配的真实盘符。单盘诊断可通过 `mounted_volumes` 获取。
pub fn find_mount_by_serial(serial: u32) -> Result<Option<PathBuf>, PlatformError> {
    Ok(mounted_volumes()?
        .volumes
        .into_iter()
        .find(|volume| volume.serial == serial)
        .map(|volume| volume.mount))
}

/// 规范化现存的绝对路径，返回实际卷挂载点和以 '/' 分隔的 Unicode 相对路径。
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

/// 在挂载点下逐段拼接卷相对路径，Windows 上返回扩展路径。
/// 保留名字末尾的点和空格，无需访问文件系统。
pub fn volume_path(mount: &Path, rel_path: &str) -> Result<PathBuf, PlatformError> {
    if !mount.is_absolute() {
        return Err(PlatformError::InvalidArgument("需要绝对挂载路径"));
    }
    #[cfg(windows)]
    let mut path = win::extended_mount(mount)?;
    #[cfg(not(windows))]
    let mut path = mount.to_owned();
    if !rel_path.is_empty() {
        for part in rel_path.split(['\\', '/']) {
            if matches!(part, "" | "." | "..") || part.contains([':', '\0']) {
                return Err(PlatformError::InvalidArgument("无效卷相对路径"));
            }
            path.push(part);
        }
    }
    Ok(path)
}
