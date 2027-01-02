use super::*;
use crate::state::AppState;
use benzi_core::{
    config::{AppInfo, InstallMode},
    db::migrate,
    volumes::PlatformVolumeProbe,
};
#[cfg(windows)]
use benzi_ipc::AddRootArgs;
use benzi_ipc::ErrorCode as Code;
use rusqlite::Connection;
use std::time::Instant;
use tempfile::tempdir;
#[cfg(windows)]
mod duplex;

fn launch(data: &Path) -> AppState {
    AppState::open_for_window(
        AppInfo {
            install_mode: InstallMode::Portable,
            version: "test",
            data_dir: data.into(),
            library: Some(data.parent().unwrap().join("configured")),
            library_readable: false,
        },
        |_| {},
        Arc::new(PlatformVolumeProbe),
        Instant::now(),
        |_| {},
        |_, _| {},
    )
}

fn create(catalog: &Catalog) -> String {
    catalog
        .create(
            catalog.revision().unwrap(),
            "../合成".into(),
            Preset::Manga,
            "book".into(),
            None,
        )
        .unwrap()
}

fn select(data: &Path, uid: &str) {
    let mut registry = Registry::load(data).unwrap().unwrap();
    registry.startup = Startup::Fixed(uid.into());
    registry.advance().unwrap();
    registry.save(data).unwrap();
}

#[test]
#[cfg(windows)]
fn uncheckpointed_root_hidden_by_manifest_never_reaches_data_ready() {
    for root_in_wal in [true, false] {
        let temp = tempdir().unwrap();
        let original = temp.path().join("original");
        let root = temp.path().join("root");
        let data = root.join("data");
        fs::create_dir_all(&data).unwrap();
        drop(LibraryDb::open(&original).unwrap());
        let db = Connection::open(original.join("library.db")).unwrap();
        let (mount, rel) = benzi_platform::split_volume_path(&root).unwrap();
        let volume = benzi_platform::volume_of(&mount).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        db.execute(
            "INSERT INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,?1,?2,0)",
            rusqlite::params![volume.serial, mount.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,?1,'A',0)",
            [rel],
        )
        .unwrap();
        if !root_in_wal {
            db.execute_batch(
                "PRAGMA wal_checkpoint(TRUNCATE); CREATE TABLE marker(value INTEGER);",
            )
            .unwrap();
        }
        for name in ["library.db", "library.db-wal"] {
            fs::copy(original.join(name), data.join(name)).unwrap();
        }
        drop(db);
        fs::write(data.join("roots.json"), "[]").unwrap();
        let before = fs::read(data.join("library.db")).unwrap();
        let wal = fs::read(data.join("library.db-wal")).unwrap();
        assert!(wal.len() > 32);
        let changed = fs::metadata(&data).unwrap().modified().unwrap();
        let mut data_ready = false;
        let state = AppState::open_for_window(
            AppInfo {
                install_mode: InstallMode::Portable,
                version: "test",
                data_dir: data.clone(),
                library: None,
                library_readable: false,
            },
            |_| {},
            Arc::new(PlatformVolumeProbe),
            Instant::now(),
            |_| data_ready = true,
            |_, _| {},
        );
        assert!(state.service().is_err());
        assert!(!data_ready);
        assert!(!data.join("benzi.lock").exists());
        assert_eq!(fs::read_dir(&data).unwrap().count(), 3);
        assert_eq!(fs::metadata(&data).unwrap().modified().unwrap(), changed);
        assert_eq!(fs::read(data.join("roots.json")).unwrap(), b"[]");
        assert!(fs::read(data.join("library.db")).unwrap() == before);
        assert!(fs::read(data.join("library.db-wal")).unwrap() == wal);
    }
}

#[test]
#[cfg(windows)]
fn managed_wal_without_shm_checks_selected_other_pending_and_retained_owners_before_lock() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("content");
    fs::create_dir(&root).unwrap();
    let state = launch(&data);
    let catalog = state.catalog.as_ref().unwrap();
    let a = create(catalog);
    let b = create(catalog);
    drop(state);
    let (mount, relative) = benzi_platform::split_volume_path(&root).unwrap();
    let volume = benzi_platform::volume_of(&mount).unwrap();
    let entry = RegisteredRoot {
        path: root.canonicalize().unwrap(),
        volume_serial: volume.serial,
        rel_path: relative,
    };
    let install = |uid: &str| {
        let dir = data.join(MANAGED).join(uid);
        let copy = tempdir().unwrap();
        let source = copy.path().join("library.db");
        fs::copy(dir.join("library.db"), &source).unwrap();
        let db = Connection::open(&source).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        db.execute(
            "INSERT INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,?1,?2,0)",
            rusqlite::params![entry.volume_serial, mount.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,?1,'A',0)",
            [&entry.rel_path],
        )
        .unwrap();
        for name in ["library.db", "library.db-wal"] {
            fs::copy(copy.path().join(name), dir.join(name)).unwrap();
        }
        assert!(!dir.join("library.db-shm").exists());
        dir
    };
    let dir = install(&b);
    let wal = fs::read(dir.join("library.db-wal")).unwrap();
    let lock = data.join("benzi.lock");
    fs::remove_file(&lock).unwrap();
    let rejected = |expected| {
        let state = launch(&data);
        assert_eq!(state.service().err().unwrap().code, expected);
        assert!(state.verified_data_dir().is_none());
        assert!(!lock.exists());
        assert!(!dir.join("library.db-shm").exists());
        assert!(fs::read(dir.join("library.db-wal")).unwrap() == wal);
    };
    for uid in [&a, &b] {
        select(&data, uid);
        rejected(Code::Database);
    }
    select(&data, &a);
    let index = Registry::load(&data).unwrap().unwrap();
    let mut interrupted = index.clone();
    let record = interrupted.libraries.pop().unwrap();
    let pending = Creation {
        revision: interrupted.revision,
        record,
    };
    interrupted.save(&data).unwrap();
    write(&data.join(CREATE), &pending).unwrap();
    rejected(Code::Database);
    assert!(data.join(CREATE).is_file());
    fs::remove_file(data.join(CREATE)).unwrap();
    index.save(&data).unwrap();
    paths::write_roots_file(&dir, std::slice::from_ref(&entry)).unwrap();
    let state = launch(&data);
    let service = state.service().unwrap();
    assert_eq!(service.record.library_uid, a);
    assert!(service
        .catalog
        .guard()
        .unwrap()
        .protected_roots(&service.record)
        .unwrap()
        .contains(&entry.path));
    assert!(!dir.join("library.db-shm").exists());
    assert!(fs::read(dir.join("library.db-wal")).unwrap() == wal);
    drop(service);
    drop(state);
    fs::remove_file(&lock).unwrap();
    let active = install(&a);
    paths::write_roots_file(&active, std::slice::from_ref(&entry)).unwrap();
    rejected(Code::PathNotAllowed);
    let mut detached = index.clone();
    let record = detached.libraries.pop().unwrap();
    detached.detached.push(Detached {
        record,
        roots: vec![entry.clone()],
    });
    detached.save(&data).unwrap();
    rejected(Code::PathNotAllowed);
    assert!(!active.join("library.db-shm").exists());
}

#[test]
fn registration_rejects_library_linked_into_default_root_before_migrating() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("configured");
    fs::create_dir(&data).unwrap();
    fs::create_dir(&root).unwrap();
    let path = data.join("library.db");
    let mut db = Connection::open(&path).unwrap();
    migrate::apply_library(&mut db, &data, &migrate::library_migrations()[..21]).unwrap();
    db.close().unwrap();
    let alias = root.join("alias");
    fs::hard_link(&path, &alias).unwrap();
    let original = fs::read(&path).unwrap();
    let state = launch(&data);
    assert_eq!(state.service().err().unwrap().code, Code::PathNotAllowed);
    assert!(fs::read(&alias).unwrap() == original);
    assert!(fs::read(&path).unwrap() == original);
    assert_eq!(fs::read_dir(&data).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
}

#[test]
fn managed_preflight_checks_selected_and_other_library_before_open() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("configured");
    fs::create_dir(&root).unwrap();
    let state = launch(&data);
    let catalog = state.catalog.as_ref().unwrap();
    let uids = [create(catalog), create(catalog)];
    drop(state);
    let index = fs::read(data.join(REGISTRY)).unwrap();
    for uid in &uids {
        let path = data.join(MANAGED).join(uid).join("library.db");
        let original = fs::read(&path).unwrap();
        let alias = root.join("alias");
        fs::hard_link(&path, &alias).unwrap();
        let state = launch(&data);
        assert_eq!(state.service().err().unwrap().code, Code::PathNotAllowed);
        assert!(fs::read(&alias).unwrap() == original);
        assert!(fs::read(&path).unwrap() == original);
        assert_eq!(fs::read(data.join(REGISTRY)).unwrap(), index);
        fs::remove_file(alias).unwrap();
    }
    assert_eq!(launch(&data).service().unwrap().record.library_uid, uids[0]);
}

#[test]
fn fresh_create_and_reopen_by_uid_with_no_default_root() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    assert_eq!(state.service().err().unwrap().code, Code::NotFound);
    assert!(!data.join("library.db").exists());
    let catalog = state.catalog.as_ref().unwrap();
    let first = create(catalog);
    let stale = catalog.create(1, "其他".into(), Preset::Ebook, "book".into(), None);
    assert_eq!(stale.unwrap_err().code, Code::Conflict);
    let second = create(catalog);
    assert_ne!(first, second);
    assert!(!temp.path().join("合成").exists());
    assert_eq!(launch(&data).service().err().unwrap().code, Code::Busy);
    drop(state);
    let state = launch(&data);
    let s = state.service().unwrap();
    assert_eq!(s.record.library_uid, first);
    assert_eq!(s.record.data_generation, 1);
    assert!(s.data_dir.ends_with(Path::new("libraries").join(&first)));
    assert_eq!(
        state.verified_data_dir(),
        Some(data.canonicalize().unwrap().as_path())
    );
    assert!(s.catalog.default_root.is_some() && state.info.library.is_none());
    assert!(s.roots_list().unwrap().is_empty());
    assert!(s.data_dir.join("thumbs.db").is_file());
    assert_eq!(
        s.catalog.detach(3, &first, true).unwrap_err().code,
        Code::Busy
    );
    assert_eq!(
        s.catalog.detach(3, &second, false).unwrap_err().code,
        Code::InvalidArgument
    );
    s.catalog.detach(3, &second, true).unwrap();
    assert!(data
        .join("libraries")
        .join(second)
        .join("library.db")
        .is_file());
}

#[test]
fn concurrent_creates_share_one_revision_and_cannot_steal_the_same_publication() {
    let temp = tempdir().unwrap();
    let state = launch(&temp.path().join("data"));
    let catalog = state.catalog.as_ref().unwrap();
    std::thread::scope(|scope| {
        let tasks = ["A", "B"].map(|name| {
            scope.spawn(move || catalog.create(1, name.into(), Preset::Manga, "book".into(), None))
        });
        let results = tasks.map(|job| job.join().unwrap());
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            results.into_iter().find_map(|r| r.err()).unwrap().code,
            Code::Conflict
        );
    });
    assert_eq!(catalog.revision().unwrap(), 2);
    assert_eq!(catalog.guard().unwrap().libraries.len(), 1);
    assert_eq!(fs::read_dir(catalog.data.join(MANAGED)).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn same_folder_name_across_two_available_windows_volumes() {
    let system = tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let build = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let paths = [system.path(), build.path()].map(|dir| dir.join("same-name"));
    for path in &paths {
        fs::create_dir(path).unwrap();
    }
    let serials = paths
        .each_ref()
        .map(|p| benzi_platform::volume_of(p).unwrap().serial);
    if serials[0] == serials[1] {
        eprintln!("系统临时目录与测试构建目录同卷，仅执行合成挂载点用例");
        return;
    }
    let data = system.path().join("data");
    let state = launch(&data);
    let a = create(state.catalog.as_ref().unwrap());
    let b = create(state.catalog.as_ref().unwrap());
    drop(state);
    for (uid, path) in [a, b].into_iter().zip(&paths) {
        select(&data, &uid);
        let state = launch(&data);
        state
            .service()
            .unwrap()
            .roots_add(AddRootArgs {
                path: path.to_string_lossy().into_owned(),
            })
            .unwrap();
        assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    }
    assert!(launch(&data).service().is_ok());
}

#[test]
fn interrupted_creation_publishes_once_and_last_removal_never_readds() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let first = create(state.catalog.as_ref().unwrap());
    drop(state);
    let index = Registry::load(&data).unwrap().unwrap();
    let op = Creation {
        revision: 1,
        record: index.libraries[0].clone(),
    };
    Registry::initial(None).save(&data).unwrap();
    write(&data.join(CREATE), &op).unwrap();
    for _ in 0..2 {
        let state = launch(&data);
        assert_eq!(state.service().unwrap().record.library_uid, first);
        assert_eq!(state.catalog.as_ref().unwrap().revision().unwrap(), 2);
        assert!(!data.join(CREATE).exists());
    }
    let mut index = index;
    index.startup = Startup::Choose;
    index.save(&data).unwrap();
    let state = launch(&data);
    state
        .catalog
        .as_ref()
        .unwrap()
        .detach(2, &first, true)
        .unwrap();
    drop(state);
    let state = launch(&data);
    assert_eq!(state.service().err().unwrap().code, Code::NotFound);
    let index = Registry::load(&data).unwrap().unwrap();
    assert!(index.libraries.is_empty());
    assert_eq!(index.detached[0].record.library_uid, first);
}

#[test]
fn damaged_registry_wrong_uid_generation_or_missing_db_never_creates_a_replacement() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let uid = create(state.catalog.as_ref().unwrap());
    drop(state);
    let index = Registry::load(&data).unwrap().unwrap();
    let db = data.join(MANAGED).join(&uid).join("library.db");
    let original = fs::read(&db).unwrap();
    let mut forged = serde_json::to_value(&index).unwrap();
    forged["libraries"][0]["layout"] = "other".into();
    for invalid in [b"{".to_vec(), serde_json::to_vec(&forged).unwrap()] {
        fs::write(data.join(REGISTRY), &invalid).unwrap();
        assert!(launch(&data).service().is_err());
        assert_eq!(fs::read(data.join(REGISTRY)).unwrap(), invalid);
        assert_eq!(fs::read(&db).unwrap(), original);
    }
    let mut wrong = index.clone();
    wrong.libraries[0].data_generation += 1;
    wrong.save(&data).unwrap();
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read(&db).unwrap(), original);
    index.save(&data).unwrap();
    let other = temp.path().join("other");
    drop(LibraryDb::open(&other).unwrap());
    fs::copy(other.join("library.db"), &db).unwrap();
    let wrong_bytes = fs::read(&db).unwrap();
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read(&db).unwrap(), wrong_bytes);
    fs::remove_file(&db).unwrap();
    assert!(launch(&data).service().is_err());
    assert!(!db.exists());
}

#[test]
fn legacy_21_and_22_register_in_place_two_roots_and_keep_wal_counts() {
    for version in [21, 22] {
        let temp = tempdir().unwrap();
        let data = temp.path().join("data");
        fs::create_dir(&data).unwrap();
        let path = data.join("library.db");
        let mut db = Connection::open(&path).unwrap();
        migrate::apply_library(&mut db, &data, &migrate::library_migrations()[..version]).unwrap();
        let mounts = temp.path().canonicalize().unwrap();
        db.execute(
            "INSERT INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,100,?1,0)",
            [mounts.to_str().unwrap()],
        )
        .unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
          INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'A','A',0),(2,1,'B','B',0);
          INSERT INTO works(id,title,title_norm,rating,rating_source,notes,created_at,updated_at)
            VALUES(1,'test','test',7,'manual','note',1,1);
          INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
            VALUES(1,1,1,'A','A','folder',0,1,2,1,1,1),(2,1,2,'B','B','folder',0,1,2,1,1,1);
          INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count) VALUES(2,1,3,0,1,1,2);").unwrap();
        let original = registration::inspect(&db).unwrap();
        assert!(fs::metadata(data.join("library.db-wal")).unwrap().len() > 32);
        let committed = fs::read(data.join("library.db-wal")).unwrap();
        #[cfg(windows)]
        assert_eq!(launch(&data).service().err().unwrap().code, Code::Busy);
        // 067 要求先拒绝既有写句柄。关闭夹具写连接时禁用检查点，重启仍须读取 WAL。
        db.set_db_config(
            rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,
            true,
        )
        .unwrap();
        db.close().unwrap();
        assert!(fs::read(data.join("library.db-wal")).unwrap() == committed);
        for _ in 0..2 {
            let state = launch(&data);
            let s = state.service().unwrap();
            assert_eq!(s.record.layout, Layout::Legacy);
            assert_eq!(s.data_dir, data.canonicalize().unwrap());
            assert_eq!(s.record.library_uid, original.normalized_uuid);
            let after = s.db.read(registration::inspect).unwrap();
            let mut expected = original.counts.clone();
            for (table, count) in [
                ("reading_policy", 1),
                ("reading_targets", 0),
                ("reading_choices", 0),
                ("reading_keys", 0),
                ("reading_denials", 0),
                ("reading_blocks", 0),
                ("reading_block_keys", 0),
                ("reading_receipts", 0),
            ] {
                assert!(expected.insert(table.into(), count).is_none());
            }
            assert_eq!(after.counts, expected);
            s.db.read(|c| {
                assert!(c
                    .prepare(
                        "SELECT 1 FROM reading_policy WHERE mode='learning' AND authorized='[]'"
                    )?
                    .exists([])?);
                Ok(())
            })
            .unwrap();
            assert_eq!(after.counts["roots"], 2);
            assert_eq!(after.counts["editions"], 2);
            assert_eq!(after.counts["manual_ratings"], 1);
            assert_eq!(after.counts["reading_sessions"], 1);
            assert_eq!(s.roots_list().unwrap().len(), 2);
            assert_eq!(s.catalog.guard().unwrap().libraries.len(), 1);
        }
        let mut snapshots = fs::read_dir(data.join("registration-snapshots")).unwrap();
        let snapshot = snapshots.next().unwrap().unwrap().path().join("library.db");
        assert!(snapshots.next().is_none());
        assert_eq!(
            registration::inspect(&Connection::open(snapshot).unwrap()).unwrap(),
            original
        );
    }
}

#[cfg(windows)]
#[test]
fn cross_library_duplicate_parents_junction_retained_and_offline_ownership() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let root = temp.path().join("content").join("A");
    let child = root.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("asset"), b"unchanged").unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/d", "/c", "mklink", "/j", "alias", r"content\A"])
        .output()
        .unwrap()
        .status
        .success());
    let state = launch(&data);
    let a = create(state.catalog.as_ref().unwrap());
    let b = create(state.catalog.as_ref().unwrap());
    drop(state);
    let add = |path: &Path| AddRootArgs {
        path: path.to_string_lossy().into_owned(),
    };
    let state = launch(&data);
    state.service().unwrap().roots_add(add(&root)).unwrap();
    drop(state);
    select(&data, &b);
    let state = launch(&data);
    let s = state.service().unwrap();
    for path in [
        &root,
        &child,
        root.parent().unwrap(),
        &temp.path().join("alias"),
        &data,
    ] {
        assert_eq!(
            s.roots_add(add(path)).unwrap_err().code,
            Code::PathNotAllowed
        );
    }
    let mut config = s.backup_settings().unwrap();
    config.directory = child.to_string_lossy().into_owned();
    assert_eq!(
        s.backup_configure(config).unwrap_err().code,
        Code::PathNotAllowed
    );
    s.catalog
        .detach(s.catalog.revision().unwrap(), &a, true)
        .unwrap();
    assert_eq!(
        s.roots_add(add(&root)).unwrap_err().code,
        Code::PathNotAllowed
    );
    let other = temp.path().join("other");
    fs::create_dir(&other).unwrap();
    let offline = Offline;
    let index = s.catalog.guard().unwrap();
    let claim = RegisteredRoot {
        path: other,
        volume_serial: 222,
        rel_path: "other".into(),
    };
    assert_eq!(
        index
            .verify_roots(&b, &[claim], &s.catalog.data, &offline, true)
            .unwrap_err()
            .code,
        Code::LibraryOffline
    );
    assert_eq!(fs::read(child.join("asset")).unwrap(), b"unchanged");
    assert_eq!(fs::read_dir(&child).unwrap().count(), 1);
    drop(index);
    drop(s);
    drop(state);
    assert!(launch(&data).service().is_ok());
    let mut forged = Registry::load(&data).unwrap().unwrap();
    forged.detached[0].roots.clear();
    forged.save(&data).unwrap();
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read(child.join("asset")).unwrap(), b"unchanged");
}

#[test]
fn distinct_volume_identity_same_relative_name_and_unresolved_volume() {
    use benzi_platform::{MountedVolume, MountedVolumes};
    let temp = tempdir().unwrap();
    let roots = ["volume-a", "volume-b"].map(|dir| temp.path().join(dir));
    for mount in &roots {
        fs::create_dir_all(mount.join("same")).unwrap();
    }
    let mut mounted = MountedVolumes {
        volumes: roots
            .iter()
            .enumerate()
            .map(|(n, mount)| MountedVolume {
                mount: mount.clone(),
                serial: n as u32 + 1,
            })
            .collect(),
        skipped: vec![],
    };
    let entry = |i: usize| RegisteredRoot {
        path: roots[i].join("same"),
        volume_serial: i as u32 + 1,
        rel_path: "same".into(),
    };
    ownership::compare(&entry(0), &entry(1), &mounted, true).unwrap();
    mounted.volumes.pop();
    ownership::compare(&entry(0), &entry(1), &mounted, false).unwrap();
    assert_eq!(
        ownership::compare(&entry(0), &entry(1), &mounted, true)
            .unwrap_err()
            .code,
        Code::LibraryOffline
    );
}

#[test]
fn registration_journal_reenters_and_damaged_snapshot_blocks_resume() {
    for damage in [true, false] {
        let temp = tempdir().unwrap();
        let data = temp.path().join("data");
        fs::create_dir(&data).unwrap();
        let mut conn = Connection::open(data.join("library.db")).unwrap();
        migrate::apply_library(&mut conn, &data, &migrate::library_migrations()[..21]).unwrap();
        let before = registration::snapshot(&conn, &data).unwrap();
        let id = before.snapshot_id.as_ref().unwrap();
        let journal = data.join("register-library.json");
        fs::write(
            &journal,
            serde_json::to_vec(&serde_json::json!({
                "before":before, "generation":1, "restoring":false
            }))
            .unwrap(),
        )
        .unwrap();
        drop(conn);
        drop(LibraryDb::open(&data).unwrap());
        let snapshot = data
            .join("registration-snapshots")
            .join(id)
            .join("library.db");
        let alias = temp.path().join("alias");
        fs::hard_link(&snapshot, &alias).unwrap();
        let original = fs::read(&snapshot).unwrap();
        assert!(launch(&data).service().is_err());
        assert!(!data.join(REGISTRY).exists());
        assert!(journal.exists());
        assert!(fs::read(&alias).unwrap() == original);
        fs::remove_file(alias).unwrap();
        if damage {
            fs::write(snapshot, b"bad").unwrap();
            assert!(launch(&data).service().is_err());
            assert!(!data.join(REGISTRY).exists());
            assert!(journal.exists());
        } else {
            let state = launch(&data);
            assert_eq!(
                state.service().unwrap().record.library_uid,
                before.normalized_uuid
            );
            assert_eq!(
                fs::read_dir(data.join("registration-snapshots"))
                    .unwrap()
                    .count(),
                1
            );
            assert!(!journal.exists());
        }
    }
}

#[test]
fn rejected_legacy_uid_manifest_and_partial_assets_leave_source_and_index_untouched() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    fs::create_dir(&data).unwrap();
    for residual in [
        "thumbs.db",
        "ui-prefs.json",
        "library.db-wal",
        crate::backup::PENDING,
    ] {
        let path = data.join(residual);
        fs::write(&path, b"partial").unwrap();
        assert!(launch(&data).service().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"partial");
        assert!(!data.join("library.db").exists());
        assert!(!data.join(REGISTRY).exists());
        fs::remove_file(path).unwrap();
    }
    let root = temp.path().join("empty");
    fs::create_dir(&root).unwrap();
    let primary = data.join("library.db");
    drop(LibraryDb::open(&data).unwrap());
    let bytes = fs::read(&primary).unwrap();
    paths::write_roots_file(
        &data,
        &[RegisteredRoot {
            path: root.clone(),
            rel_path: "empty".into(),
            volume_serial: 777,
        }],
    )
    .unwrap();
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read(&primary).unwrap(), bytes);
    assert!(!data.join(REGISTRY).exists());
    paths::write_roots_file(&data, &[]).unwrap();
    Connection::open(&primary)
        .unwrap()
        .execute(
            "UPDATE local_options SET uid='00000000000000000000000000000000'",
            [],
        )
        .unwrap();
    let bytes = fs::read(&primary).unwrap();
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read(&primary).unwrap(), bytes);
    assert!(!data.join(REGISTRY).exists());
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn junction_redirecting_managed_directory_is_never_used_for_storage() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let content = temp.path().join("content");
    fs::create_dir(&content).unwrap();
    assert!(std::process::Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/d", "/c", "mklink", "/j", r"data\libraries", "content"])
        .output()
        .unwrap()
        .status
        .success());
    let catalog = state.catalog.as_ref().unwrap();
    assert_eq!(
        catalog
            .create(1, "test".into(), Preset::Manga, "book".into(), None)
            .unwrap_err()
            .code,
        Code::PathNotAllowed
    );
    drop(state);
    assert!(launch(&data).service().is_err());
    assert_eq!(fs::read_dir(&content).unwrap().count(), 0);
}

#[test]
fn managed_preferences_reject_filtered_empty_and_foreign_claims_across_real_startup() {
    use benzi_ipc::UiPreferences;
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let catalog = state.catalog.as_ref().unwrap();
    let a = create(catalog);
    let b = create(catalog);
    drop(state);
    let pending = data.join(MANAGED).join(&a).join("ui-prefs.json");
    let own = (format!("benzi.ui.library.{a}.theme"), "dark".to_string());
    let foreign = (format!("benzi.ui.library.{b}.theme"), "light".to_string());
    let foreign_rule = (
        format!("benzi.ui.ruleConfirm.{b}.block.屏蔽"),
        "true".to_string(),
    );
    let empty = UiPreferences { entries: vec![] };
    for entries in [
        vec![foreign.clone()],
        vec![own.clone(), foreign.clone()],
        vec![own.clone(), foreign_rule],
        vec![own.clone(), own.clone()],
        vec![("benzi.ui.unknown".into(), "value".into())],
        vec![("benzi.ui.theme".into(), "legacy".into())],
    ] {
        let input = UiPreferences { entries };
        let bytes = serde_json::to_vec(&input).unwrap();
        fs::write(&pending, &bytes).unwrap();
        let state = launch(&data);
        let service = state.service().unwrap();
        assert_eq!(service.record.library_uid, a);
        assert_eq!(
            service.backup_startup().unwrap_err().code,
            Code::InvalidArgument
        );
        for claimed in [
            input,
            empty.clone(),
            UiPreferences {
                entries: vec![own.clone()],
            },
        ] {
            assert!(service.backup_preferences(claimed).is_err());
            assert_eq!(fs::read(&pending).unwrap(), bytes);
        }
    }
    fs::write(&pending, serde_json::to_vec(&empty).unwrap()).unwrap();
    let state = launch(&data);
    let service = state.service().unwrap();
    assert_eq!(
        service.backup_startup().unwrap().preferences,
        Some(empty.clone())
    );
    assert!(service
        .backup_preferences(UiPreferences {
            entries: vec![foreign]
        })
        .is_err());
    assert!(pending.exists());
    service.backup_preferences(empty).unwrap();
    assert!(!pending.exists());
}

#[test]
fn managed_restore_accepts_known_local_legacy_keys_but_does_not_publish_them() {
    use benzi_ipc::{BackupPath, RestoreBackupArgs, UiPreferences};
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let catalog = state.catalog.as_ref().unwrap();
    let a = create(catalog);
    let b = create(catalog);
    drop(state);
    let state = launch(&data);
    let service = state.service().unwrap();
    let legacy = ("benzi.ui.theme".to_string(), "dark".to_string());
    let input = UiPreferences {
        entries: vec![legacy.clone()],
    };
    service.backup_preferences(input.clone()).unwrap();
    let file = service.backup_create(input.clone()).unwrap();
    let preview = service
        .backup_preview(BackupPath { path: file.path })
        .unwrap();
    let confirm = |preferences| RestoreBackupArgs {
        token: preview.token.clone(),
        preferences,
    };
    let marker = data.join(MANAGED).join(&a).join(crate::backup::PENDING);
    let foreign = (format!("benzi.ui.library.{b}.theme"), "light".to_string());
    let foreign_only = UiPreferences {
        entries: vec![foreign.clone()],
    };
    assert!(service.backup_preferences(foreign_only.clone()).is_err());
    assert!(service.backup_create(foreign_only.clone()).is_err());
    assert!(service
        .fixture_legacy_pending(confirm(foreign_only))
        .is_err());
    let mixed = UiPreferences {
        entries: vec![
            (format!("benzi.ui.library.{a}.theme"), "dark".into()),
            foreign,
        ],
    };
    assert!(service.fixture_legacy_pending(confirm(mixed)).is_err());
    for key in [
        legacy.0.clone(),
        format!("benzi.ui.library.{b}.theme"),
        format!("benzi.ui.ruleConfirm.{b}.block.屏蔽"),
        "benzi.ui.unknown".into(),
    ] {
        let bad = UiPreferences {
            entries: vec![legacy.clone(), (key, "light".into())],
        };
        assert!(service.backup_preferences(bad.clone()).is_err());
        assert!(service.backup_create(bad.clone()).is_err());
        assert_eq!(
            service
                .fixture_legacy_pending(confirm(bad))
                .unwrap_err()
                .code,
            Code::InvalidArgument
        );
        assert!(!marker.exists());
    }
    service.fixture_legacy_pending(confirm(input)).unwrap();
    assert!(marker.exists());
    let before = fs::read_dir(service.backup_settings().unwrap().directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|path| path.to_string_lossy().ends_with("-before-restore.bzbak"))
        .unwrap();
    for path in [&marker, &before] {
        let stage = tempdir().unwrap();
        let manifest = benzi_core::db::backup::prepare(path, stage.path()).unwrap();
        assert_eq!(manifest.library_uid.as_ref(), Some(&a));
        let prefs = load::<UiPreferences>(&stage.path().join("ui-prefs.json"))
            .unwrap()
            .unwrap();
        assert!(prefs.entries.is_empty());
    }
    drop(service);
    drop(state);
    let state = launch(&data);
    let service = state.service().unwrap();
    assert_eq!(service.record.data_generation, 2);
    assert!(service
        .backup_startup()
        .unwrap()
        .preferences
        .unwrap()
        .entries
        .is_empty());
}

#[test]
fn wrong_library_pending_restore_cannot_change_live_data_or_revision() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let state = launch(&data);
    let a = create(state.catalog.as_ref().unwrap());
    let b = create(state.catalog.as_ref().unwrap());
    drop(state);
    let state = launch(&data);
    let prefs = benzi_ipc::UiPreferences {
        entries: vec![
            ("benzi.ui.theme".into(), "legacy".into()),
            (format!("benzi.ui.library.{a}.theme"), "dark".into()),
            (format!("benzi.ui.library.{b}.theme"), "light".into()),
            ("benzi.ui.session".into(), "excluded".into()),
        ],
    };
    let file = state.service().unwrap().backup_create(prefs).unwrap();
    let stage = tempdir().unwrap();
    let package = Path::new(&file.path);
    let manifest = benzi_core::db::backup::prepare(package, stage.path()).unwrap();
    assert_eq!(manifest.library_uid, Some(a.clone()));
    let prefs = load::<benzi_ipc::UiPreferences>(&stage.path().join("ui-prefs.json"))
        .unwrap()
        .unwrap();
    assert_eq!(
        prefs.entries,
        vec![(format!("benzi.ui.library.{a}.theme"), "dark".into())]
    );
    drop(state);
    select(&data, &b);
    let dir = data.join(MANAGED).join(&b);
    let marker = dir.join(crate::backup::PENDING);
    fs::copy(package, &marker).unwrap();
    let original = fs::read(dir.join("library.db")).unwrap();
    let index = Registry::load(&data).unwrap();
    let state = launch(&data);
    assert_eq!(state.service().err().unwrap().code, Code::Conflict);
    assert!(marker.exists());
    assert_eq!(Registry::load(&data).unwrap(), index);
    assert_eq!(fs::read(dir.join("library.db")).unwrap(), original);
}

#[cfg(windows)]
struct Offline;
#[cfg(windows)]
impl VolumeProbe for Offline {
    fn mounted_volumes(
        &self,
    ) -> std::result::Result<benzi_platform::MountedVolumes, benzi_platform::PlatformError> {
        Ok(Default::default())
    }
    fn volume_of(
        &self,
        _: &Path,
    ) -> std::result::Result<benzi_platform::VolumeInfo, benzi_platform::PlatformError> {
        Err(benzi_platform::PlatformError::NotFound)
    }
}
