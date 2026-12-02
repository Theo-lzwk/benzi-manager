#![cfg(windows)]

use std::env;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use benzi_platform::{
    find_mount_by_serial, mounted_volumes, split_volume_path, volume_of, BusType,
};

#[test]
fn data_volume_and_drive_polling() {
    let data_dir = env::var_os("BENZI_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let info = volume_of(&data_dir).unwrap();
    assert_ne!(info.serial, 0);
    assert_eq!(info.fs_name.as_deref(), Some("NTFS"));
    assert_eq!(volume_of(&info.mount).unwrap().serial, info.serial);

    let volumes = mounted_volumes().unwrap();
    let first = volumes
        .iter()
        .find(|volume| volume.serial == info.serial)
        .unwrap();
    assert_eq!(
        find_mount_by_serial(info.serial).unwrap(),
        Some(first.mount.clone())
    );

    let start = Instant::now();
    for _ in 0..100 {
        std::hint::black_box(mounted_volumes().unwrap());
    }
    println!(
        "mounted_volumes() × 100：平均 {:.3} ms",
        start.elapsed().as_secs_f64() * 10.0
    );
}

#[test]
fn library_is_usb_without_seek_penalty() {
    let Some(library) = env::var_os("BENZI_LIBRARY") else {
        println!("跳过卷设备检查：未设置 BENZI_LIBRARY");
        return;
    };
    let library = Path::new(&library);
    if !library.try_exists().unwrap() {
        println!("跳过卷设备检查：资料库路径不存在");
        return;
    }
    let info = volume_of(library).unwrap();
    assert_eq!(info.bus_type, BusType::Usb);
    assert_eq!(info.seek_penalty, Some(false));
}

struct TempTree(PathBuf);

impl TempTree {
    fn new() -> Self {
        let temp_dir = env::temp_dir();
        if let Some(library) = env::var_os("BENZI_LIBRARY") {
            match fs::canonicalize(library) {
                Ok(library) => assert!(
                    !fs::canonicalize(&temp_dir).unwrap().starts_with(library),
                    "临时目录位于资料库内，无法创建长路径测试目录"
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("无法核实资料库位置：{error}"),
            }
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = temp_dir.join(format!("benzi-platform-{}-{timestamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn handles_long_unicode_paths_and_missing_entries() {
    let tree = TempTree::new();
    let root_info = volume_of(&tree.0).unwrap();
    let segment = "人工测试_日本語_全角Ａ_".repeat(4);
    let segments = [&segment; 8];
    let long_path = segments
        .iter()
        .fold(tree.0.clone(), |path, part| path.join(part));
    assert!(long_path.as_os_str().encode_wide().count() > 260);
    fs::create_dir_all(&long_path).unwrap();

    let extended = fs::canonicalize(&long_path).unwrap();
    let (_, temp_relative) = split_volume_path(&tree.0).unwrap();
    let expected_relative = format!("{temp_relative}/{}", segments.map(String::as_str).join("/"));
    for input in [&long_path, &extended] {
        assert_eq!(volume_of(input).unwrap().serial, root_info.serial);
        assert_eq!(
            split_volume_path(input).unwrap(),
            (root_info.mount.clone(), expected_relative.clone()),
        );
    }
    let error = volume_of(&long_path.join("missing")).unwrap_err();
    assert_eq!(error.code(), "not_found");
}
