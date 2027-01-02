//! 使用真实子进程退出，不能依赖 Drop 或连接回滚掩盖中断。
#![cfg(windows)]
use super::*;
use crate::libraries;
use benzi_core::{db::LibraryDb, volumes::PlatformVolumeProbe};
use rusqlite::{params, Connection};
use std::{process::Command, time::Instant};

const PROBE: PlatformVolumeProbe = PlatformVolumeProbe;

fn setup(temp: &Path) -> (PathBuf, Registry, Plan) {
    // 模拟宿主启动时的路径规范化，Windows 的临时目录可能含 8.3 短名。
    let data = paths::resolve(&temp.join("data")).unwrap();
    drop(LibraryDb::open(&data).unwrap());
    let db = Connection::open(data.join("library.db")).unwrap();
    for id in 1..=2 {
        let path = temp.join(format!("root{id}"));
        fs::create_dir(&path).unwrap();
        fs::write(path.join("marker"), b"unchanged").unwrap();
        let (mount, rel) = benzi_platform::split_volume_path(&path).unwrap();
        let serial = benzi_platform::volume_of(&mount).unwrap().serial;
        db.execute(
            "INSERT OR IGNORE INTO volumes(id,serial,last_mount,last_seen_at) VALUES(1,?1,?2,1)",
            params![serial, mount.to_str().unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(?1,1,?2,?2,1)",
            params![id, rel],
        )
        .unwrap();
    }
    db.execute_batch("
        INSERT INTO scan_runs(id,root_id,mode,status,threads,started_at) VALUES(1,1,'full','ok',1,1),(2,2,'full','ok',1,1);
        INSERT INTO works(id,title,title_norm,notes,created_at,updated_at) VALUES(1,'同作','shared','手改',1,1);
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,fp,status,added_at,updated_at,seen_scan_id) VALUES
        (1,1,1,'left','left','folder',10,1,8,zeroblob(16),'ok',1,1,1),
        (2,1,2,'right','right','folder',20,1,9,zeroblob(16),'ok',1,1,2);
        INSERT INTO progress VALUES(1,5,8,11),(2,2,9,12);
        INSERT INTO remote_sessions(id,token_hash,device_name,created_at,last_seen_at,expires_at)
        VALUES(1,zeroblob(32),'device',1,2,3);").unwrap();
    drop(db);
    let (index, opened) = libraries::open(&data, None, &PROBE, &|_, _| {}).unwrap();
    drop(opened);
    let binding = index
        .binding(&index.selected().unwrap().unwrap().library_uid)
        .unwrap();
    let preview = paths::inspect_source(&data, |db| {
        partition::preview(db, &binding, &[2]).map_err(database)
    })
    .unwrap();
    let decisions = preview
        .details()
        .conflicts
        .iter()
        .map(|c| Decision {
            key: c.key.clone(),
            choice: c.allowed[0],
        })
        .collect();
    let plan = Plan::Split {
        preview: Box::new(preview),
        decisions,
        name: "新库".into(),
    };
    let pending = schedule(&data, &index, &plan).unwrap();
    assert_eq!(pending.phase, "pending");
    assert!(schedule(&data, &index, &plan).is_err());
    (data, index, plan)
}

fn boot(data: &Path) -> Result<()> {
    let first = libraries::preflight(data, &PROBE)?;
    let _lock = paths::lock(data)?;
    let index = libraries::preflight(data, &PROBE)?;
    assert_eq!(first, index);
    let index = startup(data, None, &PROBE, index)?;
    libraries::open(data, index, &PROBE, &|_, _| {}).map(drop)
}

#[test]
fn child() {
    if let Some(dir) = std::env::var_os("BENZI_TEST_PARTITION_DIR") {
        boot(Path::new(&dir)).unwrap();
    }
}

pub(crate) fn process(data: &Path, point: &str) {
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "partition::tests::child", "--nocapture"])
        .env_remove("BENZI_LIBRARY")
        .env_remove("BENZI_DATA_DIR")
        .env("BENZI_TEST_PARTITION_DIR", data)
        .env("BENZI_TEST_PARTITION_CRASH", point)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(if point.is_empty() { 0 } else { 77 }),
        "{point} {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn assert_counts(dir: &Path, counts: [i64; 3]) {
    assert!(matches!(
        registry::load(&dir.join("roots.json")).unwrap(),
        Some(paths::RootPaths::Versioned {
            format_version: 1,
            roots: Some(_)
        })
    ));
    paths::inspect_source(dir, |conn| {
        for (sql, n) in [
            "SELECT count(*) FROM editions",
            "SELECT count(*) FROM remote_sessions",
            "SELECT count(*) FROM progress",
        ]
        .into_iter()
        .zip(counts)
        {
            assert_eq!(conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap(), n);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn forced_exit_before_and_after_pointer_never_replays() {
    for point in [
        "prepared",
        "staged",
        "installing",
        "placed_one",
        "verified",
        "before_replace",
        "after_replace",
        "published",
        "completed",
        "",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (data, before, plan) = setup(tmp.path());
        let Plan::Split { preview, .. } = &plan else {
            panic!()
        };
        process(&data, point);
        let start = Instant::now();
        process(&data, "");
        let elapsed = start.elapsed();
        let once = Registry::load(&data).unwrap().unwrap();
        let result = status(&data).unwrap().unwrap();
        process(&data, "");
        assert_eq!(Registry::load(&data).unwrap().as_ref(), Some(&once));
        assert_eq!(status(&data).unwrap().as_ref(), Some(&result));
        assert_eq!(result.operation_id, plan.id());
        assert_counts(&data, [2, 1, 2]);
        if matches!(point, "after_replace" | "published" | "completed" | "") {
            assert_eq!(result.phase, "completed", "{result:?}");
            assert_eq!(once.revision, before.revision + 1);
            for part in [&preview.details().retained, &preview.details().moved] {
                let record = once.find(&part.uid).unwrap();
                assert_eq!(record.data_generation, part.generation);
                let dir = record.directory(&data).unwrap();
                assert_counts(&dir, [1, 0, 1]);
                assert!(!dir.join("registration-snapshots").exists());
            }
        } else {
            assert_eq!(once, before);
            assert_eq!(result.phase, "failed");
        }
        for id in 1..=2 {
            assert_eq!(
                fs::read(tmp.path().join(format!("root{id}/marker"))).unwrap(),
                b"unchanged"
            );
        }
        eprintln!("中断位置 {point}，首次重启 {elapsed:?}");
    }
}

#[test]
fn changed_preview_and_offline_root_do_not_publish() {
    for offline in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (data, index, _) = setup(tmp.path());
        if offline {
            fs::rename(tmp.path().join("root1"), tmp.path().join("offline")).unwrap();
        } else {
            Connection::open(data.join("library.db"))
                .unwrap()
                .execute("UPDATE works SET notes='changed'", [])
                .unwrap();
        }
        boot(&data).unwrap();
        assert_eq!(status(&data).unwrap().unwrap().phase, "failed");
        assert_eq!(Registry::load(&data).unwrap().unwrap(), index);
    }
}

#[test]
fn damaged_result_and_missing_snapshot_block_reentry() {
    for path in ["roots.json", "library.db", "registration-snapshots"] {
        let tmp = tempfile::tempdir().unwrap();
        let (data, _, plan) = setup(tmp.path());
        process(&data, "after_replace");
        let target = if path == "registration-snapshots" {
            data.join(OPERATIONS).join(plan.id()).join(path)
        } else {
            data.join("generations").join(plan.id()).join(path)
        };
        fs::rename(&target, target.with_extension("missing")).unwrap();
        assert!(boot(&data).is_err());
    }
}

#[test]
fn pointer_replay_retired_links_and_unregistered_generation_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, _, plan) = setup(tmp.path());
    let pending = fs::read(data.join(JOURNAL)).unwrap();
    process(&data, "after_replace");
    fs::rename(tmp.path().join("root2"), tmp.path().join("offline")).unwrap();
    boot(&data).unwrap(); // 已发布时掉盘允许继续访问本地索引
    let result = fs::read(data.join(JOURNAL)).unwrap();
    let index = fs::read(data.join("registry.json")).unwrap();
    fs::write(data.join(JOURNAL), pending).unwrap();
    assert!(boot(&data).is_err());
    fs::write(data.join(JOURNAL), result).unwrap();
    let alias = tmp.path().join("alias");
    for db in [
        data.join("library.db"),
        data.join("generations").join(plan.id()).join("library.db"),
    ] {
        fs::hard_link(db, &alias).unwrap();
        assert!(boot(&data).is_err());
        fs::remove_file(&alias).unwrap();
    }
    fs::create_dir(data.join("generations").join("unexpected")).unwrap();
    assert!(boot(&data).is_err());
    assert_eq!(fs::read(data.join("registry.json")).unwrap(), index);
}

#[test]
fn snapshot_with_matching_counts_but_changed_notes_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, _, plan) = setup(tmp.path());
    process(&data, "before_replace");
    let snapshots = data
        .join(OPERATIONS)
        .join(plan.id())
        .join("registration-snapshots");
    let path = fs::read_dir(snapshots)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("library.db");
    Connection::open(path)
        .unwrap()
        .execute("UPDATE works SET notes='other'", [])
        .unwrap();
    assert!(boot(&data).is_err());
}

#[test]
fn root_transaction_and_rebuild_never_allow_old_array_reader() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, index, _) = setup(tmp.path());
    fs::remove_file(data.join(JOURNAL)).unwrap();
    let marker = data.join("roots.json");
    let reject_old = || {
        let bytes = fs::read(&marker).unwrap();
        assert!(serde_json::from_slice::<Vec<paths::RegisteredRoot>>(&bytes).is_err());
        assert!(serde_json::from_slice::<Vec<PathBuf>>(&bytes).is_err());
    };
    reject_old();
    let roots = index
        .selected()
        .unwrap()
        .unwrap()
        .read_roots(&data, &PROBE)
        .unwrap();
    let mut manifest = paths::RootsManifest::new(roots.clone());
    manifest.invalidate(&data).unwrap();
    reject_old();
    boot(&data).unwrap();
    reject_old();
    assert_eq!(
        serde_json::from_slice::<Vec<paths::RegisteredRoot>>(
            &manifest.backup_roots(&data).unwrap()
        )
        .unwrap(),
        roots
    );
    fs::write(&marker, br#"{"formatVersion":2,"roots":[]}"#).unwrap();
    assert!(boot(&data).is_err());
}

#[test]
fn choose_rebuilds_guard_for_retired_detached_and_available_layouts() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, _, plan) = setup(tmp.path());
    boot(&data).unwrap();
    let Plan::Split { preview, .. } = plan else {
        panic!()
    };
    let moved = &preview.details().moved.uid;
    let index = Registry::load(&data).unwrap().unwrap();
    let retained = index.selected().unwrap().unwrap().directory(&data).unwrap();
    let added = index.find(moved).unwrap().directory(&data).unwrap();
    let catalog = registry::Catalog::new(
        data.clone(),
        index,
        std::sync::Arc::new(PROBE),
        paths::lock(&data).unwrap(),
        None,
    );
    catalog
        .edit(
            catalog.revision().unwrap(),
            benzi_ipc::LibraryEdit::Startup(benzi_ipc::LibraryStartup::Choose),
        )
        .unwrap();
    catalog
        .detach(catalog.revision().unwrap(), moved, true)
        .unwrap();
    drop(catalog);
    let dirs = [&data, &retained, &added];
    for kind in 0..3 {
        for dir in dirs {
            let file = dir.join("roots.json");
            let paths::RootPaths::Versioned {
                format_version: 1,
                roots: Some(roots),
            } = registry::load(&file).unwrap().unwrap()
            else {
                panic!()
            };
            match kind {
                0 => fs::remove_file(file).unwrap(),
                1 => registry::write(&file, &roots).unwrap(),
                _ => paths::RootsManifest::new(roots).invalidate(dir).unwrap(),
            }
        }
        boot(&data).unwrap();
        assert!(Registry::load(&data)
            .unwrap()
            .unwrap()
            .selected()
            .unwrap()
            .is_none());
        assert_counts(&data, [2, 1, 2]);
        assert_counts(&retained, [1, 0, 1]);
        assert_counts(&added, [1, 0, 1]);
    }
}

#[test]
fn first_install_crashes_and_missing_guard_recover_without_claiming_strangers() {
    for point in ["initial_marker", "initial_registry"] {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path();
        process(data, point);
        let marker = data.join("roots.json");
        let bytes = fs::read(&marker).unwrap();
        assert!(matches!(
            serde_json::from_slice(&bytes).unwrap(),
            paths::RootPaths::Initializing {
                format_version: 1,
                initializing: true,
                ..
            }
        ));
        assert!(serde_json::from_slice::<Vec<paths::RegisteredRoot>>(&bytes).is_err());
        assert_eq!(
            data.join("registry.json").exists(),
            point == "initial_registry"
        );
        let stranger = data.join("unrelated");
        fs::write(&stranger, b"keep").unwrap();
        assert!(boot(data).is_err());
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert_eq!(fs::read(&stranger).unwrap(), b"keep");
        fs::remove_file(stranger).unwrap();
        for _ in 0..2 {
            process(data, "");
            assert_eq!(Registry::load(data).unwrap(), Some(Registry::initial(None)));
            assert!(
                matches!(registry::load(&marker).unwrap(),Some(paths::RootPaths::Versioned{format_version:1,roots:Some(roots)}) if roots.is_empty())
            );
            assert!(!data.join("library.db").exists());
            fs::remove_file(&marker).unwrap();
        }
    }
    for invalid in [
        "[]",
        r#"{"formatVersion":1,"roots":[]}"#,
        r#"{"formatVersion":1,"initializing":false,"roots":[]}"#,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("roots.json");
        fs::write(&marker, invalid).unwrap();
        assert!(boot(temp.path()).is_err());
        assert!(!temp.path().join("registry.json").exists());
        assert_eq!(fs::read_to_string(marker).unwrap(), invalid);
    }
}

fn archived(data: &Path, plan: &Plan) -> PathBuf {
    let dir = data
        .join(OPERATIONS)
        .join(plan.id())
        .join("registration-snapshots");
    fs::read_dir(dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("library.db")
}

#[test]
fn finished_archive_survives_receipt_replacement_and_rejects_same_counts() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, _, plan) = setup(tmp.path());
    boot(&data).unwrap();
    let snapshot = archived(&data, &plan);
    let bytes = fs::read(&snapshot).unwrap();
    let pointer = data.join("registry.json");
    let index = fs::read(&pointer).unwrap();
    let mut unsigned: serde_json::Value = serde_json::from_slice(&index).unwrap();
    unsigned["history"][0]
        .as_object_mut()
        .unwrap()
        .remove("snapshotRevision")
        .unwrap();
    fs::write(&pointer, serde_json::to_vec(&unsigned).unwrap()).unwrap();
    assert!(boot(&data).is_err());
    fs::write(&pointer, &index).unwrap();
    let receipt = Journal::Finished(Status {
        operation_id: "f".repeat(32),
        phase: "failed".into(),
        message: "后续未完成".into(),
        source_uid: None,
        new_uid: None,
    });
    registry::write(&data.join(JOURNAL), &receipt).unwrap();
    let started = Instant::now();
    boot(&data).unwrap();
    eprintln!("完成后带历史快照重开 {:?}", started.elapsed());
    for replace in [false, true] {
        let path = if replace {
            tmp.path().join("replacement.db")
        } else {
            snapshot.clone()
        };
        fs::write(&path, &bytes).unwrap();
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE works SET notes='替换'", [])
            .unwrap();
        if replace {
            fs::copy(&path, &snapshot).unwrap();
        }
        assert!(boot(&data).is_err());
        assert_eq!(fs::read(&pointer).unwrap(), index);
        assert_eq!(read(&data).unwrap().as_ref(), Some(&receipt));
    }
    fs::write(&snapshot, bytes).unwrap();
    boot(&data).unwrap();
}

#[test]
fn interrupted_reclamation_preserves_source_and_rollback_material() {
    for interrupted in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (data, index, plan) = setup(tmp.path());
        process(&data, "before_replace");
        let work = data.join(OPERATIONS).join(plan.id());
        let snapshot = archived(&data, &plan);
        let before = fs::read(&snapshot).unwrap();
        if interrupted {
            process(&data, "cleanup");
        }
        process(&data, "");
        process(&data, "");
        assert_eq!(status(&data).unwrap().unwrap().phase, "failed");
        assert_eq!(Registry::load(&data).unwrap(), Some(index));
        assert_eq!(fs::read(snapshot).unwrap(), before);
        assert_counts(&data, [2, 1, 2]);
        if !interrupted {
            for side in ["retained", "moved"] {
                assert!(!work.join(side).exists());
            }
        }
    }
}

#[test]
fn unknown_and_changed_candidate_files_are_never_cleaned() {
    for name in ["unknown", "roots.json", "ui-prefs.json", "thumbs.db"] {
        let tmp = tempfile::tempdir().unwrap();
        let (data, _, plan) = setup(tmp.path());
        process(&data, "staged");
        let dir = data.join(OPERATIONS).join(plan.id()).join("moved");
        let stranger = dir.join(name);
        fs::write(&stranger, b"keep").unwrap();
        assert!(boot(&data).is_err());
        assert_eq!(fs::read(stranger).unwrap(), b"keep");
        assert!(dir.join("library.db").is_file());
        assert_counts(&data, [2, 1, 2]);
    }
}
