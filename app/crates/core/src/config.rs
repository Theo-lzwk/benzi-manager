//! 解析运行目录和资料库的只读状态。

use serde::Serialize;
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// 提供给界面的应用版本和目录状态。
#[derive(Clone, Debug, Serialize)]
pub struct AppInfo {
    /// 当前应用版本。
    pub version: &'static str,
    /// 应用的运行数据目录。
    pub data_dir: PathBuf,
    /// 已配置的资料库目录。
    pub library: Option<PathBuf>,
    /// 能否读取资料库的目录列表。
    pub library_readable: bool,
}

/// 无法解析默认数据目录的原因。
#[derive(Debug, Error)]
pub enum ConfigError {
    /// 操作系统无法提供当前可执行文件的路径。
    #[error("无法取得可执行文件路径：{0}")]
    CurrentExecutable(#[from] io::Error),
    /// 可执行文件的路径没有父目录。
    #[error("无法取得可执行文件所在目录")]
    MissingExecutableDirectory,
}

/// 读取当前进程的目录配置并探测资料库的可读性。
///
/// # Errors
/// 未配置 `BENZI_DATA_DIR` 且无法取得可执行文件所在目录时返回错误。
pub fn app_info() -> Result<AppInfo, ConfigError> {
    resolve(
        env::var_os("BENZI_LIBRARY"),
        env::var_os("BENZI_DATA_DIR"),
        default_data_dir,
    )
}

fn default_data_dir() -> Result<PathBuf, ConfigError> {
    data_dir_for_executable(&env::current_exe()?)
}

fn data_dir_for_executable(executable: &Path) -> Result<PathBuf, ConfigError> {
    executable
        .parent()
        .map(|directory| directory.join("data"))
        .ok_or(ConfigError::MissingExecutableDirectory)
}

fn resolve(
    library: Option<OsString>,
    data_dir: Option<OsString>,
    default_data_dir: impl FnOnce() -> Result<PathBuf, ConfigError>,
) -> Result<AppInfo, ConfigError> {
    let library = library.filter(|path| !path.is_empty()).map(PathBuf::from);
    let data_dir = data_dir
        .filter(|path| !path.is_empty())
        .map_or_else(default_data_dir, |path| Ok(PathBuf::from(path)))?;
    let library_readable = library.as_deref().is_some_and(is_readable_directory);

    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        data_dir,
        library,
        library_readable,
    })
}

fn is_readable_directory(path: &Path) -> bool {
    path.canonicalize()
        .and_then(fs::read_dir)
        .is_ok_and(|mut entries| entries.next().transpose().is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_unset_and_empty_environment_values() {
        let executable = env::current_exe().unwrap();
        let expected_data_dir = executable.parent().unwrap().join("data");
        for library in [None, Some(OsString::new())] {
            for data_dir in [None, Some(OsString::new())] {
                let info = resolve(library.clone(), data_dir, default_data_dir).unwrap();
                assert_eq!(info.data_dir, expected_data_dir);
                assert_eq!(info.library, None);
                assert!(!info.library_readable);
            }
        }
    }

    #[test]
    fn propagates_missing_executable_directory() {
        let error = resolve(None, None, || data_dir_for_executable(Path::new(""))).unwrap_err();
        assert!(matches!(error, ConfigError::MissingExecutableDirectory));
    }

    #[test]
    fn preserves_non_ascii_paths_and_uses_configured_data_directory() {
        let library = Path::new("テスト").join("汉化");
        let data_dir = Path::new("テスト").join("应用数据");
        let info = resolve(
            Some(library.clone().into_os_string()),
            Some(data_dir.clone().into_os_string()),
            || panic!("已配置数据目录"),
        )
        .unwrap();
        assert_eq!(info.data_dir, data_dir);
        assert_eq!(info.library, Some(library));
    }

    #[test]
    fn distinguishes_a_readable_directory_from_a_file() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let fallback = || Ok(crate_dir.join("data"));
        let directory_info =
            resolve(Some(crate_dir.as_os_str().to_owned()), None, fallback).unwrap();
        assert!(directory_info.library_readable);

        let file = crate_dir.join("Cargo.toml");
        let file_info = resolve(Some(file.into_os_string()), None, fallback).unwrap();
        assert!(!file_info.library_readable);
    }
}
