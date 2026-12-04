#![cfg(windows)]

use std::env;
use std::fs;
use std::os::windows::{ffi::OsStrExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use benzi_platform::{
    find_mount_by_serial, mounted_volumes, split_volume_path, volume_of, volume_path, BusType,
};
use windows::Win32::Storage::FileSystem::GetLogicalDrives;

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
        .volumes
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
        Self::under(&env::temp_dir())
    }

    fn under(parent: &Path) -> Self {
        static NEXT_TREE: AtomicUsize = AtomicUsize::new(0);
        if let Some(library) = env::var_os("BENZI_LIBRARY") {
            match fs::canonicalize(library) {
                Ok(library) => assert!(
                    !fs::canonicalize(parent).unwrap().starts_with(library),
                    "临时目录位于资料库内，无法创建测试目录"
                ),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("无法核实资料库位置：{error}"),
            }
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT_TREE.fetch_add(1, Ordering::Relaxed);
        let root = parent.join(format!(
            "benzi-platform-{}-{timestamp}-{sequence}",
            std::process::id()
        ));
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
fn volume_path_preserves_trailing_dots_and_spaces() {
    let tree = TempTree::new();
    let root = fs::canonicalize(&tree.0).unwrap();
    for (name, data) in [("sample", b'a'), ("sample.", b'b'), ("sample ", b'c')] {
        let directory = root.join("示例").join(name);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("marker"), [data]).unwrap();
        assert_eq!(
            fs::read(volume_path(&tree.0, &format!(r"示例\{name}/marker")).unwrap()).unwrap(),
            [data],
        );
    }
    // volume_path 不访问文件系统、不解析短名；CI 的临时目录含 8.3 短名，所以用规范化后的路径比较。
    assert_eq!(volume_path(&root, "").unwrap(), root);
    for invalid in [".", "..", "a//b", "a\\", "/a", "a:b"] {
        assert!(volume_path(&tree.0, invalid).is_err());
    }
    let segment = "深".repeat(150);
    let deep = root.join(&segment).join(&segment);
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("marker"), b"long").unwrap();
    let marker = volume_path(&tree.0, &format!("{segment}/{segment}/marker")).unwrap();
    assert_eq!(fs::read(marker).unwrap(), b"long");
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
    assert_eq!(
        split_volume_path(&root_info.mount).unwrap(),
        (root_info.mount.clone(), String::new()),
    );
    let error = volume_of(&long_path.join("missing")).unwrap_err();
    assert_eq!(error.code(), "not_found");
    assert_eq!(
        split_volume_path(&long_path.join("missing"))
            .unwrap_err()
            .code(),
        "not_found",
    );
}

#[test]
fn verbatim_input_uses_windows_separator_rules() {
    let tree = TempTree::new();
    let child = tree.0.join("child");
    fs::create_dir(&child).unwrap();
    let extended = fs::canonicalize(&tree.0).unwrap();
    let ordinary = PathBuf::from(child.to_str().unwrap().replace('\\', "/"));
    assert_eq!(
        split_volume_path(&ordinary).unwrap(),
        split_volume_path(&child).unwrap()
    );
    let malformed = PathBuf::from(format!("{}/child", extended.display()));
    assert!(fs::metadata(&malformed).is_err());
    assert!(split_volume_path(&malformed).is_err());
    assert!(volume_of(&malformed).is_err());
}

#[test]
fn missing_dos_path_does_not_select_a_verbatim_only_name() {
    let tree = TempTree::new();
    let dotted = fs::canonicalize(&tree.0).unwrap().join("sample.");
    fs::create_dir(&dotted).unwrap();
    let dos = tree.0.join("sample.");
    assert!(fs::canonicalize(&dos).is_err());
    assert!(split_volume_path(&dotted).unwrap().1.ends_with("/sample."));
    assert_eq!(split_volume_path(&dos).unwrap_err().code(), "not_found");
    assert_eq!(volume_of(&dos).unwrap_err().code(), "not_found");
}

struct SubstDrive(String);

impl SubstDrive {
    fn new(target: &Path) -> Option<Self> {
        // SAFETY: GetLogicalDrives 无参数，只读取当前逻辑盘符位图。
        let drives = unsafe { GetLogicalDrives() };
        assert_ne!(drives, 0, "读取逻辑盘符失败");
        let letter = (b'A'..=b'Z').find(|&letter| drives & (1 << (letter - b'A')) == 0)?;
        let drive = format!("{}:", char::from(letter));
        let result = Command::new("subst.exe")
            .arg(&drive)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "创建替代盘符失败：{}",
            result.status
        );
        Some(Self(drive))
    }

    fn root(&self) -> PathBuf {
        PathBuf::from(format!("{}\\", self.0))
    }
}

impl Drop for SubstDrive {
    fn drop(&mut self) {
        let result = Command::new("subst.exe").args([&self.0, "/D"]).output();
        if !std::thread::panicking() {
            assert!(
                result.is_ok_and(|output| output.status.success()),
                "删除替代盘符失败"
            );
        }
    }
}

#[test]
fn subst_paths_round_trip_through_the_real_drive() {
    let tree = TempTree::new();
    let target = tree.0.join("目标Ａ");
    fs::create_dir(&target).unwrap();
    let Some(subst) = SubstDrive::new(&tree.0) else {
        println!("跳过替代盘符测试：没有空闲盘符");
        return;
    };
    let alias = subst.root().join("目标Ａ");
    let info = volume_of(&alias).unwrap();
    let expected = volume_of(&target).unwrap();
    assert_eq!(volume_of(&subst.root()).unwrap().serial, expected.serial);
    assert_eq!(info.mount, expected.mount);
    assert_eq!(info.serial, expected.serial);
    assert_eq!(info.bus_type, BusType::Unknown);
    assert_eq!(info.seek_penalty, None);

    let (mount, relative) = split_volume_path(&alias).unwrap();
    assert_eq!(mount, expected.mount);
    let found = find_mount_by_serial(info.serial).unwrap().unwrap();
    let reconstructed = relative
        .split('/')
        .fold(found, |path, segment| path.join(segment));
    assert_eq!(
        fs::canonicalize(reconstructed).unwrap(),
        fs::canonicalize(target).unwrap()
    );

    let mounted = mounted_volumes().unwrap();
    let root = subst.root();
    assert!(mounted.volumes.iter().all(|volume| volume.mount != root));
    assert!(mounted.skipped.iter().all(|(mount, _)| *mount != root));
}

#[test]
fn junction_paths_use_the_target_location() {
    let tree = TempTree::new();
    let target = tree.0.join("target");
    fs::create_dir(&target).unwrap();
    check_junction(&tree.0, &target);

    // 若数据目录和系统临时目录在不同卷上，也验证跨卷联接。
    if let Some(data_dir) = env::var_os("BENZI_DATA_DIR").map(PathBuf::from) {
        if volume_of(&data_dir).unwrap().serial != volume_of(&tree.0).unwrap().serial {
            let target = TempTree::under(&data_dir);
            check_junction(&tree.0, &target.0);
            println!("已验证跨卷目录联接");
        }
    }
}

fn check_junction(parent: &Path, target: &Path) {
    let result = Command::new("cmd.exe")
        .args(["/D", "/V:OFF", "/C"])
        .raw_arg(r#"mklink /J link "%BENZI_TEST_JUNCTION_TARGET%""#)
        .env("BENZI_TEST_JUNCTION_TARGET", target)
        .current_dir(parent)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "创建目录联接失败：{}",
        result.status
    );
    let link = parent.join("link");
    assert_eq!(
        split_volume_path(&link).unwrap(),
        split_volume_path(target).unwrap()
    );
    assert_eq!(volume_of(&link).unwrap(), volume_of(target).unwrap());
    fs::remove_dir(link).unwrap();
}
