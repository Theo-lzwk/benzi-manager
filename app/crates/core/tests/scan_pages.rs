mod scan_support;
use benzi_core::{
    error::ErrorCode,
    fingerprint::{folder_fp, zip_fp},
    pages::{list_folder_pages, natural_cmp, zip_index},
};
use std::{
    fs,
    io::{Seek, SeekFrom, Write},
};
use tempfile::tempdir;

#[test]
fn natural_order_and_folder_known_answer() {
    let temp = tempdir().unwrap();
    let dir = temp.path().join("示例");
    fs::create_dir(&dir).unwrap();
    for (n, b) in [
        ("10.JPG", "xyz"),
        ("2.png", "12"),
        ("1.gif", "A"),
        (".hidden.jpg", "ignored"),
    ] {
        fs::write(dir.join(n), b).unwrap();
    }
    assert_eq!(
        list_folder_pages(&dir)
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect::<Vec<_>>(),
        ["1.gif", "2.png", "10.JPG"]
    );
    assert!(natural_cmp("page2", "PAGE10").is_lt());
    assert!(natural_cmp("page２", "page10").is_lt());
    assert!(natural_cmp("Page2", "page２").is_lt());
    assert!(natural_cmp("x99999999999999999999999", "x100000000000000000000000").is_lt());
    let fp = folder_fp(&dir).unwrap();
    assert_eq!(
        format!("{:032x}", u128::from_be_bytes(fp)),
        "d246fd560ede30cbd31c943c3fae430a"
    );
    let moved = temp.path().join("新版");
    fs::rename(&dir, &moved).unwrap();
    assert_eq!(folder_fp(&moved).unwrap(), fp);
    fs::write(moved.join("1.gif"), "B").unwrap();
    assert_ne!(folder_fp(&moved).unwrap(), fp);
    fs::write(moved.join("1.gif"), "A").unwrap();
    fs::write(moved.join("10.JPG"), "longer").unwrap();
    assert_ne!(folder_fp(&moved).unwrap(), fp);
}

#[test]
fn central_index_zip64_cp932_and_known_answer() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("样本.cbz");
    let entries: &[(&[u8], &[u8])] = &[
        (b"nested/Page10.jpg", b"A"),
        (b"nested/page2.png", b"B"),
        (b".x/1.jpg", b"x"),
        (b"__MACOSX/2.jpg", b"x"),
        (b"\x82\xa0.jpg", b"C"),
        (b"sub/", b""),
    ];
    for wide in [false, true] {
        let data = scan_support::archive(entries, wide);
        fs::write(&path, &data).unwrap();
        let idx = zip_index(&path).unwrap();
        assert_eq!(
            idx.pages
                .iter()
                .map(|&i| idx.entries[i].name.as_str())
                .collect::<Vec<_>>(),
            ["nested/page2.png", "nested/Page10.jpg", "あ.jpg"]
        );
        assert_eq!(idx.entries[0].compressed_size, 1);
        assert_eq!(idx.entries[0].size, 1);
        assert_eq!(idx.entries[0].local_header_offset, 0);
        assert_eq!(idx.entries[0].crc32, 0xd3d99e8b);
        assert_eq!(
            idx.central_bytes,
            data[idx.central_range.start as usize..idx.central_range.end as usize]
        );
        if !wide {
            assert_eq!(
                format!("{:032x}", u128::from_be_bytes(zip_fp(&path).unwrap())),
                "ecd2ce2952276f19b591315c6ff85ba5"
            );
        }
        let mut commented = data;
        let len = commented.len();
        commented[len - 2..].copy_from_slice(&5u16.to_le_bytes());
        commented.extend(b"hello");
        fs::write(&path, commented).unwrap();
        assert_eq!(zip_index(&path).unwrap().pages.len(), 3);
    }
}
#[test]
fn corrupt_bounds() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("bad.zip");
    for field in [0, 12, 16] {
        let mut data = scan_support::archive(&[(b"p.jpg", b"A")], false);
        let end = data.len() - 22;
        if field == 0 {
            data.truncate(end + 3);
        } else {
            data[end + field..end + field + 4].copy_from_slice(&((64u32 << 20) + 1).to_le_bytes());
        }
        fs::write(&path, data).unwrap();
        assert_eq!(zip_index(&path).unwrap_err().code(), ErrorCode::CorruptFile);
    }
}

#[test]
fn central_directory_size_cap_is_independent_of_file_bounds() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("oversized.zip");
    let data = scan_support::archive(&[(b"p.jpg", b"A")], false);
    fs::write(&path, &data).unwrap();
    let index = zip_index(&path).unwrap();
    let mut entry = index.central_bytes;
    let comment = u16::MAX;
    entry[32..34].copy_from_slice(&comment.to_le_bytes());
    let count = 1024u16;
    let size = u32::from(count) * (entry.len() as u32 + u32::from(comment));
    assert!(size > 64 * 1024 * 1024);

    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(index.central_range.start))
        .unwrap();
    for _ in 0..count {
        file.write_all(&entry).unwrap();
        file.seek(SeekFrom::Current(i64::from(comment))).unwrap();
    }
    let mut eocd = data[data.len() - 22..].to_vec();
    eocd[8..10].copy_from_slice(&count.to_le_bytes());
    eocd[10..12].copy_from_slice(&count.to_le_bytes());
    eocd[12..16].copy_from_slice(&size.to_le_bytes());
    file.write_all(&eocd).unwrap();
    drop(file);

    assert_eq!(zip_index(&path).unwrap_err().code(), ErrorCode::CorruptFile);
}
