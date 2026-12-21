use benzi_core::{
    ads,
    db::{
        repo::{
            editions, jobs,
            roots::{self, BusType, NewRoot, VolumeInfo},
            EditionId, RootId,
        },
        LibraryDb, ThumbsDb,
    },
    jobs::{JobKind, JobTarget},
    pages::EditionLocation,
    scan::{run_scan, ScanMode, ScanRequest},
    thumbs::page_hash,
};
use image::ImageEncoder;
use std::{fs, path::Path, sync::atomic::AtomicBool, time::Instant};

fn insert_root(db: &LibraryDb) -> RootId {
    db.write(|tx| {
        let volume_id = roots::upsert_volume(
            tx,
            &VolumeInfo {
                serial: 1,
                guid_path: None,
                label: None,
                fs_name: None,
                bus_type: BusType::Unknown,
                seek_penalty: None,
                last_mount: None,
                last_seen_at: 0,
            },
        )?;
        roots::insert(
            tx,
            &NewRoot {
                volume_id,
                rel_path: String::new(),
                display_name: "合成库".into(),
                enabled: true,
                added_at: 0,
            },
        )
    })
    .unwrap()
}

fn scan_library(db: &LibraryDb, root_id: RootId, library: &Path) {
    scan_mode(db, root_id, library, ScanMode::Full);
}

fn scan_mode(db: &LibraryDb, root_id: RootId, library: &Path, mode: ScanMode) {
    run_scan(
        db,
        &ScanRequest {
            root_id,
            root_path: library.to_owned(),
            mode,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
}

fn picture(reverse: bool, bright: u8, jpeg: bool) -> Vec<u8> {
    let mut pixels = Vec::new();
    for _ in 0..64 {
        for x in 0..72 {
            let level = if reverse { x } else { 71 - x };
            pixels.extend([level * 3 + bright; 3]);
        }
    }
    let mut bytes = Vec::new();
    if jpeg {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
            .write_image(&pixels, 72, 64, image::ColorType::Rgb8)
            .unwrap();
    } else {
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(&pixels, 72, 64, image::ColorType::Rgb8)
            .unwrap();
    }
    bytes
}

fn check(db: &LibraryDb, cache: &ThumbsDb, root: &Path, id: EditionId) -> Vec<u32> {
    let e = db.read(|conn| editions::get(conn, id)).unwrap().unwrap();
    let loc = EditionLocation {
        path: root.join(&e.location.rel_path),
        format: e.format,
    };
    ads::check(db, cache, e, &loc, None).unwrap()
}

#[test]
fn edges_veto_revision_and_portable_signatures() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    let original = picture(false, 0, false);
    let other = picture(true, 0, false);
    for page in 0..12 {
        let bytes = match page {
            1 => picture(false, 18, false),
            2 => picture(false, 5, true),
            3..=7 | 10 => other.clone(),
            _ => original.clone(),
        };
        fs::write(
            folder.join(format!(
                "{page:02}.{}",
                if page == 2 { "jpg" } else { "png" }
            )),
            bytes,
        )
        .unwrap();
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let id = db
        .read(|conn| {
            Ok(conn.query_row("SELECT id FROM editions", [], |r| r.get::<_, EditionId>(0))?)
        })
        .unwrap();
    let hash = page_hash(&original).unwrap();
    db.write(move |tx| {
        assert!(ads::enabled(tx)?);
        ads::enable(tx, false)?;
        assert!(!ads::enabled(tx)?);
        ads::enable(tx, true)?;
        tx.execute_batch(
            "INSERT INTO tags(id,namespace,name,name_norm,created_at)
        VALUES(90,'group','Demo','demo',1);
        INSERT INTO work_tags(work_id,tag_id,source,created_at)
        SELECT work_id,90,'manual',1 FROM editions;",
        )?;
        assert_eq!(
            ads::mark(
                tx,
                id,
                0,
                hash,
                "00.png",
                &ads::page_content_hash(&original)
            )?,
            [0]
        );
        Ok(())
    })
    .unwrap();
    let sig = db.read(ads::signatures).unwrap().remove(0);
    assert_eq!(sig.group.as_deref(), Some("Demo"));
    assert_eq!(sig.sample, Some(id));
    assert_eq!(check(&db, &cache, &root, id), [0, 1, 2, 8, 9, 10, 11]);
    assert_eq!(db.read(ads::signatures).unwrap()[0].hits, 5);
    let cached = || {
        cache
            .read(|conn| {
                Ok(
                    conn.query_row("SELECT count(*),max(rev) FROM page_hashes", [], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })?,
                )
            })
            .unwrap()
    };
    let (count, old) = cached();
    assert_eq!(count, 12);
    db.write(move |tx| ads::unmark(tx, id, 1)).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 8, 9, 10, 11]);
    fs::write(folder.join("08.png"), other)?;
    // 未重扫时修订号仍相同，但旧识别结果不能用新图的字节重新签发。
    db.write(|tx| {
        tx.execute("UPDATE editions SET ad_rev=NULL", [])?;
        Ok(())
    })?;
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 10, 11]);
    db.write(|tx| {
        tx.execute(
            "UPDATE editions SET mtime_ns=mtime_ns+1,fp=NULL,fp_algo=NULL",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 10, 11]);
    assert_ne!(old, cached().1);
    assert!(db
        .read(|conn| ads::reasons(conn, id))
        .unwrap()
        .contains(&(10, "run".into())));
    let json = db.read(ads::export).unwrap();
    db.write(move |tx| ads::delete(tx, sig.id)).unwrap();
    assert_eq!(
        db.read(|conn| ads::pages(conn, id)).unwrap(),
        [0, 2, 9, 10, 11]
    );
    assert_eq!(check(&db, &cache, &root, id), [0]);
    let copy = json.clone();
    db.write(move |tx| {
        tx.execute("DELETE FROM tags WHERE id=90", [])?;
        tx.execute(
            "INSERT INTO tags(id,namespace,name,name_norm,created_at)
         VALUES(91,'group','Demo','demo',1)",
            [],
        )?;
        ads::import(tx, &copy)?;
        ads::import(tx, &copy)
    })
    .unwrap();
    assert_eq!(db.read(ads::export).unwrap(), json);
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 10, 11]);
    db.write(move |tx| ads::unmark(tx, id, 0)).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 10, 11]);
    Ok(())
}

#[test]
fn distance_boundary_group_priority_and_unknown_group() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    let image = picture(true, 0, false);
    assert_eq!(page_hash(&image).unwrap(), 0);
    fs::write(folder.join("00.png"), image).unwrap();
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let id = db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO tags(id,namespace,name,name_norm,created_at)
             VALUES(90,'group','Demo','demo',1),(91,'group','Other','other',1);
             INSERT INTO work_tags(work_id,tag_id,source,created_at)
             SELECT work_id,90,'manual',1 FROM editions;",
            )?;
            ads::import(
                tx,
                r#"{"version":1,"signatures":[
           {"hash":0,"group":"Other"},{"hash":31,"group":"DEMO"},{"hash":63,"group":"Unknown"}
        ]}"#,
            )?;
            Ok(tx.query_row("SELECT id FROM editions", [], |r| r.get::<_, EditionId>(0))?)
        })
        .unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0]);
    let entries = db.read(ads::signatures).unwrap();
    assert_eq!(entries[1].hits, 1);
    assert_eq!(entries[2].group, None);
    let same = entries[1].id;
    let other = entries[0].id;
    db.write(move |tx| ads::delete(tx, same)).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0]);
    assert_eq!(db.read(ads::signatures).unwrap()[0].hits, 1);
    db.write(move |tx| ads::delete(tx, other)).unwrap();
    assert!(check(&db, &cache, &root, id).is_empty());
}

#[test]
fn cancel_full_scan() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    for i in 0..3 {
        let folder = root.join(i.to_string());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("00.png"), picture(false, 0, false)).unwrap();
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    db.write(|tx| {
        let tasks = ads::jobs(tx)?;
        assert_eq!(tasks.len(), 3);
        for task in tasks {
            assert_eq!(task.kind, JobKind::AdCheck);
            assert_eq!(task.priority, 3);
            jobs::enqueue(tx, &task, 1)?;
        }
        tx.execute(
            "UPDATE jobs SET state='running'
            WHERE id=(SELECT min(id) FROM jobs WHERE kind='ad_check')",
            [],
        )?;
        let summary = jobs::summary(tx, true)?;
        let phase = summary
            .phases
            .iter()
            .find(|p| p.phase == jobs::JobPhase::AdCheck)
            .unwrap();
        assert!(summary.paused);
        assert_eq!((phase.queued, phase.running), (2, 1));
        let running = ads::cancel(tx)?;
        assert_eq!(running.len(), 1);
        assert_eq!(
            tx.query_row(
                "SELECT count(*) FROM jobs
             WHERE kind='ad_check' AND state='cancelled'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            2
        );
        jobs::recover_cancellations(tx, 2)?;
        assert_eq!(
            tx.query_row(
                "SELECT count(*) FROM jobs
             WHERE kind='ad_check' AND state='cancelled'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            3
        );
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "合成 2500 本，各 13 页，五轮热文件缓存、冷哈希缓存"]
fn benchmark_2500() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let bytes = picture(false, 0, false);
    let qr = qr_png("ad", 2, false, true);
    for i in 0..2500 {
        let folder = root.join(i.to_string());
        fs::create_dir_all(&folder).unwrap();
        for p in 0..13 {
            fs::write(
                folder.join(format!("{p:02}.png")),
                if p >= 13 - i % 4 { &qr } else { &bytes },
            )
            .unwrap();
        }
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let ids = db
        .read(ads::jobs)
        .unwrap()
        .into_iter()
        .map(|job| match job.target {
            Some(JobTarget::Edition(id)) => id,
            _ => panic!(),
        })
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2500);
    for _ in 0..5 {
        db.write(|tx| {
            tx.execute("UPDATE editions SET ad_rev=NULL", [])?;
            Ok(())
        })
        .unwrap();
        cache
            .write(|tx| {
                tx.execute("DELETE FROM page_hashes", [])?;
                Ok(())
            })
            .unwrap();
        let start = Instant::now();
        let hits: usize = ids
            .iter()
            .map(|&id| check(&db, &cache, &root, id).len())
            .sum();
        assert_eq!(hits, 3750);
        println!("elapsed_ms={}", start.elapsed().as_millis());
    }
}

fn qr_png(text: &str, scale: usize, inverse: bool, color: bool) -> Vec<u8> {
    let code = qrcode::QrCode::new(text).unwrap();
    let side = (code.width() + 8) * scale;
    let img = image::RgbImage::from_fn(side as u32, side as u32, |x, y| {
        let (x, y) = (x as usize / scale, y as usize / scale);
        let inside = |x| (4..code.width() + 4).contains(&x);
        let black = inside(x) && inside(y) && code[(x - 4, y - 4)] == qrcode::Color::Dark;
        let v = if black ^ inverse { 0 } else { 255 };
        image::Rgb([v, v, if color { v ^ 15 } else { v }])
    });
    let mut buf = Vec::new();
    image::codecs::png::PngEncoder::new(&mut buf)
        .write_image(&img, img.width(), img.height(), image::ColorType::Rgb8)
        .unwrap();
    buf
}

fn ids(db: &LibraryDb) -> Vec<EditionId> {
    db.read(|conn| {
        let mut stmt = conn.prepare("SELECT id FROM editions ORDER BY rel_path")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
    .unwrap()
}

#[test]
fn qr_modes_and_filename_exceptions() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let normal = picture(false, 0, false);
    let ad = qr_png("text", 4, false, true);
    let cases = [
        (
            qr_png("https://author.fanbox.cc/post", 4, false, true),
            false,
        ),
        (qr_png("https://x.com.evil.test", 4, false, true), true),
        (ad.clone(), true),
        (qr_png("inverse", 4, true, true), true),
        (qr_png("gray", 4, false, false), false),
        (qr_png("large", 60, false, true), true),
        (normal.clone(), true),
        (normal.clone(), false),
    ];
    for (n, (bytes, _)) in cases.iter().enumerate() {
        let folder = root.join(n.to_string());
        fs::create_dir_all(&folder).unwrap();
        for p in 0..4 {
            let prefix = if n == 7 {
                "z"
            } else if n == 6 && p == 3 {
                "Z"
            } else {
                ""
            };
            fs::write(
                folder.join(format!("{prefix}{p}.png")),
                match p {
                    0 => &ad,
                    3 => bytes,
                    _ => &normal,
                },
            )
            .unwrap();
        }
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let books = ids(&db);
    assert_eq!(books.len(), cases.len());
    assert!(db.read(ads::qr_enabled).unwrap());
    for (&id, (_, hit)) in books.iter().zip(cases) {
        assert_eq!(
            check(&db, &cache, &root, id),
            if hit { vec![3] } else { vec![] },
            "{id:?}"
        );
    }
    db.write(|tx| ads::enable_qr(tx, false)).unwrap();
    assert!(check(&db, &cache, &root, books[2]).is_empty());
    assert_eq!(check(&db, &cache, &root, books[6]), [3]);
    db.write(|tx| ads::enable_qr(tx, true)).unwrap();
    let id = books[2];
    assert_eq!(check(&db, &cache, &root, id), [3]);
    fs::write(root.join("2/3.png"), normal)?;
    assert_eq!(check(&db, &cache, &root, id), [3]);
    db.write(move |tx| {
        tx.execute("UPDATE editions SET mtime_ns=mtime_ns+1 WHERE id=?1", [id])?;
        Ok(())
    })
    .unwrap();
    assert!(check(&db, &cache, &root, id).is_empty());
    Ok(())
}

#[test]
fn remove_ads_commits_only_recycled_pages() {
    use benzi_core::ad_removal::{execute, preview};
    struct FailAt(usize);
    impl benzi_platform::recycle::Recycle for FailAt {
        fn recycle(&self, path: &Path) -> std::io::Result<()> {
            if path.ends_with(format!("{}.png", self.0)) {
                return Err(std::io::Error::other("模拟回收失败"));
            }
            fs::rename(
                path,
                path.parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join(path.file_name().unwrap()),
            )
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    for n in 1..=4 {
        fs::write(folder.join(format!("{n}.png")), [n]).unwrap();
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let id = ids(&db)[0];
    db.write(move |tx| {
        ads::mark(tx, id, 0, 42, "1.png", &ads::page_content_hash(&[1]))?;
        ads::mark(tx, id, 1, 42, "2.png", &ads::page_content_hash(&[2]))?;
        editions::set_progress(
            tx,
            editions::Progress {
                edition_id: id,
                page: 2,
                page_count: 4,
                updated_at: 42,
            },
        )
    })
    .unwrap();
    let plan = db.read(|c| preview(c, id, |_| Some(root.clone()))).unwrap();
    let edition = || db.read(|c| editions::get(c, id)).unwrap().unwrap();
    let before = edition();
    let run = |n| {
        let mount = root.clone();
        let p = plan.clone();
        db.write(move |tx| execute(tx, p, |_| Some(mount), &FailAt(n)))
    };
    assert!(run(1).is_err());
    assert_eq!(edition().file.page_count, 4);
    assert_eq!(db.read(|c| ads::pages(c, id)).unwrap().len(), 2);

    // 只改一张中间页，保留大小和目录时间，不会改变扫描的抽样指纹。
    let changed = folder.join("2.png");
    let original_time = fs::metadata(&changed).unwrap().modified().unwrap();
    let change = |byte, modified| {
        fs::write(&changed, [byte]).unwrap();
        fs::File::options()
            .write(true)
            .open(&changed)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    change(9u8, original_time + std::time::Duration::from_secs(10));
    assert_eq!(
        benzi_core::fingerprint::folder_fp(&folder).unwrap(),
        before.fingerprint.unwrap().bytes
    );
    assert_eq!(
        run(0).unwrap_err().code(),
        benzi_core::error::ErrorCode::Conflict
    );
    assert_eq!(fs::read(&changed).unwrap(), [9]);
    assert!(!root.join("1.png").exists());
    change(2, original_time);

    assert!(run(2).unwrap().result().unwrap_err().contains("1 / 2"));
    assert_eq!(fs::read(root.join("1.png")).unwrap(), [1]);
    assert_eq!(edition().file.page_count, 3);
    assert_eq!(edition().file.size_bytes, 3);
    assert_ne!(
        edition().fingerprint.unwrap().bytes,
        before.fingerprint.unwrap().bytes
    );
    let progress = db.read(|c| editions::get_progress(c, id)).unwrap().unwrap();
    assert_eq!((progress.page, progress.page_count), (1, 3));
    assert!(db.read(|c| ads::pages(c, id)).unwrap().is_empty());
    assert!(run(0).is_err());
    for n in 2..=4 {
        assert_eq!(fs::read(folder.join(format!("{n}.png"))).unwrap(), [n]);
    }
}

#[test]
fn changed_page_during_folder_removal_is_not_recycled() -> Result<(), Box<dyn std::error::Error>> {
    use benzi_core::ad_removal::{execute, preview};
    struct MutatingBin(std::path::PathBuf);
    impl benzi_platform::recycle::Recycle for MutatingBin {
        fn recycle(&self, path: &Path) -> std::io::Result<()> {
            let name = path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?;
            fs::rename(path, self.0.join(name))?;
            if name == "1.png" {
                let next = path.with_file_name("2.png");
                let modified = next.metadata()?.modified()?;
                fs::write(&next, [9])?;
                fs::File::options()
                    .write(true)
                    .open(next)?
                    .set_modified(modified)?;
            }
            Ok(())
        }
    }
    let temp = tempfile::tempdir()?;
    let root = temp
        .path()
        .join("合成テスト".repeat(25))
        .join("資料テスト".repeat(25));
    let folder = root.join("合成目录");
    let bin = temp.path().join("recycled");
    fs::create_dir_all(&folder)?;
    fs::create_dir(&bin)?;
    for n in 1..=3_u8 {
        fs::write(folder.join(format!("{n}.png")), [n])?;
    }
    let db = LibraryDb::open(temp.path().join("db"))?;
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let id = ids(&db)[0];
    db.write(move |tx| {
        ads::mark(tx, id, 0, 42, "1.png", &ads::page_content_hash(&[1]))?;
        ads::mark(tx, id, 1, 42, "2.png", &ads::page_content_hash(&[2]))?;
        Ok(())
    })?;
    let plan = db.read(|c| preview(c, id, |_| Some(root.clone())))?;
    let trash = MutatingBin(bin.clone());
    let result = db.write(move |tx| execute(tx, plan, |_| Some(root), &trash))?;
    assert!(result.result().unwrap_err().contains("1 / 2"));
    assert_eq!(fs::read(bin.join("1.png"))?, [1]);
    assert!(!bin.join("2.png").exists());
    assert_eq!(fs::read(folder.join("2.png"))?, [9]);
    db.read(|c| {
        let edition = editions::get(c, id)?.ok_or(benzi_core::error::DbError::NotFound)?;
        assert_eq!(edition.file.page_count, 2);
        assert!(ads::pages(c, id)?.is_empty());
        Ok(())
    })?;
    Ok(())
}

#[test]
fn remove_ads_checks_archive_and_folder() {
    use benzi_core::{
        ad_removal::{execute, preview},
        error::ErrorCode,
        pages::zip_index,
    };
    use std::{io::Write, path::PathBuf};
    struct Bin(PathBuf);
    impl benzi_platform::recycle::Recycle for Bin {
        fn recycle(&self, path: &Path) -> std::io::Result<()> {
            fs::rename(path, self.0.join(path.file_name().unwrap()))
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("合成目录");
    let bin = temp.path().join("bin");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir(&bin).unwrap();
    let archive = root.join("archive.cbz");
    let tmp = root.join("archive.cbz.benzi-tmp");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    for name in ["10.png", "1.png", "2.png", "notes.txt"] {
        fs::write(folder.join(name), name).unwrap();
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        if name == "10.png" {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
            encoder.write_all(name.as_bytes()).unwrap();
            zip.write_all(&encoder.finish().unwrap()).unwrap();
        } else {
            zip.write_all(name.as_bytes()).unwrap();
        }
    }
    drop(zip.finish().unwrap());
    // zip 未启用压缩特性，按真实 Deflate 条目写回首项方法、原始长度和 CRC。
    let mut before = fs::read(&archive).unwrap();
    let central = zip_index(&archive).unwrap().central_range.start as usize;
    let crc = crc32fast::hash(b"10.png").to_le_bytes();
    for offset in [0, central + 2] {
        before[offset + 8..offset + 10].copy_from_slice(&8u16.to_le_bytes());
        before[offset + 14..offset + 18].copy_from_slice(&crc);
        before[offset + 22..offset + 26].copy_from_slice(&6u32.to_le_bytes());
    }
    fs::write(&archive, &before).unwrap();
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let books = ids(&db);
    assert_eq!(books.len(), 2);
    for id in books {
        db.write(move |tx| {
            ads::mark(tx, id, 1, 42, "2.png", &ads::page_content_hash(b"2.png"))?;
            editions::set_progress(
                tx,
                editions::Progress {
                    edition_id: id,
                    page: 2,
                    page_count: 3,
                    updated_at: 42,
                },
            )
        })
        .unwrap();
        let plan = db.read(|c| preview(c, id, |_| Some(root.clone()))).unwrap();
        let run = |p, failed: bool| {
            let mount = root.clone();
            let output = if failed {
                temp.path().join("missing")
            } else {
                bin.clone()
            };
            db.write(move |tx| execute(tx, p, |_| Some(mount), &Bin(output)))
        };
        let mut stale = plan.clone();
        stale.pages = vec![0];
        assert!(run(stale, false).is_err());
        if !plan.folder {
            let offline = plan.clone();
            let recycle = Bin(bin.clone());
            let err = db
                .write(move |tx| execute(tx, offline, |_| None, &recycle))
                .unwrap_err();
            assert_eq!(err.code(), ErrorCode::RootOffline);
            assert_eq!(fs::read(&archive).unwrap(), before);
            assert!(!tmp.exists());
            assert!(run(plan.clone(), true).is_err());
            assert!(!tmp.exists());
            assert_eq!(fs::read(&archive).unwrap(), before);
            fs::write(&tmp, b"existing").unwrap();
            assert!(run(plan.clone(), false).is_err());
            assert_eq!(fs::read(&tmp).unwrap(), b"existing");
            fs::rename(&tmp, temp.path().join("prior")).unwrap();
            assert_eq!(fs::read(&archive).unwrap(), before);
            // 不支持的扩展名、版本内容变化时均在回收前停止。
            let other = root.join("archive.rar");
            fs::rename(&archive, &other).unwrap();
            db.write(move |tx| {
                tx.execute(
                    "UPDATE editions SET rel_path='archive.rar' WHERE id=?1",
                    [id],
                )?;
                Ok(())
            })
            .unwrap();
            assert_eq!(
                run(plan.clone(), false).unwrap_err().code(),
                ErrorCode::InvalidArgument
            );
            assert_eq!(fs::read(&other).unwrap(), before);
            assert!(!root.join("archive.rar.benzi-tmp").exists());
            fs::rename(&other, &archive).unwrap();
            db.write(move |tx| {
                tx.execute(
                    "UPDATE editions SET rel_path='archive.cbz' WHERE id=?1",
                    [id],
                )?;
                Ok(())
            })
            .unwrap();
            let mut changed = before.clone();
            let scanned_mtime = fs::metadata(&archive).unwrap().modified().unwrap();
            let comment_len = changed.len() - 2;
            changed[comment_len..].copy_from_slice(&1u16.to_le_bytes());
            changed.push(b'x');
            fs::write(&archive, &changed).unwrap();
            assert_eq!(
                run(plan.clone(), false).unwrap_err().code(),
                ErrorCode::Conflict
            );
            assert_eq!(fs::read(&archive).unwrap(), changed);
            assert!(!tmp.exists());
            fs::write(&archive, &before).unwrap();
            let file = fs::File::options().write(true).open(&archive).unwrap();
            file.set_modified(scanned_mtime).unwrap();
            drop(file);
            let copy = zip_index(&archive).unwrap();
            run(plan.clone(), false).unwrap();
            assert_eq!(fs::read(bin.join("archive.cbz")).unwrap(), before);
            assert!(!tmp.exists());
            let after = zip_index(&archive).unwrap();
            assert_eq!(after.entries.len(), 3);
            assert_eq!(after.entries[0].method, 8);
            for (a, b) in copy
                .entries
                .iter()
                .filter(|v| v.name != "2.png")
                .zip(after.entries)
            {
                assert_eq!(
                    (&a.name, a.crc32, a.compressed_size, a.modified_at),
                    (&b.name, b.crc32, b.compressed_size, b.modified_at)
                );
            }
        } else {
            run(plan.clone(), false).unwrap();
            assert_eq!(fs::read(bin.join("2.png")).unwrap(), b"2.png");
            assert!(!folder.join("2.png").exists());
            for name in ["10.png", "1.png", "notes.txt"] {
                assert_eq!(fs::read(folder.join(name)).unwrap(), name.as_bytes());
            }
        }
        let e = db.read(|c| editions::get(c, id)).unwrap().unwrap();
        assert_eq!(e.file.page_count, 2);
        let progress = db.read(|c| editions::get_progress(c, id)).unwrap().unwrap();
        assert_eq!((progress.page, progress.page_count), (1, 2));
        assert!(db.read(|c| ads::pages(c, id)).unwrap().is_empty());
    }
}

#[test]
fn zip_folder_stop_veto_and_runs() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    let mut zip = zip::ZipWriter::new(fs::File::create(root.join("book.zip")).unwrap());
    let normal = picture(true, 0, false);
    let ad = qr_png("ad", 4, false, true);
    for p in 0..15 {
        let name = if p == 14 {
            "z14.png".to_string()
        } else {
            format!("{p:02}.png")
        };
        let bytes = if matches!(p, 4 | 5 | 8 | 9 | 11 | 12) {
            &ad
        } else {
            &normal
        };
        fs::write(folder.join(&name), bytes).unwrap();
        zip.start_file(
            format!("zdir/{name}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(bytes).unwrap();
    }
    drop(zip.finish().unwrap());
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let books = ids(&db);
    assert_eq!(books.len(), 2);
    for id in books {
        assert_eq!(check(&db, &cache, &root, id), [5, 8, 9, 10, 11, 12, 13, 14]);
        let reasons = db.read(|conn| ads::reasons(conn, id)).unwrap();
        assert!(reasons.contains(&(14, "filename".into())));
        assert!(reasons.contains(&(13, "run".into())));
        assert!(reasons.contains(&(8, "qr".into())));
        db.write(move |tx| ads::unmark(tx, id, 14)).unwrap();
        db.write(move |tx| ads::unmark(tx, id, 12)).unwrap();
        // 两次否决与中间的正常页触发早停，不得沿用旧的二维码命中。
        assert!(check(&db, &cache, &root, id).is_empty());
        let count = cache
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM page_hashes WHERE edition_id=?1",
                    [id],
                    |r| r.get::<_, usize>(0),
                )?)
            })
            .unwrap();
        assert_eq!(count, 13);
    }
}

#[test]
fn stopped_probe_stays_stopped_after_decode_error() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("合成（テスト）");
    fs::create_dir_all(&folder).unwrap();
    let normal = picture(true, 0, false);
    let ad = qr_png("ad", 4, false, true);
    for p in 0..8 {
        let bytes: &[u8] = match p {
            3 => &ad,
            4 => b"broken",
            _ => &normal,
        };
        fs::write(folder.join(format!("{p}.png")), bytes).unwrap();
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    scan_library(&db, insert_root(&db), &root);
    let id = ids(&db)[0];
    assert!(check(&db, &cache, &root, id).is_empty());
    // 损坏页恢复后，末页命中使倒序探测可以到达第 4 页。
    fs::write(folder.join("4.png"), &ad).unwrap();
    fs::write(folder.join("7.png"), &ad).unwrap();
    db.write(move |tx| {
        tx.execute("UPDATE editions SET mtime_ns=mtime_ns+1 WHERE id=?1", [id])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(check(&db, &cache, &root, id), [3, 4, 5, 6, 7]);
    // 先由连续广告命中已损坏的末页，再否决同一份字节，避免沿用换图前的否决。
    fs::write(folder.join("7.png"), b"broken").unwrap();
    for p in [5, 6] {
        fs::write(folder.join(format!("{p}.png")), &ad)?;
    }
    db.write(|tx| {
        tx.execute("UPDATE editions SET ad_rev=NULL", [])?;
        Ok(())
    })?;
    assert_eq!(check(&db, &cache, &root, id), [3, 4, 5, 6, 7]);
    for p in [5, 6] {
        fs::write(folder.join(format!("{p}.png")), &normal)?;
    }
    db.write(move |tx| {
        ads::unmark(tx, id, 7)?;
        tx.execute("UPDATE editions SET mtime_ns=mtime_ns+1 WHERE id=?1", [id])?;
        Ok(())
    })
    .unwrap();
    assert!(check(&db, &cache, &root, id).is_empty());
    Ok(())
}

#[test]
fn cover_refresh_queues_followup_if_cover_is_running() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    for page in 0..2 {
        fs::write(
            folder.join(format!("{page}.png")),
            picture(false, page, false),
        )
        .unwrap();
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    let id = ids(&db)[0];
    db.write(move |tx| {
        let volume = roots::get(tx, root_id)?.unwrap().volume_id;
        benzi_core::thumbs::enqueue_covers(tx, &[id], volume)?;
        assert_eq!(tx.execute("UPDATE jobs SET state='running' WHERE kind='cover' AND target_id=? AND state='queued'", [id])?, 1);
        let queued = || tx.query_row("SELECT count(*) FROM jobs WHERE kind='cover' AND target_id=? AND state='queued'", [id], |r| r.get::<_, i64>(0));
        ads::mark(tx, id, 0, 0, "0.png", "synthetic")?;
        assert_eq!(queued()?, 1);
        assert_eq!(benzi_core::thumbs::cover_page(tx, id, 2)?, 1);
        ads::unmark(tx, id, 0)?;
        assert_eq!(queued()?, 1);
        assert_eq!(benzi_core::thumbs::cover_page(tx, id, 2)?, 0);
        Ok(())
    }).unwrap();
}

#[test]
fn verify_queues_changed_edition_only() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("0.png"), picture(true, 0, false)).unwrap();
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    db.write(ads::cancel).unwrap();
    let queued = || {
        db.read(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM jobs WHERE kind='ad_check' AND priority=3 AND state='queued'",
                [],
                |r| r.get::<_, usize>(0),
            )?)
        })
        .unwrap()
    };
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    assert_eq!(queued(), 0);
    fs::write(folder.join("1.png"), picture(false, 0, false)).unwrap();
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    assert_eq!(queued(), 1);
}

#[test]
fn scan_and_manual_queue_priorities() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let bytes = picture(true, 0, false);
    let add = |n| {
        let folder = root.join(format!("book{n}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("0.png"), &bytes).unwrap();
    };
    for n in 0..3 {
        add(n)
    }
    let db = LibraryDb::open(temp.path().join("db")).unwrap();
    let cache = ThumbsDb::open(temp.path().join("db")).unwrap();
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    let books = ids(&db);
    let (a, b, c) = (books[0], books[1], books[2]);
    let queued = |priority: i64| {
        db.read(|conn|Ok(conn.query_row("SELECT count(*) FROM jobs WHERE kind='ad_check' AND state='queued' AND priority=?1",[priority],|r|r.get::<_,usize>(0))?)).unwrap()
    };
    assert_eq!(queued(3), 3);
    db.write(move |tx| {
        tx.execute(
            "UPDATE editions SET work_id=(SELECT work_id FROM editions WHERE id=?1) WHERE id=?2",
            rusqlite::params![a, b],
        )?;
        tx.execute(
            "UPDATE editions SET fp=zeroblob(16),fp_algo=1 WHERE id IN (?1,?2)",
            [a, c],
        )?;
        Ok(())
    })
    .unwrap();
    let related = ads::related(&db, &cache, a).unwrap();
    assert!(related.contains(&c));
    assert!(!related.contains(&b));
    db.write(move |tx| {
        // 同作品版本正在执行旧检查，重复组的另一个版本仍在队列中。
        tx.execute(
            "UPDATE jobs SET state='running' WHERE kind='ad_check' AND target_id=?1",
            [b],
        )?;
        ads::mark(
            tx,
            a,
            0,
            0,
            "0.png",
            &ads::page_content_hash(&picture(true, 0, false)),
        )?;
        ads::enqueue_related(tx, a, &related)
    })
    .unwrap();
    assert_eq!(queued(2), 2);
    db.write(move |tx| {
        tx.execute("UPDATE jobs SET state='done' WHERE kind='ad_check' AND target_id=?1 AND state='running'",[b])?;
        ads::cancel(tx)?;
        ads::enable(tx, false)
    })
    .unwrap();
    add(3);
    scan_library(&db, root_id, &root);
    assert_eq!(ids(&db).len(), 4);
    db.write(move |tx| ads::enqueue_related(tx, a, &Default::default()))
        .unwrap();
    assert_eq!(queued(3) + queued(2), 0);
    db.write(|tx| ads::enable(tx, true)).unwrap();
    fs::write(root.join("book3/1.png"), bytes).unwrap();
    scan_library(&db, root_id, &root);
    assert_eq!(queued(3), 1);
}

struct RejectBin;

impl benzi_platform::recycle::Recycle for RejectBin {
    fn recycle(&self, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("校验失败时不应进入回收流程"))
    }
}

#[test]
fn inserted_page_invalidates_auto_and_displaced_manual() -> Result<(), Box<dyn std::error::Error>> {
    use benzi_core::{ad_removal::preview, error::ErrorCode};
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder)?;
    let normal = picture(true, 0, false);
    let ad = picture(false, 0, false);
    fs::write(folder.join("001.png"), &normal)?;
    for name in ["002.png", "003.png"] {
        fs::write(folder.join(name), &ad)?;
    }
    let db = LibraryDb::open(temp.path().join("db"))?;
    let cache = ThumbsDb::open(temp.path().join("db"))?;
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let id = ids(&db)[0];
    let hash = page_hash(&ad)?;
    let content = ads::page_content_hash(&ad);
    db.write(move |tx| ads::mark(tx, id, 1, hash, "002.png", &content))?;
    assert_eq!(check(&db, &cache, &root, id), [1, 2]);
    db.write(ads::cancel)?;
    fs::write(folder.join("000.png"), &normal)?;
    scan_library(&db, root_id, &root);
    db.read(|c| {
        assert_eq!(ads::pages(c, id)?, [1]);
        assert!(c.query_row(
            "SELECT ad_rev IS NULL AND page_count=4 AND EXISTS(
            SELECT 1 FROM jobs WHERE kind='ad_check' AND state='queued') FROM editions WHERE id=?1",
            [id],
            |r| r.get::<_, bool>(0)
        )?);
        Ok(())
    })?;
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let err = db
        .read(|c| preview(c, id, |_| Some(root.clone())))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);
    assert!(err.to_string().contains("内容或顺序已变化"));
    assert_eq!(fs::read_dir(&folder)?.count(), 4);
    assert_eq!(check(&db, &cache, &root, id), [2, 3]);
    assert_eq!(
        db.read(|c| Ok(c.query_row(
            "SELECT count(*) FROM page_marks WHERE source='manual'",
            [],
            |r| r.get::<_, usize>(0)
        )?))?,
        0
    );
    let content = ads::page_content_hash(&ad);
    db.write(move |tx| ads::mark(tx, id, 3, hash, "003.png", &content))?;
    fs::remove_file(folder.join("003.png"))?;
    // 数据库仍有四页，实际目录已没有下标为 3 的页。
    assert_eq!(check(&db, &cache, &root, id), [2]);
    Ok(())
}

#[test]
fn same_size_replacement_and_legacy_marks_block_removal() -> Result<(), Box<dyn std::error::Error>>
{
    use benzi_core::{
        ad_removal::{execute, preview},
        error::ErrorCode,
    };
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("library");
    let folder = root.join("book");
    fs::create_dir_all(&folder)?;
    let mut normal = picture(true, 0, false);
    let mut ad = picture(false, 0, false);
    let len = normal.len().max(ad.len());
    normal.resize(len, 0);
    ad.resize(len, 0);
    for n in 1..=4 {
        fs::write(folder.join(format!("{n}.png")), &normal)?;
    }
    let target = folder.join("2.png");
    fs::write(&target, &ad)?;
    let time = target.metadata()?.modified()?;
    let db = LibraryDb::open(temp.path().join("db"))?;
    let cache = ThumbsDb::open(temp.path().join("db"))?;
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &root);
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let id = ids(&db)[0];
    let hash = page_hash(&ad)?;
    let content = ads::page_content_hash(&ad);
    db.write(move |tx| ads::mark(tx, id, 1, hash, "2.png", &content))?;
    let plan = || db.read(|c| preview(c, id, |_| Some(root.clone())));
    let confirmed = plan()?;
    let original_plan = confirmed.clone();
    assert_eq!(check(&db, &cache, &root, id), [1]);
    fs::write(&target, &normal)?;
    fs::File::options()
        .write(true)
        .open(&target)?
        .set_modified(time)?;
    scan_mode(&db, root_id, &root, ScanMode::Verify);
    let err = plan().unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);
    assert!(err.to_string().contains("内容或顺序已变化"));
    let mount = root.clone();
    let err = db
        .write(move |tx| execute(tx, confirmed, |_| Some(mount), &RejectBin))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);
    assert_eq!(fs::read(&target)?, normal);
    assert!(check(&db, &cache, &root, id).is_empty());
    // 同一页码重新标记新图后，旧确认也不能授权删除新图。
    let replacement_hash = page_hash(&normal)?;
    let replacement_content = ads::page_content_hash(&normal);
    db.write(move |tx| ads::mark(tx, id, 1, replacement_hash, "2.png", &replacement_content))?;
    let updated = plan()?;
    assert_eq!(original_plan.pages, updated.pages);
    let (original_snapshot, original_hash) = original_plan
        .revision
        .rsplit_once(':')
        .ok_or("原确认快照缺少页哈希")?;
    let (updated_snapshot, updated_hash) = updated
        .revision
        .rsplit_once(':')
        .ok_or("新确认快照缺少页哈希")?;
    assert_eq!(original_snapshot, updated_snapshot);
    assert_eq!(original_hash, ads::page_content_hash(&ad));
    assert_eq!(updated_hash, ads::page_content_hash(&normal));
    let mount = root.clone();
    let err = db
        .write(move |tx| execute(tx, original_plan, |_| Some(mount), &RejectBin))
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);
    db.write(move|tx|{
        ads::unmark(tx,id,1)?;
        tx.execute("INSERT INTO page_marks(edition_id,page_index,kind,source,created_at) VALUES(?1,1,'ad','manual',1)",[id])?;
        Ok(())
    })?;
    let err = plan().unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);
    assert!(err.to_string().contains("缺少页面校验信息"));
    Ok(())
}

#[test]
fn archive_marks_and_veto_keep_full_entry_identity() -> Result<(), Box<dyn std::error::Error>> {
    use benzi_core::ad_removal::{execute, preview};
    use std::io::Write;
    struct Bin(std::path::PathBuf);
    impl benzi_platform::recycle::Recycle for Bin {
        fn recycle(&self, path: &Path) -> std::io::Result<()> {
            fs::rename(path, &self.0)
        }
    }
    for ext in ["zip", "cbz"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("library");
        fs::create_dir(&root)?;
        let archive = root.join(format!("book.{ext}"));
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive)?);
        let ad = picture(false, 0, false);
        let normal = picture(true, 0, false);
        for p in 0..3 {
            zip.start_file(
                format!("sub/{p}.png"),
                zip::write::SimpleFileOptions::default(),
            )?;
            zip.write_all(if p == 2 { &normal } else { &ad })?;
        }
        drop(zip.finish()?);
        let db = LibraryDb::open(temp.path().join("db"))?;
        let cache = ThumbsDb::open(temp.path().join("db"))?;
        let root_id = insert_root(&db);
        scan_library(&db, root_id, &root);
        scan_mode(&db, root_id, &root, ScanMode::Verify);
        let id = ids(&db)[0];
        let hash = page_hash(&ad)?;
        let content = ads::page_content_hash(&ad);
        let mark = content.clone();
        db.write(move |tx| ads::mark(tx, id, 0, hash, "sub/0.png", &mark))?;
        assert_eq!(check(&db, &cache, &root, id), [0, 1]);
        let plan = db.read(|c| preview(c, id, |_| Some(root.clone())))?;
        assert_eq!(plan.pages, [0, 1]);
        db.write(move |tx| ads::unmark(tx, id, 1))?;
        db.read(|c| {
            assert_eq!(
                c.query_row(
                    "SELECT count(*) FROM page_marks WHERE page_hash=?1 AND
                ((page_name='sub/0.png' AND kind='ad' AND source='manual') OR
                 (page_name='sub/1.png' AND kind='not_ad' AND source='manual'))",
                    [&content],
                    |r| r.get::<_, usize>(0)
                )?,
                2
            );
            Ok(())
        })?;
        let plan = db.read(|c| preview(c, id, |_| Some(root.clone())))?;
        let bin = Bin(temp.path().join("recycled"));
        let result = db.write(move |tx| execute(tx, plan, |_| Some(root), &bin))?;
        assert_eq!(result.result(), Ok(1));
        assert_eq!(benzi_core::pages::zip_index(&archive)?.pages.len(), 2);
    }
    Ok(())
}
