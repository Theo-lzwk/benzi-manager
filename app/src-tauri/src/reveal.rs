use crate::{
    error::{database, error, io as io_error},
    paths,
    state::Service,
};
use benzi_core::{db::repo::EditionId, error::ErrorCode, query};
use benzi_ipc::{EditionArgs, IpcError};
use std::{io, path::Path};

pub(crate) type Launcher = fn(&str) -> io::Result<()>;

#[cfg(windows)]
pub(crate) const LAUNCHER: Option<Launcher> = Some(launch);
#[cfg(not(windows))]
pub(crate) const LAUNCHER: Option<Launcher> = None;

/// 通过数据库中的版本定位信息启动资源管理器。
pub(crate) fn edition_reveal(
    service: &Service,
    args: EditionArgs,
    launch: Launcher,
) -> Result<(), IpcError> {
    let source = service
        .db
        .read(|conn| query::edition_source(conn, EditionId(args.edition_id.0)))
        .map_err(database)?
        .ok_or_else(|| error(ErrorCode::NotFound))?;
    let location = service.edition_location(&source)?;
    launch(&explorer_argument(&location.path)?).map_err(io_error)
}

fn explorer_argument(path: &Path) -> Result<String, IpcError> {
    path.to_str()
        .ok_or_else(|| error(ErrorCode::PathNotUnicode))?;
    // 如果祖先目录也有这类名字，普通路径无法到达该目录，继续退回到可表示的上级。
    let special = path
        .ancestors()
        .filter(|part| {
            part.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(['.', ' ']))
        })
        .last();
    let target = match special {
        Some(part) => {
            log::info!("版本路径包含以点或空格结尾的名称，资源管理器改为打开上级文件夹");
            part.parent()
                .ok_or_else(|| error(ErrorCode::PathNotAllowed))?
        }
        None => path,
    };
    // 扩展路径仅在传给 Explorer 时转换，文件系统解析仍使用扩展路径。
    let target = paths::display_path(target);
    if target.starts_with(r"\\?\") || target.contains('"') {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    Ok(if special.is_none() {
        format!("/select,\"{target}\"")
    } else {
        format!("\"{target}\"")
    })
}

#[cfg(windows)]
fn launch(argument: &str) -> io::Result<()> {
    use std::os::windows::process::CommandExt;

    std::process::Command::new("explorer.exe")
        .raw_arg(argument)
        .spawn()
        .map(drop)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn explorer_argument_converts_unc_prefix() {
        assert_eq!(
            explorer_argument(Path::new(r"\\?\UNC\server\share\合成.zip")).unwrap(),
            r#"/select,"\\server\share\合成.zip""#
        );
    }

    #[test]
    fn explorer_argument_preserves_long_unicode_path() {
        let target = format!(r"C:\{}合成.cbz", r"测试目录\".repeat(60));
        let extended = format!(r"\\?\{target}");
        assert!(target.encode_utf16().count() > 260);
        assert_eq!(
            explorer_argument(Path::new(&extended)).unwrap(),
            format!("/select,\"{target}\"")
        );
    }

    #[test]
    fn explorer_argument_opens_parent_for_trailing_dots_and_spaces() {
        for path in [
            r"\\?\C:\合成目录\sample.",
            r"\\?\C:\合成目录\sample ",
            r"\\?\C:\合成目录\子目录.\sample.cbz",
        ] {
            assert_eq!(
                explorer_argument(Path::new(path)).unwrap(),
                r#""C:\合成目录""#
            );
        }
    }
}

pub(crate) fn data_dir(path: &Path) -> Result<(), IpcError> {
    if path.as_os_str().is_empty() || !path.metadata().map_err(io_error)?.is_dir() {
        return Err(error(ErrorCode::NotFound));
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(crate::paths::display_path(path))
            .spawn()
            .map(drop)
            .map_err(io_error)
    }
    #[cfg(not(windows))]
    Err(error(ErrorCode::NotImplemented))
}

pub(crate) fn pages_reveal(
    service: &Service,
    args: benzi_ipc::ProgressArgs,
    launch: Launcher,
) -> Result<(), IpcError> {
    reveal_page(
        &service.raw_page(args, benzi_core::pages::PageRead::Location)?,
        launch,
    )
}
pub(crate) fn reveal_page(
    page: &benzi_core::pages::RawPage,
    launch: Launcher,
) -> Result<(), IpcError> {
    launch(&explorer_argument(&page.reveal_path)?).map_err(io_error)
}
