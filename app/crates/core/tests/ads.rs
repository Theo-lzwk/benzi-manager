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
fn edges_veto_revision_and_portable_signatures() {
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
        assert_eq!(ads::mark(tx, id, 0, hash)?, [0]);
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
    fs::write(folder.join("08.png"), other).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 8, 9, 10, 11]);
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
fn qr_modes_and_filename_exceptions() {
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
    fs::write(root.join("2/3.png"), normal).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [3]);
    assert_eq!(check(&db, &cache, &root, id), [3]);
    db.write(move |tx| {
        tx.execute("UPDATE editions SET mtime_ns=mtime_ns+1 WHERE id=?1", [id])?;
        Ok(())
    })
    .unwrap();
    assert!(check(&db, &cache, &root, id).is_empty());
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
fn stopped_probe_stays_stopped_after_decode_error() {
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
    // 被否决的页即使损坏也计入连续三页正常。
    fs::write(folder.join("7.png"), b"broken").unwrap();
    db.write(move |tx| {
        ads::unmark(tx, id, 7)?;
        tx.execute("UPDATE editions SET mtime_ns=mtime_ns+1 WHERE id=?1", [id])?;
        Ok(())
    })
    .unwrap();
    assert!(check(&db, &cache, &root, id).is_empty());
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
        ads::mark(tx, a, 0, 0)?;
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
