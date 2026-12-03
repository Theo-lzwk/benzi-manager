use benzi_core::{
    db::{
        repo::{
            editions::{self, Fingerprint},
            jobs::{self, JobState},
            roots::{self, BusType, NewRoot, VolumeInfo},
            thumbs::{self, CoverFailure},
            EditionId, RootId,
        },
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    jobs::{
        JobKind, JobResource, JobSpec, Scheduler, SchedulerConfig, VolumeId, VolumeState,
        WaitResult,
    },
    pages::ImageMime,
    scan::{run_scan, ScanMode, ScanRequest},
    thumbs::{cover_job, cover_rev, enqueue_covers, CoverJobHandler, ThumbsGcHandler},
};
use image::ImageEncoder;
use std::{
    fs,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Volumes(AtomicBool);

impl VolumeState for Volumes {
    fn is_online(&self, _: VolumeId) -> bool {
        self.0.load(Ordering::Acquire)
    }
    fn generation(&self, id: VolumeId) -> u64 {
        u64::from(self.is_online(id))
    }
    fn io_limit(&self, _: VolumeId) -> usize {
        2
    }
}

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

#[test]
fn cover_job_persists_notifies_requeues_and_suppresses_failed_rev() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let good = library.join("good");
    let bad = library.join("bad");
    fs::create_dir_all(&good).unwrap();
    fs::create_dir_all(&bad).unwrap();
    let mut pixels = Vec::new();
    image::codecs::png::PngEncoder::new(&mut pixels)
        .write_image(&[194, 171, 32], 1, 1, image::ColorType::Rgb8)
        .unwrap();
    fs::write(good.join("1.png"), &pixels).unwrap();
    fs::write(bad.join("1.png"), b"unrecognizable").unwrap();

    let db = Arc::new(LibraryDb::open(temp.path().join("db")).unwrap());
    let cache = Arc::new(ThumbsDb::open(temp.path().join("db")).unwrap());
    let root_id = insert_root(&db);
    run_scan(
        &db,
        &ScanRequest {
            root_id,
            root_path: library.clone(),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    let edition = |rel: &str| {
        let id = db
            .read(|c| {
                Ok(
                    c.query_row("SELECT id FROM editions WHERE rel_path=?1", [rel], |r| {
                        r.get::<_, EditionId>(0)
                    })?,
                )
            })
            .unwrap();
        db.read(|conn| editions::get(conn, id)).unwrap().unwrap()
    };
    let good = edition("good");
    let broken = edition("bad");
    let old_rev = cover_rev(
        broken.fingerprint,
        broken.file.size_bytes,
        broken.file.mtime_ns,
        400,
        80,
    );

    let (ready, notifications) = mpsc::channel();
    let (mount_checked, mount_checks) = mpsc::channel();
    let volumes = Arc::new(Volumes::default());
    let mounts = Arc::clone(&volumes);
    let handler = Arc::new(CoverJobHandler::new(
        Arc::clone(&db),
        Arc::clone(&cache),
        move |id| {
            let is_online = mounts.is_online(id);
            mount_checked.send(is_online).unwrap();
            is_online.then(|| library.clone())
        },
        move |id, rev| ready.send((id, rev.to_owned())).unwrap(),
    ));
    let gc = Arc::new(ThumbsGcHandler::new(Arc::clone(&db), Arc::clone(&cache)));
    let scheduler = Scheduler::start(
        Arc::clone(&db),
        vec![handler, gc],
        volumes.clone(),
        SchedulerConfig { cpu_limit: 2 },
        Box::new(|_| {}),
    )
    .unwrap();

    enqueue_covers(&scheduler, &[good.id]).unwrap();
    assert!(!mount_checks.recv_timeout(LIMIT).unwrap());
    let began = Instant::now();
    loop {
        let job = db
            .read(|conn| {
                let id = jobs::active_id(conn, &format!("cover:{}", good.id.0))?.unwrap();
                jobs::get(conn, id)
            })
            .unwrap()
            .unwrap();
        assert_eq!(job.task.priority, 3);
        assert_eq!(job.task.resource, JobResource::Cpu);
        assert_eq!(job.attempts, 0);
        if job.state == JobState::Queued && job.task.not_before.is_some() {
            break;
        }
        assert!(began.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(notifications.try_recv().is_err());
    assert!(cache.read(|c| thumbs::get(c, good.id)).unwrap().is_none());

    volumes.0.store(true, Ordering::Release);
    scheduler.wake();
    let (id, rev) = notifications.recv_timeout(LIMIT).unwrap();
    assert_eq!(id, good.id);
    let cover = cache.read(|c| thumbs::get(c, good.id)).unwrap().unwrap();
    assert_eq!(cover.rev, rev);
    assert_eq!(ImageMime::detect(&cover.bytes), Some(ImageMime::WebP));

    let run = |id| scheduler.enqueue_and_wait(cover_job(id, 1), LIMIT).unwrap();
    assert_eq!(run(broken.id), WaitResult::Done);
    let failure = cache
        .read(|c| thumbs::get_failure(c, broken.id, &old_rev))
        .unwrap()
        .unwrap();
    assert_eq!(failure.code, ErrorCode::UnsupportedFormat);
    fs::write(bad.join("1.png"), pixels).unwrap();
    assert_eq!(run(broken.id), WaitResult::Done);
    assert!(cache.read(|c| thumbs::get(c, broken.id)).unwrap().is_none());
    assert_eq!(
        cache
            .read(|c| thumbs::get_failure(c, broken.id, &old_rev))
            .unwrap(),
        Some(failure.clone())
    );

    let fp = Fingerprint {
        bytes: [99; 16],
        algorithm: 1,
    };
    db.write(move |tx| editions::set_fingerprint(tx, broken.id, Some(fp), 1))
        .unwrap();
    assert_eq!(run(broken.id), WaitResult::Done);
    let new_rev = cover_rev(Some(fp), 0, 0, 400, 80);
    assert_eq!(
        notifications.recv_timeout(LIMIT).unwrap(),
        (broken.id, new_rev.clone())
    );
    assert_eq!(
        cache.read(|c| thumbs::get_rev(c, broken.id)).unwrap(),
        Some(new_rev)
    );
    assert!(cache
        .read(|c| thumbs::get_failure(c, broken.id, &old_rev))
        .unwrap()
        .is_none());

    cache
        .write(move |tx| {
            thumbs::record_failure(
                tx,
                &CoverFailure {
                    edition_id: broken.id,
                    ..failure
                },
            )
        })
        .unwrap();
    db.write(move |tx| roots::delete(tx, root_id)).unwrap();
    let cleanup = JobSpec {
        kind: JobKind::ThumbsGc,
        priority: 3,
        resource: JobResource::Db,
        target: None,
        dedupe_key: None,
        payload: None,
        max_attempts: 3,
        not_before: None,
    };
    assert_eq!(
        scheduler.enqueue_and_wait(cleanup, LIMIT).unwrap(),
        WaitResult::Done
    );
    for id in [good.id, broken.id] {
        assert!(cache.read(|c| thumbs::get(c, id)).unwrap().is_none());
        assert!(cache
            .read(|c| thumbs::get_failure(c, id, &old_rev))
            .unwrap()
            .is_none());
    }
    scheduler.shutdown(LIMIT).unwrap();
}
