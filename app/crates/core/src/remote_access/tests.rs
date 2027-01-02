use super::*;
use crate::db::{registration, repo::settings};
use std::{
    fs,
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};
use tempfile::tempdir;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn grant(uid: &str, generation: u64, role: &str) -> Grant {
    Grant {
        library_uid: uid.into(),
        data_generation: generation,
        role: role.into(),
    }
}
fn legacy(db: &LibraryDb) -> String {
    db.write(|tx| {
        remote::set(
            tx,
            remote::Config {
                enabled: true,
                guest_enabled: true,
                password_hash: Some(format!(
                    "pbkdf2$sha256$100000${}${}",
                    "a".repeat(24),
                    "b".repeat(44)
                )),
                ..Default::default()
            },
            1,
        )?;
        remote::create_session(tx, [1; 32], "first", "", None, 1)?;
        remote::create_role_session(tx, [2; 32], "second", "", None, 2, "reader")?;
        remote::create_role_session(tx, [3; 32], "third", "", None, 3, "reader")?;
        registration::identity(tx)
    })
    .unwrap()
}

#[test]
fn trusted_upgrade_cleans_source_once_and_preserves_only_unexpired_original_scope() {
    let d = tempdir().unwrap();
    let db = LibraryDb::open(d.path()).unwrap();
    let uid = legacy(&db);
    let server = db.read(settings::get_meta).unwrap().db_uuid;
    let now = remote::TTL + 2;
    let open = || RemoteAccess::open(d.path(), Some((&db, &uid, 1)), now).unwrap();
    let access = open();
    let g = access.gate().unwrap();
    assert!(g.config().unwrap().enabled);
    assert_eq!(g.server_id().unwrap(), server);
    assert_eq!(g.defaults().unwrap(), vec![grant(&uid, 1, "admin")]);
    assert_eq!(g.list(now).unwrap().len(), 2);
    assert_eq!(
        g.lookup([1; 32], now).unwrap().selected_uid.as_deref(),
        Some(uid.as_str())
    );
    assert!(matches!(
        g.lookup([2; 32], now),
        Err(AccessError::Unauthorized)
    ));
    assert_eq!(
        g.lookup([3; 32], now).unwrap().grants,
        vec![grant(&uid, 1, "reader")]
    );
    assert!(!db.read(remote::get).unwrap().enabled);
    assert!(db.read(|c| remote::list(c, 1)).unwrap().is_empty());
    g.revoke(None).unwrap();
    g.set_grants(None, &[], now).unwrap();
    drop(g);
    drop(access);
    // 模拟全局提交后、旧库清理前中断；恢复旧数据也不再播种。
    legacy(&db);
    let access = open();
    let g = access.gate().unwrap();
    assert!(g.defaults().unwrap().is_empty());
    assert!(g.list(now).unwrap().is_empty());
    assert!(db.read(|c| remote::list(c, 1)).unwrap().is_empty());
}

#[test]
fn untrusted_source_pending_revocation_wrong_generation_and_directory_never_import() {
    let d = tempdir().unwrap();
    let db = LibraryDb::open(d.path()).unwrap();
    let uid = legacy(&db);
    let other = tempdir().unwrap();
    assert!(RemoteAccess::open(other.path(), Some((&db, &uid, 1)), 1).is_err());
    assert!(RemoteAccess::open(d.path(), Some((&db, A, 1)), 1).is_err());
    assert!(RemoteAccess::open(d.path(), Some((&db, &uid, 2)), 1).is_err());
    fs::write(d.path().join("revoking-remote.json"), "{}").unwrap();
    assert!(RemoteAccess::open(d.path(), Some((&db, &uid, 1)), 1).is_err());
    let access = RemoteAccess::open(d.path(), None, 1).unwrap();
    let g = access.gate().unwrap();
    assert!(g.list(1).unwrap().is_empty());
    assert!(g.defaults().unwrap().is_empty());
    assert!(!g.config().unwrap().enabled);
    assert_eq!(db.read(|c| remote::list(c, 1)).unwrap().len(), 3);
}

#[test]
fn missing_partial_or_unpaired_authority_never_reseeds() {
    for missing in ["remote-access.db", "remote-access.json"] {
        let d = tempdir().unwrap();
        let access = RemoteAccess::open(d.path(), None, 0).unwrap();
        drop(access);
        fs::remove_file(d.path().join(missing)).unwrap();
        assert!(RemoteAccess::open_existing(d.path()).is_err());
        assert!(RemoteAccess::open(d.path(), None, 1).is_err());
    }
    let d = tempdir().unwrap();
    assert!(RemoteAccess::open_existing(d.path()).is_err());
    let access = RemoteAccess::open(d.path(), None, 0).unwrap();
    fs::write(d.path().join("remote-access.json"), format!("\"{A}\"")).unwrap();
    assert!(access.gate().is_err());
    drop(access);
    assert!(RemoteAccess::open_existing(d.path()).is_err());
}

#[test]
fn reject_hardlinks_before_open_or_runtime_write() {
    for name in [
        "remote-access.db",
        "remote-access.db-journal",
        "remote-access.json",
    ] {
        let d = tempdir().unwrap();
        let target = d.path().join("fixture");
        fs::write(&target, b"unchanged").unwrap();
        fs::hard_link(&target, d.path().join(name)).unwrap();
        assert!(RemoteAccess::open(d.path(), None, 0).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"unchanged");
    }
    let d = tempdir().unwrap();
    let access = RemoteAccess::open(d.path(), None, 0).unwrap();
    let g = access.gate().unwrap();
    let target = d.path().join("fixture");
    fs::write(&target, b"unchanged").unwrap();
    fs::hard_link(&target, d.path().join("remote-access.db-journal")).unwrap();
    assert!(g.revoke(None).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"unchanged");
}

#[test]
fn no_library_empty_login_scope_legacy_restriction_and_independent_selection() {
    let d = tempdir().unwrap();
    let access = RemoteAccess::open(d.path(), None, 1).unwrap();
    let g = access.gate().unwrap();
    let one = g
        .create_role_session([1; 32], "same", "", None, 1, "admin")
        .unwrap();
    let first = g.lookup([1; 32], 1).unwrap();
    assert!(first.grants.is_empty() && first.selected_uid.is_none());
    let grants = [grant(A, 1, "admin"), grant(B, u64::MAX, "reader")];
    g.set_grants(None, &grants, 1).unwrap();
    let two = g
        .create_role_session([2; 32], "same", "", None, 1, "admin")
        .unwrap();
    let second = g.lookup([2; 32], 1).unwrap();
    assert!(second.selected_uid.is_none());
    assert_ne!(first.epoch, second.epoch);
    assert_eq!(second.grants, grants);
    assert_eq!(one.user_id, two.user_id);
    assert!(g.lookup([1; 32], 1).unwrap().grants.is_empty());
    assert!(matches!(
        {
            g.lookup([2; 32], 1).unwrap();
            g.select(two.id, B, second.epoch)
        },
        Err(AccessError::Conflict)
    ));
    assert!(matches!(
        {
            g.lookup([1; 32], 1).unwrap();
            g.select(one.id, B, first.epoch)
        },
        Err(AccessError::Forbidden)
    ));
    assert!(matches!(
        g.negotiate(two.id),
        Err(AccessError::Unauthorized)
    ));
    g.lookup([2; 32], 1).unwrap();
    let current = g.negotiate(two.id).unwrap();
    let selected = g.select(two.id, B, current.epoch).unwrap();
    assert_eq!(selected.selected_uid.as_deref(), Some(B));
    assert_eq!(selected.epoch, g.negotiate(two.id).unwrap().epoch);
    assert!(matches!(
        g.select(two.id, A, current.epoch),
        Err(AccessError::Conflict)
    ));
    assert!(!g.lookup([1; 32], 1).unwrap().negotiated);
    drop(g);
    drop(access);
    let access = RemoteAccess::open_existing(d.path()).unwrap();
    let g = access.gate().unwrap();
    let resumed = g.lookup([2; 32], 1).unwrap();
    assert!(resumed.negotiated);
    assert_eq!(resumed.epoch, selected.epoch);
    assert_eq!(resumed.selected_uid.as_deref(), Some(B));
    g.remove_library(B).unwrap();
    let removed = g.lookup([2; 32], 1).unwrap();
    assert_ne!(selected.epoch, removed.epoch);
    assert!(removed.selected_uid.is_none());
    assert_eq!(g.defaults().unwrap(), grants[..1]);
    g.set_grants(Some(two.id), &[grant(B, 2, "admin")], 1)
        .unwrap();
    assert!(matches!(
        g.select(two.id, B, selected.epoch),
        Err(AccessError::Conflict)
    ));
}

#[test]
fn reader_ceiling_expiry_logout_device_replacement_and_config_rollback() {
    let d = tempdir().unwrap();
    let access = RemoteAccess::open(d.path(), None, 1).unwrap();
    let g = access.gate().unwrap();
    assert!(g
        .create_role_session([1; 32], "", "", None, 1, "reader")
        .is_err());
    g.save_config(
        remote::Config {
            guest_enabled: true,
            ..Default::default()
        },
        1,
        false,
    )
    .unwrap();
    g.set_grants(None, &[grant(A, 1, "admin")], 1).unwrap();
    let admin = g
        .create_role_session([1; 32], "", "", Some("device"), 1, "admin")
        .unwrap();
    let before = g.revision().unwrap();
    let reader = g
        .create_role_session([2; 32], "", "", Some("device"), 1, "reader")
        .unwrap();
    assert!(g.lookup([1; 32], 2).is_err());
    assert!(g.set_grants(Some(admin.id), &[], 2).is_err());
    assert_ne!(before, g.revision().unwrap());
    let rev = g.revision().unwrap();
    let s = g.lookup([2; 32], remote::TOUCH_INTERVAL_MS + 1).unwrap();
    assert_eq!(g.revision().unwrap(), rev);
    assert_eq!(s.grants, vec![grant(A, 1, "reader")]);
    assert!(g
        .set_grants(
            Some(reader.id),
            &[grant(B, 1, "reader"), grant(B, 2, "admin")],
            2
        )
        .is_err());
    assert!(g
        .save_config(
            remote::Config {
                port: 0,
                ..Default::default()
            },
            2,
            true
        )
        .is_err());
    assert_eq!(g.lookup([2; 32], remote::TTL + 1).unwrap().grants, s.grants);
    assert!(g.lookup([2; 32], remote::TTL * 2 + 1).is_err());
    assert!(g
        .set_grants(Some(reader.id), &[], remote::TTL * 2 + 1)
        .is_err());
    let guest = g
        .create_role_session([3; 32], "", "", None, 1, "reader")
        .unwrap();
    g.save_config(remote::Config::default(), 1, false).unwrap();
    assert!(g.lookup([3; 32], 2).is_err());
    assert!(g.set_grants(Some(guest.id), &[], 2).is_err());
}

#[test]
fn revocation_waits_for_sync_commit_and_blocks_later_requests() {
    let d = tempdir().unwrap();
    let access = Arc::new(RemoteAccess::open(d.path(), None, 1).unwrap());
    let g = access.gate().unwrap();
    let session = g
        .create_role_session([1; 32], "", "", None, 1, "admin")
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let revoke = Arc::clone(&access);
    let worker = thread::spawn(move || {
        tx.send(false).unwrap();
        revoke.gate().unwrap().revoke(Some(session.id)).unwrap();
        tx.send(true).unwrap();
    });
    assert!(!rx.recv().unwrap());
    assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    assert!(g.lookup([1; 32], 1).is_ok());
    drop(g);
    assert!(rx.recv_timeout(Duration::from_secs(2)).unwrap());
    worker.join().unwrap();
    assert!(access.gate().unwrap().lookup([1; 32], 1).is_err());
}

#[test]
fn unknown_authority_cannot_be_adopted_as_new_or_reset() {
    let d = tempdir().unwrap();
    let access = RemoteAccess::open(d.path(), None, 0).unwrap();
    let guard = access.gate().unwrap();
    let instance = guard.instance().to_owned();
    guard.set_grants(None, &[grant(A, 1, "admin")], 0).unwrap();
    drop(guard);
    drop(access);
    assert!(RemoteAccess::open(d.path(), None, 0).is_err());
    let access = RemoteAccess::open_existing(d.path()).unwrap();
    assert_eq!(access.gate().unwrap().instance(), instance);
    drop(access);
    fs::remove_file(d.path().join("remote-access.db")).unwrap();
    fs::remove_file(d.path().join("remote-access.json")).unwrap();
    assert!(RemoteAccess::open_existing(d.path()).is_err());
    let recreated = RemoteAccess::open(d.path(), None, 1).unwrap();
    let g = recreated.gate().unwrap();
    assert_ne!(g.instance(), instance);
    assert!(g.defaults().unwrap().is_empty());
}

#[test]
fn legacy_without_prior_login_does_not_seed_defaults() {
    let d = tempdir().unwrap();
    let db = LibraryDb::open(d.path()).unwrap();
    let uid = db.read(registration::identity).unwrap();
    let access = RemoteAccess::open(d.path(), Some((&db, &uid, 1)), 1).unwrap();
    let g = access.gate().unwrap();
    assert!(g.defaults().unwrap().is_empty());
    g.set_grants(None, &[grant(&uid, 1, "admin")], 1).unwrap();
    let signed = g
        .create_role_session([5; 32], "", "", None, 1, "admin")
        .unwrap();
    assert_eq!(
        g.lookup([5; 32], 1).unwrap().selected_uid.as_ref(),
        Some(&uid)
    );
    g.remove_library(&uid).unwrap();
    g.set_grants(Some(signed.id), &[grant(&uid, 1, "admin")], 1)
        .unwrap();
    assert!(g.lookup([5; 32], 1).unwrap().selected_uid.is_none());
}
