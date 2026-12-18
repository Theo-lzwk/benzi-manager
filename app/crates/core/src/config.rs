//! 解析运行目录和资料库的只读状态。

use serde::Serialize;
use std::{
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// 由可执行文件旁的标记和历史数据判定运行模式。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    Installed,
    Portable,
}

/// 提供给界面的应用版本和目录状态。
#[derive(Clone, Debug, Serialize)]
pub struct AppInfo {
    /// 当前运行模式。
    pub install_mode: InstallMode,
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
        || Ok(env::current_exe()?),
        env::var_os("LOCALAPPDATA"),
    )
}

fn default_data_dir(dir: &Path, local: Option<OsString>) -> (PathBuf, InstallMode) {
    let data = dir.join("data");
    if dir.join("portable").exists() || data.is_dir() || !dir.join(".installed").is_file() {
        return (data, InstallMode::Portable);
    }
    let path = local
        .filter(|p| !p.is_empty())
        .map_or(data, |p| PathBuf::from(p).join("BenziManager").join("data"));
    (path, InstallMode::Installed)
}

fn resolve(
    library: Option<OsString>,
    data_dir: Option<OsString>,
    executable: impl FnOnce() -> Result<PathBuf, ConfigError>,
    local: Option<OsString>,
) -> Result<AppInfo, ConfigError> {
    let library = library.filter(|path| !path.is_empty()).map(PathBuf::from);
    let exe = executable();
    let (data_dir, install_mode) = if let Some(path) = data_dir.filter(|p| !p.is_empty()) {
        let installed = exe
            .as_deref()
            .ok()
            .and_then(Path::parent)
            .is_some_and(|dir| dir.join(".installed").is_file());
        (
            PathBuf::from(path),
            if installed {
                InstallMode::Installed
            } else {
                InstallMode::Portable
            },
        )
    } else {
        default_data_dir(
            exe?.parent()
                .ok_or(ConfigError::MissingExecutableDirectory)?,
            local,
        )
    };
    let library_readable = library.as_deref().is_some_and(is_readable_directory);

    Ok(AppInfo {
        install_mode,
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
    fn install_markers_and_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let local = dir.join("local");
        let data = dir.join("data");
        let run = |override_dir| {
            let info = resolve(
                None,
                override_dir,
                || Ok(dir.join("app.exe")),
                Some(local.clone().into()),
            )
            .unwrap();
            (info.data_dir, info.install_mode)
        };
        use InstallMode::*;
        assert_eq!(run(None), (data.clone(), Portable));
        assert_eq!(run(Some(local.clone().into())), (local.clone(), Portable));
        fs::write(dir.join(".installed"), "").unwrap();
        assert_eq!(run(None), (local.join("BenziManager/data"), Installed));
        assert_eq!(
            run(Some(OsString::new())),
            (local.join("BenziManager/data"), Installed)
        );
        assert_eq!(default_data_dir(dir, None), (data.clone(), Installed));
        fs::create_dir(&data).unwrap();
        assert_eq!(run(None), (data.clone(), Portable));
        fs::remove_dir(&data).unwrap();
        fs::write(dir.join("portable"), "").unwrap();
        assert_eq!(run(None), (data, Portable));
        assert_eq!(run(Some(local.clone().into())), (local, Installed));
    }

    #[test]
    fn install_marker_supports_long_non_ascii_path() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp
            .path()
            .canonicalize()
            .unwrap()
            .join("安装目录".repeat(35))
            .join("便携目录".repeat(35));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".installed"), "").unwrap();
        let local = temp.path().join("本地数据");
        let info = resolve(
            None,
            None,
            || Ok(dir.join("app.exe")),
            Some(local.clone().into()),
        )
        .unwrap();
        assert_eq!(info.data_dir, local.join("BenziManager/data"));
        assert_eq!(info.install_mode, InstallMode::Installed);
    }

    #[test]
    fn resolves_unset_and_empty_environment_values() {
        let executable = env::current_exe().unwrap();
        let expected_data_dir = executable.parent().unwrap().join("data");
        for library in [None, Some(OsString::new())] {
            for data_dir in [None, Some(OsString::new())] {
                let info =
                    resolve(library.clone(), data_dir, || Ok(executable.clone()), None).unwrap();
                assert_eq!(info.data_dir, expected_data_dir);
                assert_eq!(info.library, None);
                assert!(!info.library_readable);
            }
        }
    }

    #[test]
    fn propagates_missing_executable_directory() {
        let error = resolve(None, None, || Ok(PathBuf::new()), None).unwrap_err();
        assert!(matches!(error, ConfigError::MissingExecutableDirectory));
    }

    #[test]
    fn preserves_non_ascii_paths_and_uses_configured_data_directory() {
        let library = Path::new("テスト").join("汉化");
        let data_dir = Path::new("テスト").join("应用数据");
        let info = resolve(
            Some(library.clone().into_os_string()),
            Some(data_dir.clone().into_os_string()),
            || Err(ConfigError::MissingExecutableDirectory),
            None,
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
            resolve(Some(crate_dir.as_os_str().to_owned()), None, fallback, None).unwrap();
        assert!(directory_info.library_readable);

        let file = crate_dir.join("Cargo.toml");
        let file_info = resolve(Some(file.into_os_string()), None, fallback, None).unwrap();
        assert!(!file_info.library_readable);
    }
}
