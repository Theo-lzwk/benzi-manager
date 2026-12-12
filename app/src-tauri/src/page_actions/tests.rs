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
        let meta = item.metadata().unwrap();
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
