use super::*;
use benzi_core::{db::repo::editions::EditionFormat, pages::EditionLocation};
use std::{cell::RefCell, time::SystemTime};

thread_local! {static LAST:RefCell<String>=const{RefCell::new(String::new())};}
fn launch(arg: &str) -> io::Result<()> {
    LAST.with(|last| last.replace(arg.into()));
    Ok(())
}
fn check_reveal(page: &RawPage, expected: &Path) {
    reveal::reveal_page(page, launch).unwrap();
    LAST.with(|last| {
        let arg = last.borrow();
        let actual = arg
            .strip_prefix("/select,\"")
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("资源管理器参数格式");
        // CI 的临时目录可能是 8.3 短路径，两边都规范化后再比较。
        assert_eq!(
            Path::new(actual).canonicalize().unwrap(),
            expected.canonicalize().unwrap()
        );
    });
}
fn canonical_temp(temp: &tempfile::TempDir) -> PathBuf {
    temp.path().canonicalize().unwrap()
}
fn folder(dir: &Path) -> EditionLocation {
    EditionLocation {
        path: dir.to_owned(),
        format: EditionFormat::Folder,
    }
}
fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut files = vec![];
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        // Windows 的枚举记录可能保留创建子文件前的目录时间，直接按路径读取最新属性。
        let meta = fs::metadata(item.path()).unwrap();
        files.push((item.path(), meta.len(), meta.modified().unwrap()));
        if meta.is_dir() {
            files.extend(snapshot(&item.path()))
        }
    }
    files.sort();
    files
}

#[test]
fn folder_copy_reveal_and_protect_roots() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    let book = root.join("book");
    fs::create_dir_all(&book).unwrap();
    fs::write(book.join("1.png"), b"first").unwrap();
    let source = book.join("2.png");
    fs::write(&source, b"second").unwrap();
    let page = pages::read_raw_page(&folder(&book), 1, pages::PageRead::Full).unwrap();
    check_reveal(&page, &source);
    let before = snapshot(&root);
    let roots = [root.clone()];
    for dir in [&root, &book, &fs::canonicalize(&book).unwrap()] {
        assert_eq!(
            copy_to(&page, dir, &roots).unwrap_err().code,
            benzi_ipc::ErrorCode::TargetInLibrary
        );
    }
    #[cfg(windows)]
    assert_eq!(
        copy_to(&page, &book, &[temp.path().join("ROOT")])
            .unwrap_err()
            .code,
        benzi_ipc::ErrorCode::TargetInLibrary
    );
    assert_eq!(snapshot(&root), before);
    for name in ["2.png", "2 (2).png", "2 (3).png"] {
        let result = copy_to(&page, temp.path(), &roots).unwrap();
        assert_eq!(
            result.path,
            paths::display_path(&canonical_temp(&temp).join(name))
        );
        assert_eq!(fs::read(result.path).unwrap(), b"second");
    }
    assert_eq!(
        copy_to(&page, &temp.path().join("missing"), &roots)
            .unwrap_err()
            .code,
        benzi_ipc::ErrorCode::NotFound
    );
}

#[test]
fn page_info_by_signature() {
    let temp = tempfile::tempdir().unwrap();
    for (bytes, format) in [
        (&b"\xff\xd8\xff"[..], PageFormat::Jpeg),
        (b"\x89PNG\r\n\x1a\n", PageFormat::Png),
        (b"RIFF1234WEBP", PageFormat::Webp),
        (b"GIF89a", PageFormat::Gif),
        (b"BM", PageFormat::Bmp),
        (b"1234ftypavif", PageFormat::Avif),
        (b"other", PageFormat::Unknown),
    ] {
        fs::write(temp.path().join("a.jpg"), bytes).unwrap();
        let result =
            info(pages::read_raw_page(&folder(temp.path()), 0, pages::PageRead::Header).unwrap());
        assert_eq!(result.format, format);
        assert_eq!(result.bytes, bytes.len() as u64);
        assert!(result.modified_at.is_some());
    }
}

#[test]
fn zip_copy_info_and_reveal() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("sample.zip");
    // 无压缩条目，使用标准 CRC32 校验串。
    let name = b"dir/a.png";
    let mut zip = vec![0; 30];
    zip[..4].copy_from_slice(b"PK\x03\x04");
    zip[14..18].copy_from_slice(&0xcbf43926u32.to_le_bytes());
    zip[18] = 9;
    zip[22] = 9;
    zip[26] = 9;
    zip.extend(name);
    zip.extend(b"123456789");
    let mut central = [0; 46];
    central[..4].copy_from_slice(b"PK\x01\x02");
    central[6..32].copy_from_slice(&zip[4..30]);
    central[14] = 33;
    central[15] = 0x50;
    zip.extend(central);
    zip.extend(name);
    let mut end = [0; 22];
    end[..4].copy_from_slice(b"PK\x05\x06");
    end[8] = 1;
    end[10] = 1;
    end[12] = 55;
    end[16] = 48;
    zip.extend(end);
    fs::write(&path, zip).unwrap();
    let page = pages::read_raw_page(
        &EditionLocation {
            path: path.clone(),
            format: EditionFormat::Zip,
        },
        0,
        pages::PageRead::Full,
    )
    .unwrap();
    check_reveal(&page, &path);
    let result = copy_to(&page, temp.path(), &[]).unwrap();
    assert_eq!(
        result.path,
        paths::display_path(&canonical_temp(&temp).join("a.png"))
    );
    assert_eq!(fs::read(result.path).unwrap(), b"123456789");
    let result = info(page);
    assert_eq!(result.name, "dir/a.png");
    assert!(result.modified_at.is_some());
}

#[cfg(windows)]
#[test]
fn managed_page_copy_protects_all_owners_during_detach_and_backup() {
    use crate::{registry::Preset, state::AppState};
    use benzi_core::{
        config::{AppInfo, InstallMode},
        volumes::PlatformVolumeProbe,
    };
    use benzi_ipc::{AddRootArgs, EditionId, ErrorCode as Code, UiPreferences};
    use std::{
        sync::{Arc, Barrier},
        time::Instant,
    };

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let data = dir.join("data");
    let default_root = dir.join("configured");
    let current = dir.join("current");
    let other = dir.join("other");
    let target = dir.join("output");
    let alias = dir.join("alias");
    let book = current.join("book");
    for path in [&default_root, &other, &book, &target] {
        fs::create_dir_all(path).unwrap();
    }
    fs::write(book.join("page.png"), b"synthetic").unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .current_dir(dir)
        .args(["/d", "/c", "mklink", "/j", "alias", "other"])
        .output()
        .unwrap()
        .status
        .success());
    let start = || {
        AppState::open_for_window(
            AppInfo {
                install_mode: InstallMode::Portable,
                version: "test",
                data_dir: data.clone(),
                library: Some(default_root.clone()),
                library_readable: true,
            },
            |_| {},
            Arc::new(PlatformVolumeProbe),
            Instant::now(),
            |_| {},
            |_, _| {},
        )
    };
    let state = start();
    let catalog = state.catalog.as_ref().unwrap();
    let create = |name: &str| {
        catalog
            .create(
                catalog.revision().unwrap(),
                name.into(),
                Preset::Manga,
                "book".into(),
                None,
            )
            .unwrap()
    };
    let other_uid = create("A");
    let uid = create("B");
    drop(state);
    let add = |path: &Path| AddRootArgs {
        path: paths::display_path(path),
    };
    let state = start();
    state.service().unwrap().roots_add(add(&other)).unwrap();
    drop(state);
    let index = data.join("registry.json");
    let mut selection: serde_json::Value =
        serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    selection["lastUid"] = uid.clone().into();
    fs::write(index, serde_json::to_vec(&selection).unwrap()).unwrap();
    let state = start();
    assert!(state.info.library.is_none());
    let service = state.service().unwrap();
    assert_eq!(service.record.library_uid, uid);
    let root = service.roots_add(add(&current)).unwrap();
    service.db.write(move |tx| {
        tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'test','test',0,0)",[])?;
        tx.execute("INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
            VALUES(1,1,?1,'book','book','folder',0,0,1,0,0,0)",[root.id.0])?;
        Ok(())
    }).unwrap();
    let protected = || [&default_root, &current, &other].map(|p| snapshot(p));
    let before = protected();
    let args = |path: &Path| PageCopyArgs {
        edition_id: EditionId(1),
        page: 0,
        dir: paths::display_path(path),
    };
    let copy = |path: &Path| service.pages_copy_to(args(path));
    for path in [&current, &book, &other, &alias, &default_root] {
        assert_eq!(copy(path).unwrap_err().code, Code::TargetInLibrary);
    }
    let barrier = Barrier::new(4);
    let revision = service.catalog.revision().unwrap();
    std::thread::scope(|scope| {
        let blocked = scope.spawn(|| {
            barrier.wait();
            copy(&alias)
        });
        let allowed = scope.spawn(|| {
            barrier.wait();
            copy(&target)
        });
        let backup = scope.spawn(|| {
            barrier.wait();
            service.backup_create(UiPreferences { entries: vec![] })
        });
        barrier.wait();
        service.catalog.detach(revision, &other_uid, true).unwrap();
        assert_eq!(
            blocked.join().unwrap().unwrap_err().code,
            Code::TargetInLibrary
        );
        assert_eq!(
            fs::read(allowed.join().unwrap().unwrap().path).unwrap(),
            b"synthetic"
        );
        assert!(backup.join().unwrap().unwrap().bytes > 0);
    });
    for path in [&other, &alias, &default_root] {
        assert_eq!(copy(path).unwrap_err().code, Code::TargetInLibrary);
    }
    // 父目录本身不是内容根，仍可向它复制单个文件。
    assert_eq!(fs::read(copy(dir).unwrap().path).unwrap(), b"synthetic");
    assert_eq!(protected(), before);
    assert_eq!(fs::read(book.join("page.png")).unwrap(), b"synthetic");

    // 构造不在线的其他库。原库仍可读，但目标归属无法核实时不能写。
    let offline = create_unmounted_library(&service, &data);
    let prior = snapshot(&target);
    assert_eq!(copy(&target).unwrap_err().code, Code::LibraryOffline);
    assert_eq!(snapshot(&target), prior);
    service
        .catalog
        .detach(service.catalog.revision().unwrap(), &offline, true)
        .unwrap();
    assert_eq!(copy(&target).unwrap_err().code, Code::LibraryOffline);
    assert_eq!(snapshot(&target), prior);
    assert_eq!(protected(), before);
}

#[cfg(windows)]
fn create_unmounted_library(service: &Service, data: &Path) -> String {
    let uid = service
        .catalog
        .create(
            service.catalog.revision().unwrap(),
            "offline".into(),
            crate::registry::Preset::Manga,
            "book".into(),
            None,
        )
        .unwrap();
    let dir = data.join("libraries").join(&uid);
    let db = benzi_core::db::LibraryDb::open(&dir).unwrap();
    let mounted = service.probe.mounted_volumes().unwrap();
    let serial = (1u32..)
        .find(|n| mounted.volumes.iter().all(|v| v.serial != *n))
        .unwrap();
    db.write(move |tx|{
        tx.execute("INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,?1,0)",[serial])?;
        tx.execute("INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'offline','offline',0)",[])?;
        Ok(())
    }).unwrap();
    paths::write_roots_file(
        &dir,
        &[paths::RegisteredRoot {
            path: data.parent().unwrap().join("offline"),
            volume_serial: serial,
            rel_path: "offline".into(),
        }],
    )
    .unwrap();
    uid
}
