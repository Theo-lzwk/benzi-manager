//! 新命令与旧命令共用确认后受控暂存，旧版标记永不由这些路径产生。
use super::{
    tests::{open, prefs},
    *,
};
use crate::partition::restore;
use benzi_core::{db::partition, volumes::PlatformVolumeProbe};

fn plan(service: &Service, path: &str) -> restore::Restore {
    let preview = service
        .backup_preview(BackupPath { path: path.into() })
        .unwrap();
    let args = RestoreBackupArgs {
        token: preview.token,
        preferences: prefs(),
    };
    let plan = service.backup_plan(args.clone()).unwrap();
    assert!(service.backup_plan(args).is_err());
    plan
}

#[test]
fn changed_package_and_target_reject_confirmation_without_a_pending_file() {
    let tmp = TempDir::new().unwrap();
    let data = tmp.path().join("data");
    let host = open(&data);
    let service = host.service().unwrap();
    let file = service.backup_create(prefs()).unwrap();
    let preview = plan(&service, &file.path);
    let before = fs::read_dir(&data).unwrap().count();
    let blocked = restore::insufficient_space(&data, &preview, &service).unwrap_err();
    assert!(blocked.detail.is_some_and(|s| s.contains("空间")));
    assert_eq!(fs::read_dir(&data).unwrap().count(), before);
    assert!(!data.join(PENDING).exists());
    let package = fs::read(&file.path).unwrap();
    let mut changed = package.clone();
    changed.push(0);
    fs::write(&file.path, &changed).unwrap();
    assert!(restore::confirm(&data, &preview, Some(&service)).is_err());
    fs::write(&file.path, &package).unwrap();
    service
        .set_backup_value("synthetic", "changed".into())
        .unwrap();
    assert!(restore::confirm(&data, &preview, Some(&service)).is_err());
    assert!(!data.join(PENDING).exists());
    assert!(!data
        .join(format!("confirmed-{}.bzbak", preview.operation_id))
        .exists());
    assert_eq!(fs::read(&file.path).unwrap(), package);
}

#[test]
fn same_library_rechecks_fixed_bytes_preserves_preferences_and_creates_a_readable_safety_backup() {
    let temp = TempDir::new().unwrap();
    let data = temp.path().join("data");
    let mut preview;
    let uid;
    {
        let host = open(&data);
        let service = host.service().unwrap();
        uid = service.record.library_uid.clone();
        let file = service.backup_create(prefs()).unwrap();
        service.db.write(|tx|{
            tx.execute("INSERT INTO works(title,title_norm,created_at,updated_at) VALUES('later','later',1,1)",[])?;
            Ok(())
        }).unwrap();
        preview = plan(&service, &file.path);
        restore::confirm(&data, &preview, Some(&service)).unwrap();
        preview.forget_input();
        let before = fs::read_dir(service.backup_settings().unwrap().directory)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|p| p.to_string_lossy().ends_with("-before-restore.bzbak"))
            .unwrap();
        let (dir, _, summary) =
            prepare(&before, &data, service.probe.as_ref(), &service.record).unwrap();
        assert_eq!(summary.works, 1);
        assert_eq!(
            read_json::<UiPreferences>(&dir.path().join(PREFS)).unwrap(),
            prefs()
        );
        fs::remove_file(file.path).unwrap();
        assert!(!data.join(PENDING).exists());
    }
    let fixed = data.join(format!("confirmed-{}.bzbak", preview.operation_id));
    let bytes = fs::read(&fixed).unwrap();
    fs::write(&fixed, b"damaged").unwrap();
    let work = TempDir::new_in(&data).unwrap();
    assert!(restore::stage(
        &preview,
        &data,
        Some(&data),
        work.path(),
        &PlatformVolumeProbe
    )
    .is_err());
    restore::discard(&data, &preview);
    assert_eq!(fs::read(&fixed).unwrap(), b"damaged");
    fs::write(&fixed, &bytes).unwrap();
    let candidate = restore::stage(
        &preview,
        &data,
        Some(&data),
        work.path(),
        &PlatformVolumeProbe,
    )
    .unwrap();
    assert_eq!(candidate.uid, uid);
    assert_eq!(candidate.generation, 2);
    assert_eq!(candidate.counts["works"], 0);
    let result = work.path().join("result");
    partition::verify_candidate(&result, &candidate).unwrap();
    assert_eq!(
        read_json::<UiPreferences>(&result.join(PREFS)).unwrap(),
        UiPreferences {
            entries: vec![(format!("benzi.ui.library.{uid}.theme"), "dark".into())]
        }
    );
    restore::discard(&data, &preview);
    assert!(!fixed.exists());
}

#[test]
fn copy_from_independent_package_requires_no_current_library_and_carries_no_bindings() {
    let temp = TempDir::new().unwrap();
    let data = temp.path().join("data");
    let (file, uid) = {
        let host = open(&temp.path().join("source"));
        let service = host.service().unwrap();
        let file = service.backup_create(prefs()).unwrap();
        (file, service.record.library_uid.clone())
    };
    let host = crate::state::AppState::open_for_window(
        benzi_core::config::AppInfo {
            install_mode: benzi_core::config::InstallMode::Portable,
            data_dir: data.clone(),
            library: None,
            library_readable: false,
            version: "test",
        },
        |_| {},
        std::sync::Arc::new(PlatformVolumeProbe),
        std::time::Instant::now(),
        |_| {},
        |_, _| {},
    );
    let catalog = host.catalog.as_ref().unwrap();
    let index = catalog.guard().unwrap().clone();
    assert!(index.selected().unwrap().is_none());
    let (preview, summary) = restore::preview(
        catalog,
        &index,
        None,
        Path::new(&file.path),
        Some("独立副本"),
    )
    .unwrap();
    assert_eq!(summary.original_uid.as_ref(), Some(&uid));
    restore::confirm(&data, &preview, None).unwrap();
    let work = TempDir::new_in(&data).unwrap();
    let result = restore::stage(&preview, &data, None, work.path(), &PlatformVolumeProbe).unwrap();
    assert_ne!(result.uid, uid);
    assert_eq!(result.generation, 1);
    let output = work.path().join("result");
    partition::verify_candidate(&output, &result).unwrap();
    assert!(!output.join(PREFS).exists());
    assert!(!output.join("thumbs.db").exists());
    assert_eq!(result.counts["jobs"], 0);
    assert_eq!(result.counts["remote_sessions"], 0);
    restore::discard(&data, &preview);
}

#[test]
fn unowned_package_rejects_scoped_keys_and_managed_target_rekeys_known_legacy_values() {
    let mut target = crate::registry::Record::legacy("e".repeat(32), 3);
    target.layout = crate::registry::Layout::Managed;
    let valid = package_preferences(&prefs(), Some(&target), None, 21)
        .unwrap()
        .unwrap();
    assert_eq!(
        valid.entries[0].0,
        format!("benzi.ui.library.{}.theme", target.library_uid)
    );
    assert!(package_preferences(&valid, Some(&target), None, 21).is_err());
    assert!(package_preferences(&valid, None, None, 21).is_err());
    assert!(package_preferences(&prefs(), None, None, 21)
        .unwrap()
        .is_none());
}

#[test]
fn legacy_device_preferences_do_not_clear_local_values_or_accept_foreign_keys() {
    let target = crate::registry::Record::legacy("e".repeat(32), 1);
    let uid = Some(target.library_uid.as_str());
    let mut global = UiPreferences {
        entries: vec![
            ("benzi.ui.app.autoCheckUpdate".into(), "false".into()),
            ("benzi.ui.reader.copyDir".into(), "ignored".into()),
            ("benzi.ui.sidebar.groups".into(), "{}".into()),
            ("benzi.ui.edition.confirmDelete".into(), "false".into()),
        ],
    };
    let empty = UiPreferences { entries: vec![] };
    for (version, id) in [(21, None), (22, uid)] {
        assert!(package_preferences(&global, Some(&target), id, version)
            .unwrap()
            .is_none());
        assert!(package_preferences(&global, None, id, version)
            .unwrap()
            .is_none());
        assert_eq!(
            package_preferences(&empty, Some(&target), id, version).unwrap(),
            Some(empty.clone())
        );
    }
    assert!(package_preferences(&global, Some(&target), uid, 23).is_err());
    global.entries.extend(prefs().entries);
    let filtered = package_preferences(&global, Some(&target), uid, 22)
        .unwrap()
        .unwrap();
    assert_eq!(
        filtered.entries,
        vec![(
            format!("benzi.ui.library.{}.theme", target.library_uid),
            "dark".into()
        )]
    );
    for key in [
        "benzi.ui.app.autoCheckUpdate".into(),
        "benzi.ui.app.unknown".into(),
        "beni.invalid".into(),
        format!("benzi.ui.library.{}.theme", "f".repeat(32)),
        format!("benzi.ui.library.{}.theme", target.library_uid),
        format!("benzi.ui.ruleConfirm.{}.map.修改分类", "f".repeat(32)),
    ] {
        let mut bad = global.clone();
        bad.entries.push((key, "bad".into()));
        assert!(package_preferences(&bad, Some(&target), uid, 22).is_err());
        assert!(package_preferences(&bad, None, uid, 22).is_err());
    }
}

#[cfg(windows)]
#[test]
fn removed_root_is_protected_before_mkdir_and_both_restore_previews_retry_safely() {
    let temp = TempDir::new().unwrap();
    let data = temp.path().join("data");
    let host = open(&data);
    let s = host.service().unwrap();
    let root = temp.path().join("former");
    fs::create_dir(&root).unwrap();
    let entry = s
        .roots_add(benzi_ipc::AddRootArgs {
            path: paths::display_path(&root),
        })
        .unwrap();
    let original = s.backup_create(prefs()).unwrap();
    let roots = s.catalog.guard().unwrap().menu_roots(&s.record).unwrap();
    s.remove_root(benzi_core::db::repo::RootId(entry.id.0), || {})
        .unwrap();
    // 尚未启动调度器的合成夹具。模拟排队的扫描、清理已由用户取消。
    s.db.write(|tx| {
        tx.execute("UPDATE jobs SET state='cancelled' WHERE state='queued'", [])?;
        Ok(())
    })
    .unwrap();
    let safe = s.backup_settings().unwrap();
    let index = s.catalog.guard().unwrap().clone();
    let inspect = || {
        restore::preview(
            &s.catalog,
            &index,
            Some(&s),
            Path::new(&original.path),
            None,
        )
    };
    let legacy = || {
        s.backup_preview(BackupPath {
            path: original.path.clone(),
        })
    };
    let path = root.join("nested").join("backups");
    let mut conflict = safe.clone();
    conflict.directory = paths::display_path(&path);
    s.backup_configure(conflict).unwrap();
    assert_eq!(
        inspect().err().unwrap().code,
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    assert_eq!(
        legacy().unwrap_err().code,
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    assert_eq!(
        s.save_before_restore(Some(&prefs().entries), &roots)
            .unwrap_err()
            .code,
        benzi_ipc::ErrorCode::PathNotAllowed
    );
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert!(!data.join(PENDING).exists());
    s.backup_configure(safe).unwrap();
    s.backup_preferences(prefs()).unwrap();
    let plan = inspect().unwrap().0;
    legacy().unwrap();
    restore::confirm(&data, &plan, Some(&s)).unwrap();
    restore::discard(&data, &plan);
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[cfg(windows)]
#[test]
fn reservation_blocks_other_library_writes_and_rotation_through_shutdown() {
    let temp = TempDir::new().unwrap();
    let (host, other) = crate::state::selection_tests::pair(temp.path());
    let first = host.service().unwrap();
    let root = temp.path().join("future");
    let folder = root.join("old");
    fs::create_dir_all(&folder).unwrap();
    let (mount, rel_path) = benzi_platform::split_volume_path(&root).unwrap();
    let roots = [RegisteredRoot {
        path: root.clone(),
        volume_serial: benzi_platform::volume_of(&mount).unwrap().serial,
        rel_path,
    }];
    let mut settings = first.backup_settings().unwrap();
    settings.directory = paths::display_path(&folder);
    settings.interval_days = 1;
    settings.keep = 1;
    first.backup_configure(settings).unwrap();
    first.backup_preferences(prefs()).unwrap();
    first.auto_backup().unwrap();
    first.set_backup_value(LAST, "0".into()).unwrap();
    let existing = fs::read_dir(&folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let bytes = fs::read(&existing).unwrap();
    let blocked = || {
        for code in [
            first.backup_create(prefs()).unwrap_err().code,
            first.auto_backup().unwrap_err().code,
        ] {
            assert_eq!(code, benzi_ipc::ErrorCode::PathNotAllowed);
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        assert_eq!(fs::read(&existing).unwrap(), bytes);
    };
    {
        let _reservation = other.catalog.reserve_backup_roots(&roots).unwrap();
        assert!(first.catalog.reserve_backup_roots(&roots).is_err());
        blocked();
    }
    first.check_backup_location(&[]).unwrap();
    other.catalog.reserve_backup_roots(&roots).unwrap().commit();
    blocked();
    host.shutdown();
}

#[test]
fn management_restore_needs_synced_preferences_and_keeps_them_in_the_safety_backup() {
    let temp = TempDir::new().unwrap();
    let data = temp.path().join("data");
    let host = open(&data);
    let service = host.service().unwrap();
    let file = service
        .backup_create(UiPreferences { entries: vec![] })
        .unwrap();
    let index = service.catalog.guard().unwrap().clone();
    let inspect = || {
        restore::preview(
            &service.catalog,
            &index,
            Some(&service),
            Path::new(&file.path),
            None,
        )
        .unwrap()
        .0
    };
    assert!(restore::confirm(&data, &inspect(), Some(&service)).is_err());
    let saved = UiPreferences {
        entries: vec![(
            format!("benzi.ui.library.{}.accent", service.record.library_uid),
            "blue".into(),
        )],
    };
    service.backup_preferences(saved.clone()).unwrap();
    let plan = inspect();
    restore::confirm(&data, &plan, Some(&service)).unwrap();
    let before = fs::read_dir(service.backup_settings().unwrap().directory)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.to_string_lossy().ends_with("-before-restore.bzbak"))
        .unwrap();
    let (dir, _, _) = prepare(&before, &data, service.probe.as_ref(), &service.record).unwrap();
    assert_eq!(
        read_json::<UiPreferences>(&dir.path().join(PREFS)).unwrap(),
        saved
    );
    restore::discard(&data, &plan);
}

#[cfg(windows)]
#[test]
fn legacy_pending_process_exit_always_preserves_one_complete_generation() {
    use crate::{
        partition::{self as operation, tests::process},
        registry::Registry,
    };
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
        let temp = TempDir::new().unwrap();
        let data = paths::resolve(&temp.path().join("data")).unwrap();
        let uid = {
            let host = open(&data);
            let service = host.service().unwrap();
            let mut settings = service.backup_settings().unwrap();
            settings.thumbnails = true;
            service.backup_configure(settings).unwrap();
            tests::queue_restore(&service);
            service.db.write(|tx|{
                tx.execute_batch("INSERT INTO works(title,title_norm,created_at,updated_at) VALUES('late','late',1,1);
                  INSERT INTO remote_sessions(token_hash,device_name,created_at,last_seen_at,expires_at)
                  VALUES(zeroblob(32),'test',1,2,3);")?;
                Ok(())
            }).unwrap();
            service.record.library_uid.clone()
        };
        let package = fs::read(data.join(PENDING)).unwrap();
        process(&data, point);
        let id = operation::status(&data).unwrap().unwrap().operation_id;
        let published = matches!(point, "after_replace" | "published" | "completed" | "");
        for _ in 0..2 {
            process(&data, "");
            let status = operation::status(&data).unwrap().unwrap();
            assert_eq!(status.operation_id, id, "{point}");
            assert_eq!(
                status.phase,
                if published { "completed" } else { "failed" },
                "{point}"
            );
            assert!(!data.join(PENDING).exists(), "{point}");
            let index = Registry::load(&data).unwrap().unwrap();
            let record = index.selected().unwrap().unwrap();
            assert_eq!(record.library_uid, uid);
            assert_eq!(record.data_generation, if published { 2 } else { 1 });
            let dir = record.directory(&data).unwrap();
            assert_eq!(dir.join(PREFS).is_file(), published);
            assert!(dir.join("thumbs.db").is_file());
            paths::inspect_source(&dir, |db| {
                for table in ["works", "remote_sessions"] {
                    assert_eq!(
                        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                            .get::<_, u64>(0))
                            .unwrap(),
                        u64::from(!published),
                        "{point}"
                    );
                }
                Ok(())
            })
            .unwrap();
            let kept = if published {
                data.join(operation::OPERATIONS)
                    .join(&id)
                    .join("legacy.bzbak")
            } else {
                data.join(format!("failed-{id}.bzbak"))
            };
            assert!(package == fs::read(&kept).unwrap(), "{point}");
        }
    }
}
