use benzi_core::{
    db::{
        repo::{
            editions::{self, Fingerprint},
            jobs::{self, JobState},
            roots::{self, BusType, NewRoot, VolumeInfo},
            thumbs::{self, Cover, CoverFailure},
            EditionId, RootId,
        },
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    jobs::{
        JobKind, JobResource, JobSpec, Scheduler, SchedulerConfig, VolumeId, VolumeState,
        WaitResult,
    },
    pages::{read_page, EditionLocation, EditionSource, ImageMime, PageBytes},
    protocol::{handle, parse, ProtocolContext},
    scan::{run_scan, ScanMode, ScanRequest},
    thumbs::{
        cover_job, cover_rev, enqueue_covers, has_current_cover_failure, CoverJobHandler,
        ThumbsGcHandler,
    },
};
use image::ImageEncoder;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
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
    fs::write(good.join("1.png"), b"ad").unwrap();
    fs::write(good.join("2.png"), &pixels).unwrap();
    fs::write(bad.join("1.png"), b"unrecognizable").unwrap();

    let db = Arc::new(LibraryDb::open(temp.path().join("db")).unwrap());
    let cache = Arc::new(ThumbsDb::open(temp.path().join("db")).unwrap());
    let root_id = insert_root(&db);
    let volume = db
        .read(|conn| Ok(roots::get(conn, root_id)?.unwrap().volume_id))
        .unwrap();
    scan_library(&db, root_id, &library);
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
    db.write(move|tx|{
        tx.execute("INSERT INTO page_marks(edition_id,page_index,kind,source,created_at) VALUES(?,0,'ad','auto',1)",[good.id])?;
        Ok(())
    }).unwrap();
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
        SchedulerConfig {
            cpu_limit: 2,
            ..SchedulerConfig::default()
        },
        Box::new(|_| {}),
    )
    .unwrap();

    db.write(move |tx| enqueue_covers(tx, &[good.id], volume))
        .unwrap();
    scheduler.wake();
    assert_eq!(
        mount_checks.recv_timeout(Duration::from_millis(300)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    let job = db
        .read(|conn| {
            let id = jobs::active_id(conn, &format!("cover:{}", good.id.0))?.unwrap();
            jobs::get(conn, id)
        })
        .unwrap()
        .unwrap();
    assert_eq!(job.task.priority, 2);
    assert_eq!(job.task.resource, JobResource::Io(volume));
    assert_eq!(job.attempts, 0);
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(job.started_at, None);
    assert_eq!(job.task.not_before, None);
    assert!(notifications.try_recv().is_err());
    assert!(cache.read(|c| thumbs::get(c, good.id)).unwrap().is_none());

    volumes.0.store(true, Ordering::Release);
    scheduler.wake();
    assert!(mount_checks.recv_timeout(LIMIT).unwrap());
    let (id, rev) = notifications.recv_timeout(LIMIT).unwrap();
    assert_eq!(id, good.id);
    let cover = cache.read(|c| thumbs::get(c, good.id)).unwrap().unwrap();
    assert_eq!(cover.rev, rev);
    assert_eq!(
        cache
            .read(|c| Ok(c.query_row(
                "SELECT page_index FROM covers WHERE edition_id=?",
                [good.id],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        1
    );
    assert_eq!(ImageMime::detect(&cover.bytes), Some(ImageMime::WebP));

    let run = |id| {
        scheduler
            .enqueue_and_wait(cover_job(id, volume, 1), LIMIT)
            .unwrap()
    };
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
    let hash = || {
        cache
            .read(|c| {
                Ok(c.query_row(
                    "SELECT dhash FROM covers WHERE edition_id=?1",
                    [good.id],
                    |r| r.get::<_, i64>(0),
                )?)
            })
            .unwrap()
    };
    let generated = hash();
    cache
        .write(|tx| {
            tx.execute("UPDATE covers SET dhash=NULL", [])?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        scheduler.enqueue_and_wait(cleanup.clone(), LIMIT).unwrap(),
        WaitResult::Done
    );
    assert_eq!(hash(), generated);
    db.write(move |tx| roots::delete(tx, root_id)).unwrap();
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

#[derive(Clone)]
struct CoverProtocol {
    db: Arc<LibraryDb>,
    cache: Arc<ThumbsDb>,
    scheduler: Arc<Scheduler>,
    mount: PathBuf,
}

impl ProtocolContext for CoverProtocol {
    fn clone_for_request(&self) -> Box<dyn ProtocolContext> {
        Box::new(self.clone())
    }

    fn edition(&self, id: EditionId, _: Instant) -> Result<Option<EditionSource>, ErrorCode> {
        self.db
            .read(|conn| {
                let Some(edition) = editions::get(conn, id)? else {
                    return Ok(None);
                };
                Ok(
                    roots::get(conn, edition.location.root_id)?.map(|root| EditionSource {
                        volume_id: root.volume_id,
                        root_rel_path: root.rel_path,
                        edition_rel_path: edition.location.rel_path,
                        format: edition.format,
                    }),
                )
            })
            .map_err(|error| error.code())
    }

    fn volume_mount(&self, _: VolumeId, _: Instant) -> Result<Option<PathBuf>, ErrorCode> {
        Ok(Some(self.mount.clone()))
    }

    fn cover(&self, id: EditionId, _: Instant) -> Result<Option<Cover>, ErrorCode> {
        self.cache
            .read(|conn| thumbs::get(conn, id))
            .map_err(|error| error.code())
    }

    fn current_cover_failed(&self, id: EditionId, _: Instant) -> Result<bool, ErrorCode> {
        has_current_cover_failure(&self.db, &self.cache, id).map_err(|error| error.code())
    }

    fn enqueue_and_wait(&self, job: JobSpec, timeout: Duration) -> Result<WaitResult, ErrorCode> {
        let wait = self
            .scheduler
            .enqueue_and_wait(job, timeout)
            .map_err(|error| error.code())?;
        assert_eq!(wait, WaitResult::Done);
        Ok(wait)
    }

    fn page(
        &self,
        location: &EditionLocation,
        index: u32,
        _: Instant,
    ) -> Result<PageBytes, ErrorCode> {
        read_page(location, index).map_err(|error| error.code())
    }
}

#[test]
fn protocol_rejects_stale_cover_after_real_generation_failure() {
    let temp = tempfile::tempdir().unwrap();
    let library = temp.path().join("library");
    let page = library.join("book/1.png");
    fs::create_dir_all(library.join("book")).unwrap();
    image::RgbImage::from_pixel(1, 1, image::Rgb([194, 171, 32]))
        .save(&page)
        .unwrap();

    let db = Arc::new(LibraryDb::open(temp.path().join("db")).unwrap());
    let cache = Arc::new(ThumbsDb::open(temp.path().join("db")).unwrap());
    let root_id = insert_root(&db);
    scan_library(&db, root_id, &library);
    let id = db.read(editions::list_ids).unwrap()[0];
    let current_rev = || {
        let edition = db.read(|conn| editions::get(conn, id)).unwrap().unwrap();
        cover_rev(
            edition.fingerprint,
            edition.file.size_bytes,
            edition.file.mtime_ns,
            400,
            80,
        )
    };

    let mount = library.clone();
    let handler = Arc::new(CoverJobHandler::new(
        Arc::clone(&db),
        Arc::clone(&cache),
        move |_| Some(mount.clone()),
        |_, _| {},
    ));
    let scheduler = Scheduler::start(
        Arc::clone(&db),
        vec![handler],
        Arc::new(Volumes(AtomicBool::new(true))),
        SchedulerConfig {
            cpu_limit: 1,
            ..SchedulerConfig::default()
        },
        Box::new(|_| {}),
    )
    .unwrap();
    let ctx = CoverProtocol {
        db: Arc::clone(&db),
        cache: Arc::clone(&cache),
        scheduler: Arc::new(scheduler),
        mount: library.clone(),
    };
    let request = |rev| {
        let uri = format!("benzi://localhost/cover/{}?v={rev}", id.0);
        handle(parse("GET", &uri).unwrap(), &ctx)
    };

    let old_rev = current_rev();
    let old = request(&old_rev);
    assert_eq!(old.status, 200);
    assert_eq!(ImageMime::detect(&old.body), Some(ImageMime::WebP));

    fs::write(&page, b"\x89PNG\r\n\x1a\ntruncated").unwrap();
    scan_library(&db, root_id, &library);
    let new_rev = current_rev();
    assert_ne!(new_rev, old_rev);

    let response = request(&new_rev);
    assert_eq!(response.status, 404);
    assert!(response.body.is_empty());
    assert!(response
        .headers
        .contains(&("X-Benzi-Error".into(), ErrorCode::NotFound.as_str().into())));
    let cached = cache.read(|conn| thumbs::get(conn, id)).unwrap().unwrap();
    assert_eq!(cached.rev, old_rev);
    assert_eq!(cached.bytes, old.body);
    assert!(cache
        .read(|conn| thumbs::get_failure(conn, id, &new_rev))
        .unwrap()
        .is_some());
}
