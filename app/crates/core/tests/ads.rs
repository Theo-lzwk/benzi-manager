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
    run_scan(
        db,
        &ScanRequest {
            root_id,
            root_path: library.to_owned(),
            mode: ScanMode::Full,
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
            7 | 10 => other.clone(),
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
    assert_eq!(check(&db, &cache, &root, id), [0, 1, 2, 8, 9, 11]);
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
    assert_eq!(count, 8);
    db.write(move |tx| ads::unmark(tx, id, 1)).unwrap();
    fs::write(folder.join("08.png"), other).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 8, 9, 11]);
    db.write(|tx| {
        tx.execute(
            "UPDATE editions SET mtime_ns=mtime_ns+1,fp=NULL,fp_algo=NULL",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 11]);
    assert_ne!(old, cached().1);
    let json = db.read(ads::export).unwrap();
    db.write(move |tx| ads::delete(tx, sig.id)).unwrap();
    assert_eq!(db.read(|conn| ads::pages(conn, id)).unwrap(), [0, 2, 9, 11]);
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
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 11]);
    db.write(move |tx| ads::unmark(tx, id, 0)).unwrap();
    assert_eq!(check(&db, &cache, &root, id), [0, 2, 9, 11]);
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
#[ignore = "合成 2500 本，各 8 页，五轮热文件缓存、冷哈希缓存"]
fn benchmark_2500() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("library");
    let bytes = picture(false, 0, false);
    for i in 0..2500 {
        let folder = root.join(i.to_string());
        fs::create_dir_all(&folder).unwrap();
        for p in 0..8 {
            fs::write(folder.join(format!("{p}.png")), &bytes).unwrap();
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
    let first = ids[0];
    db.write(move |tx| ads::mark(tx, first, 0, page_hash(&bytes).unwrap()))
        .unwrap();
    for _ in 0..5 {
        cache
            .write(|tx| {
                tx.execute("DELETE FROM page_hashes", [])?;
                Ok(())
            })
            .unwrap();
        let start = Instant::now();
        for &id in &ids {
            assert_eq!(check(&db, &cache, &root, id).len(), 8);
        }
        println!("elapsed_ms={}", start.elapsed().as_millis());
    }
}
