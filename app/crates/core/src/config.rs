//! 解析运行目录和资料库的只读状态。

use serde::Serialize;
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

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

/// 读取当前进程的目录配置并探测资料库的可读性。
///
/// # Panics
/// 当未配置 `BENZI_DATA_DIR`，且系统无法提供可执行文件所在目录时终止启动。
pub fn app_info() -> AppInfo {
    resolve(
        env::var_os("BENZI_LIBRARY"),
        env::var_os("BENZI_DATA_DIR"),
        default_data_dir,
    )
}

fn default_data_dir() -> PathBuf {
    let exe = match env::current_exe() {
        Ok(exe) => exe,
        Err(error) => panic!("无法取得可执行文件路径：{error}"),
    };
    match exe.parent() {
        Some(directory) => directory.join("data"),
        None => panic!("无法取得可执行文件所在目录"),
    }
}

fn resolve(
    library: Option<OsString>,
    data_dir: Option<OsString>,
    default_data_dir: impl FnOnce() -> PathBuf,
) -> AppInfo {
    let library = library.filter(|path| !path.is_empty()).map(PathBuf::from);
    let data_dir = data_dir
        .filter(|path| !path.is_empty())
        .map_or_else(default_data_dir, PathBuf::from);
    let library_readable = library.as_deref().is_some_and(is_readable_directory);

    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        data_dir,
        library,
        library_readable,
    }
}

fn is_readable_directory(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| entries.next().transpose().is_ok())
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
                let info = resolve(library.clone(), data_dir, default_data_dir);
                assert_eq!(info.data_dir, expected_data_dir);
                assert_eq!(info.library, None);
                assert!(!info.library_readable);
            }
        }
    }

    #[test]
    fn preserves_non_ascii_paths_and_uses_configured_data_directory() {
        let library = Path::new("テスト").join("汉化");
        let data_dir = Path::new("テスト").join("应用数据");
        let info = resolve(
            Some(library.clone().into_os_string()),
            Some(data_dir.clone().into_os_string()),
            || panic!("已配置数据目录"),
        );
        assert_eq!(info.data_dir, data_dir);
        assert_eq!(info.library, Some(library));
    }

    #[test]
    fn distinguishes_a_readable_directory_from_a_file() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let fallback = || crate_dir.join("data");
        let directory_info = resolve(Some(crate_dir.as_os_str().to_owned()), None, fallback);
        assert!(directory_info.library_readable);

        let file = crate_dir.join("Cargo.toml");
        let file_info = resolve(Some(file.into_os_string()), None, fallback);
        assert!(!file_info.library_readable);
    }
}
