use benzi_core::{
    db::{
        repo::{roots, settings, RootId, VolumeId},
        LibraryDb,
    },
    error::ErrorCode,
    jobs::VolumeState,
    scan::{run_scan, ScanMode, ScanRequest},
    volumes::{VolumeMonitor, VolumeProbe},
};
use benzi_platform::{
    volume_path, BusType, MountedVolume, MountedVolumes, PlatformError, VolumeInfo,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tempfile::tempdir;

#[derive(Default)]
struct Probe {
    mounts: Mutex<Vec<MountedVolume>>,
    detailed: AtomicUsize,
}

impl Probe {
    fn mount(&self, path: Option<&Path>) {
        *self.mounts.lock().unwrap() = path
            .into_iter()
            .map(|p| MountedVolume {
                mount: p.to_owned(),
                serial: 10,
            })
            .collect();
    }
}

impl VolumeProbe for Probe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        Ok(MountedVolumes {
            volumes: self.mounts.lock().unwrap().clone(),
            skipped: Vec::new(),
        })
    }

    fn volume_of(&self, path: &Path) -> Result<VolumeInfo, PlatformError> {
        self.detailed.fetch_add(1, Ordering::SeqCst);
        let serial = self
            .mounts
            .lock()
            .unwrap()
            .iter()
            .find(|v| v.mount == path)
            .ok_or(PlatformError::NotFound)?
            .serial;
        Ok(VolumeInfo {
            mount: path.to_owned(),
            serial,
            guid_path: None,
            label: None,
            fs_name: None,
            bus_type: BusType::Usb,
            seek_penalty: Some(false),
        })
    }
}

fn db(dir: PathBuf) -> Arc<LibraryDb> {
    let db = Arc::new(LibraryDb::open(dir).unwrap());
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes (id, serial, seek_penalty, last_seen_at)
                VALUES (1,10,NULL,0), (2,20,1,0), (3,30,0,0);
             INSERT INTO roots (id, volume_id, rel_path, display_name, added_at)
                VALUES (1,1,'library','测试',0);",
        )?;
        Ok(())
    })
    .unwrap();
    db
}

#[test]
fn stop_and_drop_discard_queued_volume_events() {
    const WAIT: Duration = Duration::from_secs(5);
    for explicit_stop in [true, false] {
        let tmp = tempdir().unwrap();
        let probe = Arc::new(Probe::default());
        let (entered, callbacks) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let paused = Mutex::new(paused);
        let mut monitor = VolumeMonitor::start(
            db(tmp.path().join("db")),
            probe.clone(),
            Duration::from_secs(60),
            Box::new(move |event| {
                entered.send(event).unwrap();
                paused.lock().unwrap().recv_timeout(WAIT).unwrap();
            }),
        )
        .unwrap();

        probe.mount(Some(tmp.path()));
        monitor.check_now().unwrap();
        assert!(callbacks.recv_timeout(WAIT).unwrap().mount.is_some());
        probe.mount(None);
        monitor.check_now().unwrap();
        assert!(!monitor.is_online(VolumeId(1)));

        if explicit_stop {
            monitor.stop();
            probe.mount(Some(tmp.path()));
            monitor.check_now().unwrap();
            assert!(monitor.is_online(VolumeId(1)));
        } else {
            drop(monitor);
            probe.mount(Some(tmp.path()));
        }
        resume.send(()).unwrap();
        assert_eq!(
            callbacks.recv_timeout(WAIT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}

#[test]
fn mount_lifecycle_changes_generation_and_never_marks_editions_missing() {
    let tmp = tempdir().unwrap();
    let db = db(tmp.path().join("db"));
    let j = tmp.path().join("mock-j");
    let k = tmp.path().join("mock-k");
    fs::create_dir_all(j.join("library/book")).unwrap();
    fs::create_dir(&k).unwrap();
    fs::write(j.join("library/book/01.jpg"), b"page").unwrap();
    run_scan(
        &db,
        &ScanRequest {
            root_id: RootId(1),
            root_path: j.join("library"),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();

    let probe = Arc::new(Probe::default());
    let (tx, events) = mpsc::channel();
    let monitor = VolumeMonitor::start(
        db.clone(),
        probe.clone(),
        Duration::from_secs(60),
        Box::new(move |event| tx.send(event).unwrap()),
    )
    .unwrap();
    let volume = VolumeId(1);
    let root = RootId(1);
    assert!(!monitor.is_online(volume));
    assert_eq!(monitor.generation(volume), 0);
    assert_eq!(monitor.io_limit(volume), 4);
    assert_eq!(monitor.io_limit(VolumeId(2)), 2);
    assert_eq!(monitor.io_limit(VolumeId(3)), 8);
    assert!(monitor.resolve_root_path(root).is_none());

    probe.mount(Some(&j));
    monitor.check_now().unwrap();
    assert!(monitor.is_online(volume));
    assert_eq!(monitor.generation(volume), 1);
    assert_eq!(monitor.io_limit(volume), 8);
    assert_eq!(
        monitor.resolve_root_path(root),
        Some(volume_path(&j, "library").unwrap())
    );
    let online = events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(online.serial, 10);
    assert_eq!(online.mount.as_deref(), Some(j.as_path()));
    assert_eq!(online.roots[0].path, monitor.resolve_root_path(root));

    for _ in 0..3 {
        monitor.check_now().unwrap();
    }
    assert_eq!(probe.detailed.load(Ordering::SeqCst), 1);
    assert!(events.try_recv().is_err());

    probe.mount(None);
    monitor.check_now().unwrap();
    assert!(!monitor.is_online(volume));
    assert_eq!(monitor.generation(volume), 2);
    assert!(monitor.resolve_root_path(root).is_none());
    let offline = events.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(offline.mount.is_none());
    assert!(offline.roots[0].path.is_none());
    assert_eq!(
        db.read(roots::list_volumes).unwrap()[0]
            .info
            .last_mount
            .as_deref(),
        j.to_str()
    );

    probe.mount(Some(&k));
    monitor.check_now().unwrap();
    assert!(monitor.is_online(volume));
    assert_eq!(monitor.generation(volume), 3);
    assert!(monitor.resolve_root_path(root).is_none());
    assert_eq!(
        events
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .mount
            .as_deref(),
        Some(k.as_path())
    );
    let error = run_scan(
        &db,
        &ScanRequest {
            root_id: root,
            root_path: volume_path(&k, "library").unwrap(),
            mode: ScanMode::Incremental,
            threads: 1,
            subtree: None,
            expected_serial: Some(10),
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::LibraryOffline);
    let state = db
        .read(|conn| {
            Ok(conn.query_row("SELECT status FROM editions", [], |row| {
                row.get::<_, String>(0)
            })?)
        })
        .unwrap();
    assert_eq!(state, "ok");

    fs::rename(j.join("library"), k.join("library")).unwrap();
    monitor.check_now().unwrap();
    let path = volume_path(&k, "library").unwrap();
    assert_eq!(monitor.resolve_root_path(root), Some(path.clone()));
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)).unwrap().roots[0].path,
        Some(path)
    );
    assert_eq!(probe.detailed.load(Ordering::SeqCst), 2);

    fs::rename(k.join("library"), j.join("library")).unwrap();
    probe.mount(Some(&j));
    monitor.check_now().unwrap();
    assert!(monitor.is_online(volume));
    assert_eq!(monitor.generation(volume), 3);
    assert_eq!(
        monitor.resolve_root_path(root),
        Some(volume_path(&j, "library").unwrap())
    );
    assert_eq!(
        events
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .mount
            .as_deref(),
        Some(j.as_path())
    );
    assert_eq!(probe.detailed.load(Ordering::SeqCst), 3);
    let info = &db.read(roots::list_volumes).unwrap()[0].info;
    assert_eq!(info.last_mount.as_deref(), j.to_str());
    assert!(info.last_seen_at > 0);

    db.write(|tx| {
        settings::set(
            tx,
            &settings::Settings {
                scan_threads: Some(13),
                ..settings::Settings::default()
            },
            1,
        )
    })
    .unwrap();
    monitor.check_now().unwrap();
    assert_eq!(monitor.io_limit(volume), 13);
    assert_eq!(monitor.io_limit(VolumeId(2)), 13);
    assert_eq!(probe.detailed.load(Ordering::SeqCst), 3);
}

#[test]
fn background_poll_restores_an_online_root() {
    let tmp = tempdir().unwrap();
    let db = db(tmp.path().join("db"));
    let probe = Arc::new(Probe::default());
    fs::create_dir(tmp.path().join("library")).unwrap();
    let (tx, rx) = mpsc::channel();
    let monitor = VolumeMonitor::start(
        db,
        probe.clone(),
        Duration::from_millis(25),
        Box::new(move |event| {
            let _ = tx.send(event);
        }),
    )
    .unwrap();
    probe.mount(Some(tmp.path()));
    let start = Instant::now();
    let event = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(event.roots[0].path, monitor.resolve_root_path(RootId(1)));
    assert!(event.mount.is_some());
}
