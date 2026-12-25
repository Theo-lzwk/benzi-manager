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
fn descriptor_boundaries_and_conflicting_headers() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("test.zip");
    let original = scan_support::archive(&[(b"p.jpg", b"data")], false);
    let at = 39;
    for signed in [true, false] {
        let mut data = original.clone();
        data[6] = 8;
        data[at + 8] = 8;
        let mut descriptor = Vec::new();
        if signed {
            descriptor.extend(b"PK\x07\x08");
        }
        descriptor.extend(&data[14..26]);
        data[14..26].fill(0);
        let end = data.len() - 22;
        data[end + 16..end + 20].copy_from_slice(&((at + descriptor.len()) as u32).to_le_bytes());
        data.splice(at..at, descriptor);
        fs::write(&path, &data).unwrap();
        assert_eq!(zip_index(&path).unwrap().pages, [0]);
        data[at + 5] ^= 1;
        fs::write(&path, &data).unwrap();
        assert!(zip_index(&path).is_err());
    }
    for field in [0, 6, 8, 14, 18, 22, 30, at + 8, at + 42] {
        let mut data = original.clone();
        data[field] ^= 1;
        fs::write(&path, &data).unwrap();
        assert!(zip_index(&path).is_err(), "{field}");
    }
}

#[test]
fn empty_archive_with_corrupt_payload_is_not_safe_to_clean() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("notes.zip");
    let mut data = scan_support::archive(&[(b"notes.txt", b"text")], false);
    data[30 + b"notes.txt".len()] ^= 1;
    fs::write(&path, data).unwrap();
    assert!(zip_index(&path).is_err());
}

#[test]
fn overwritten_archive_with_shared_prefix_does_not_mix_old_pages() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("shared-prefix.cbz");
    let large = [0; 80_000];
    let entries: &[(&[u8], &[u8])] = &[
        (b"1.jpg", b"a"),
        (b"2.jpg", b"b"),
        (b"3.jpg", b"c"),
        (b"4.jpg", b"d"),
        (b"5.jpg", &large),
        (b"6.jpg", b"f"),
    ];
    for wide in [false, true] {
        let mut data = scan_support::archive(entries, wide);
        let small = scan_support::archive(&entries[..4], wide);
        let old_fp = {
            fs::write(&path, &data).unwrap();
            zip_fp(&path).unwrap()
        };
        data[..small.len()].copy_from_slice(&small);
        fs::write(&path, &data).unwrap();
        let index = zip_index(&path).unwrap();
        assert!(index.recovered);
        assert_eq!(index.pages, [0, 1, 2, 3]);
        assert_ne!(zip_fp(&path).unwrap(), old_fp);
        assert_eq!(fs::read(&path).unwrap(), data);
    }
}

#[test]
fn empty_archive_requires_deflate_stream_end() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("notes.zip");
    let name = b"notes.txt";
    let contents = b"text";
    // 一个没有压缩的 Deflate 数据块，BFINAL 为 0 时后续块仍是必需的。
    let mut compressed = vec![0, 4, 0, 251, 255];
    compressed.extend(contents);
    let mut data = scan_support::archive(&[(name, &compressed)], false);
    let data_offset = 30 + name.len();
    let central = data_offset + compressed.len();
    let crc = crc32fast::hash(contents).to_le_bytes();
    let size = (contents.len() as u32).to_le_bytes();
    data[8..10].copy_from_slice(&8u16.to_le_bytes());
    data[14..18].copy_from_slice(&crc);
    data[22..26].copy_from_slice(&size);
    data[central + 10..central + 12].copy_from_slice(&8u16.to_le_bytes());
    data[central + 16..central + 20].copy_from_slice(&crc);
    data[central + 24..central + 28].copy_from_slice(&size);

    data[data_offset] = 1;
    fs::write(&path, &data).unwrap();
    assert!(zip_index(&path).unwrap().pages.is_empty());
    data[data_offset] = 0;
    fs::write(&path, &data).unwrap();
    assert_eq!(zip_index(&path).unwrap_err().code(), ErrorCode::CorruptFile);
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
