use std::path::PathBuf;
use std::process::ExitCode;

use benzi_platform::{mounted_volumes, volume_of, PlatformError};

fn show(path: PathBuf) -> Result<(), PlatformError> {
    let info = volume_of(&path)?;
    let mount = info.mount.ancestors().last().unwrap_or(&info.mount);
    let drive = mount
        .to_str()
        .filter(|name| name.as_bytes().get(1) == Some(&b':'))
        .unwrap_or("无盘符");
    println!("{drive} {:08X} {:?}", info.serial, info.bus_type);
    let mounted = mounted_volumes()?;
    for volume in mounted.volumes {
        println!("{} {:08X}", volume.mount.display(), volume.serial);
    }
    for (mount, code) in mounted.skipped {
        eprintln!("{} {code}", mount.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("用法：volinfo <路径>");
        return ExitCode::FAILURE;
    };
    if let Err(error) = show(PathBuf::from(path)) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
