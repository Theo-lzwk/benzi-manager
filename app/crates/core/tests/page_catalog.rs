use benzi_core::{
    db::repo::{editions::EditionFormat, VolumeId},
    pages::{read_raw_page_cached, CatalogCache, EditionSource, PageRead},
};
use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

fn archive(path: &Path, count: u32, extra: bool) {
    let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
    for i in (0..count).rev() {
        zip.start_file(format!("{i}.png"), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&[i as u8; 64]).unwrap();
    }
    if extra {
        zip.start_file("0a.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&[255; 64]).unwrap();
    }
    zip.finish().unwrap();
}

fn exercise(count: u32, format: EditionFormat) {
    let dir = tempfile::tempdir().unwrap();
    let source = EditionSource {
        volume_id: VolumeId(1),
        root_rel_path: String::new(),
        edition_rel_path: "sample".into(),
        format,
    };
    let path = dir.path().join("sample");
    if format == EditionFormat::Folder {
        fs::create_dir(&path).unwrap();
        for i in (0..count).rev() {
            fs::write(path.join(format!("{i}.png")), [i as u8; 64]).unwrap();
        }
    } else {
        archive(&path, count, false)
    }
    let cache = CatalogCache::default();
    let read = |i, mode, cache: &CatalogCache| {
        let location = source.resolve(dir.path()).unwrap();
        read_raw_page_cached(&location, i, mode, cache).unwrap()
    };
    // 常规回归只重复解析 50 页，基准运行可将无缓存对照扩展到全书。
    let baseline_pages = if std::env::var_os("BENZI_FULL_CATALOG_BENCH").is_some() {
        count
    } else {
        50
    };
    let mut baseline = 0;
    for i in 0..count {
        if i < baseline_pages {
            let cold = CatalogCache::default();
            assert_eq!(read(i, PageRead::Header, &cold).bytes, [i as u8; 32]);
            baseline += cold.parse_count();
        }
        assert_eq!(read(i, PageRead::Header, &cache).bytes, [i as u8; 32]);
        if i < 50 {
            assert_eq!(read(i, PageRead::Full, &cache).bytes, [i as u8; 64]);
            assert!(read(i, PageRead::Location, &cache).bytes.is_empty());
        }
    }
    assert_eq!(baseline, baseline_pages as usize);
    assert_eq!(cache.parse_count(), 1);
    println!(
        "catalog {format:?} {count} cold={baseline} cached={}",
        cache.parse_count()
    );
    if format == EditionFormat::Folder {
        let before = path.metadata().unwrap().modified().unwrap();
        fs::write(path.join("0a.png"), [255; 64]).unwrap();
        for i in 0..100 {
            if path.metadata().unwrap().modified().unwrap() != before {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            fs::write(path.join(format!("tick{i}")), []).unwrap();
        }
    } else {
        archive(&path, count, true)
    }
    assert_eq!(read(1, PageRead::Full, &cache).bytes, [255; 64]);
    assert_eq!(cache.parse_count(), 2);
}

#[test]
fn reuse_and_invalidate() {
    for n in [360, 1500] {
        for format in [EditionFormat::Folder, EditionFormat::Cbz] {
            exercise(n, format)
        }
    }
}

#[test]
fn catalog_lru_and_mount_change() {
    let dir = tempfile::tempdir().unwrap();
    let cache = CatalogCache::default();
    let read = |i| {
        let path = dir.path().join(format!("{i}"));
        if !path.exists() {
            fs::create_dir(&path).unwrap();
            fs::write(path.join("1.png"), [1]).unwrap();
        }
        let loc = benzi_core::pages::EditionLocation {
            path,
            format: EditionFormat::Folder,
        };
        read_raw_page_cached(&loc, 0, PageRead::Location, &cache).unwrap();
    };
    for i in 0..64 {
        read(i)
    }
    read(0);
    read(64);
    read(0);
    assert_eq!(cache.parse_count(), 65);
    read(1);
    assert_eq!(cache.parse_count(), 66);
    cache.clear();
    read(1);
    assert_eq!(cache.parse_count(), 67);
}
