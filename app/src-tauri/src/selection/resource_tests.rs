//! 从生产启动、实际库请求和协议桥开始，复用同一套双库夹具。
use super::*;
use crate::{events::Event, protocol};
use benzi_core::db::repo::{settings, thumbs, EditionId};
use benzi_ipc::{AddRootArgs, LibraryContext, WorkId};
use std::time::Duration;
use tauri::http;

fn choose(host: &AppState, uid: &str) -> Context {
    let window = host.desktop().unwrap();
    let id = window
        .begin(MAIN, window.context(MAIN).unwrap().as_ref(), uid)
        .unwrap();
    window.prepare(MAIN, id, host).unwrap();
    window.commit(MAIN, id).unwrap()
}

#[test]
fn wire_context_is_canonical_and_survives_large_serials() {
    let context = Context {
        library_uid: "a".repeat(32),
        data_generation: u64::MAX,
        selection_epoch: u64::MAX - 1,
    };
    let good = LibraryContext::from(&context);
    assert_eq!(Context::try_from(good.clone()).unwrap(), context);
    for serial in [
        "",
        "0",
        "01",
        "-1",
        "+1",
        " 1",
        "1.0",
        "18446744073709551616",
    ] {
        for generation in [false, true] {
            let mut wrong = good.clone();
            if generation {
                wrong.data_generation = serial.into()
            } else {
                wrong.selection_epoch = serial.into()
            }
            fails(Context::try_from(wrong), Code::InvalidArgument);
        }
    }
    for uid in [
        "A".repeat(32),
        "g".repeat(32),
        "0".repeat(31),
        "0".repeat(33),
    ] {
        fails(
            Context::try_from(LibraryContext {
                library_uid: uid,
                ..good.clone()
            }),
            Code::InvalidArgument,
        );
    }
}

fn image(service: &Service, root: &Path, color: [u8; 3]) -> (String, Vec<u8>) {
    let mut bytes = vec![0; 58];
    bytes[0..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, 58_u32),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 0x180001),
        (34, 4),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes[54..57].copy_from_slice(&color);
    let folder = root.join("book");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("0.bmp"), &bytes).unwrap();
    if let Ok(scheduler) = service.scheduler() {
        scheduler.set_paused(true);
    }
    let added = service
        .roots_add(AddRootArgs {
            path: root.to_string_lossy().into_owned(),
        })
        .unwrap();
    assert_eq!(added.id.0, 1);
    service.db.write(|tx| {
        tx.execute_batch("INSERT INTO editions(id, work_id, root_id, rel_path, name, format, size_bytes, mtime_ns, page_count, added_at, updated_at, seen_scan_id)
        VALUES(1,1,1,'book','Synthetic','folder',58,0,1,0,0,0)")?;
        Ok(())
    }).unwrap();
    let (edition, _) = service.edition_now(EditionId(1)).unwrap().unwrap();
    let rev = crate::dto::rev(
        &edition.file,
        edition.fingerprint,
        &service.db.read(settings::get).unwrap(),
    );
    let cover = thumbs::Cover {
        rev: rev.clone(),
        bytes: bytes.clone(),
    };
    service
        .thumbs
        .write(move |tx| {
            thumbs::put(
                tx,
                &thumbs::NewCover {
                    edition_id: EditionId(1),
                    cover,
                    page_index: 0,
                    width: 1,
                    height: 1,
                    created_at: 0,
                },
            )
        })
        .unwrap();
    (rev, bytes)
}

fn url(context: &Context, route: &str, rev: &str) -> String {
    format!(
        "http://benzi.localhost/{route}?v={rev}&libraryUid={}&dataGeneration={}&selectionEpoch={}",
        context.library_uid, context.data_generation, context.selection_epoch
    )
}

fn fetch(host: &AppState, label: &str, url: &str, status: u16) -> Vec<u8> {
    let request = http::Request::get(url)
        .header("If-None-Match", "*")
        .header("If-Modified-Since", "Thu, 01 Jan 2099 00:00:00 GMT")
        .header("Origin", "http://tauri.localhost")
        .body(vec![])
        .unwrap();
    let mut received = None;
    protocol::dispatch(Some(host), label, &request, |r| received = Some(r));
    let response = received.unwrap();
    assert_eq!(response.status().as_u16(), status);
    assert_eq!(
        response.headers().get_all("cache-control").iter().count(),
        1
    );
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert!(!response.headers().contains_key("etag"));
    assert_eq!(
        response.headers()["access-control-allow-origin"],
        "http://tauri.localhost"
    );
    if status != 200 {
        assert!(response.body().is_empty());
    }
    response.into_body()
}

#[test]
fn same_revision_images_are_verified_before_serving_and_never_reused() {
    let temp = tempdir().unwrap();
    let (host, b) = pair(temp.path());
    let a = host.service().unwrap();
    let old = context(host.desktop().unwrap());
    let (rev, red) = image(&a, &temp.path().join("red"), [0, 0, 255]);
    let (same, blue) = image(&b, &temp.path().join("blue"), [255, 0, 0]);
    assert_eq!(same, rev);
    let routes = ["cover/1", "page/1/0", "thumb/1/0/128"];
    let initial = routes.map(|route| url(&old, route, &rev));
    let stats = a.catalog.guard_stats();
    let timer = Instant::now();
    let first = initial.each_ref().map(|u| fetch(&host, MAIN, u, 200));
    eprintln!(
        "三条图片路由耗时 {:?}，登记核验次数 {}",
        timer.elapsed(),
        a.catalog.guard_stats().0 - stats.0
    );
    assert_eq!(first[0], red);
    assert_eq!(first[1], red);
    assert_eq!(&first[2][8..12], b"WEBP");
    for u in &initial {
        fetch(&host, "other", u, 404);
        for invalid in [
            u.split_once('&').unwrap().0.to_owned(),
            u.replace("dataGeneration=1", "dataGeneration=2"),
            u.replace("dataGeneration=1", "dataGeneration=01"),
            u.replace("libraryUid=", "libraryUid=%00"),
            u.replace(&old.library_uid, &b.record.library_uid),
            format!("{u}&selectionEpoch={}", old.selection_epoch),
            format!("{u}&extra=1"),
        ] {
            fetch(&host, MAIN, &invalid, 404);
        }
    }
    let current = choose(&host, &b.record.library_uid);
    let second = routes.map(|route| url(&current, route, &rev));
    for u in &initial {
        fetch(&host, MAIN, u, 404);
    }
    let other = second.each_ref().map(|u| fetch(&host, MAIN, u, 200));
    assert_eq!(other[0], blue);
    assert_eq!(other[1], blue);
    assert_ne!(other[2], first[2]);
    let back = choose(&host, &old.library_uid);
    assert_ne!(old.selection_epoch, back.selection_epoch);
    for u in initial.iter().chain(&second) {
        fetch(&host, MAIN, u, 404);
    }
    assert_eq!(
        routes.map(|route| fetch(&host, MAIN, &url(&back, route, &rev), 200)),
        first
    );
    for (name, bytes) in [("red", red), ("blue", blue)] {
        let root = temp.path().join(name);
        assert_eq!(fs::read(root.join("book/0.bmp")).unwrap(), bytes);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.join("book")).unwrap().count(), 1);
    }
    host.shutdown();
}

#[test]
fn cloned_protocol_worker_keeps_the_request_until_its_actual_exit() {
    use benzi_core::protocol::ProtocolContext;
    let temp = tempdir().unwrap();
    let (host, b) = pair(temp.path());
    let desktop = host.desktop().unwrap();
    let old = context(desktop);
    let worker = {
        let request = desktop.request(MAIN, &old, true).unwrap();
        let outer = protocol::bound(request);
        outer.clone_for_request()
    };
    let ticket = prepare(desktop, &b);
    fails(desktop.commit(MAIN, ticket), Code::Busy);
    drop(worker);
    assert_eq!(
        desktop.commit(MAIN, ticket).unwrap().library_uid,
        b.record.library_uid
    );
    host.shutdown();
}

#[test]
fn delayed_library_events_keep_their_enqueued_selection_epoch() {
    let temp = tempdir().unwrap();
    let (host, b) = pair(temp.path());
    let a = host.service().unwrap();
    let before = context(host.desktop().unwrap());
    let (started, wait_started) = mpsc::channel();
    let (resume, blocked) = mpsc::channel();
    let (sent, received) = mpsc::channel();
    let limit = Duration::from_secs(8);
    host.pool
        .events
        .install(move |delivery| match delivery.event {
            Event::Favorites => {
                started.send(delivery.context).unwrap();
                blocked.recv_timeout(limit).unwrap();
            }
            Event::Library(changes) => sent.send((delivery.context, changes.updated)).unwrap(),
            _ => {}
        });
    a.events.updated(WorkId(10));
    a.events.send(Event::Favorites);
    assert_eq!(wait_started.recv_timeout(limit).unwrap(), before);
    a.events.updated(WorkId(11));
    let other = choose(&host, &b.record.library_uid);
    a.events.updated(WorkId(12));
    b.events.updated(WorkId(13));
    let back = choose(&host, &a.record.library_uid);
    assert_ne!(back.selection_epoch, before.selection_epoch);
    a.events.updated(WorkId(14));
    resume.send(()).unwrap();
    assert_eq!(
        received.recv_timeout(limit).unwrap(),
        (back, vec![WorkId(14)])
    );
    let selected = choose(&host, &b.record.library_uid);
    assert_ne!(selected.selection_epoch, other.selection_epoch);
    a.events.updated(WorkId(15));
    b.events.updated(WorkId(16));
    assert_eq!(
        received.recv_timeout(limit).unwrap(),
        (selected, vec![WorkId(16)])
    );
    host.shutdown();
}

fn add_session(db: &LibraryDb) {
    use benzi_core::db::repo::remote;
    db.write(|tx| {
        remote::set(
            tx,
            remote::Config {
                enabled: true,
                server_name: "合成旧服务".into(),
                bind_mode: "loopback".into(),
                pin_protected: Some("synthetic".into()),
                ..Default::default()
            },
            0,
        )?;
        remote::create_session(tx, [7; 32], "合成", "本机", None, 0)?;
        Ok(())
    })
    .unwrap();
}

fn revoked(db: &LibraryDb) -> bool {
    use benzi_core::db::repo::remote;
    db.read(|conn| {
        let cfg = remote::get(conn)?;
        Ok(!cfg.enabled
            && !cfg.guest_enabled
            && cfg.password_hash.is_none()
            && cfg.pin_protected.is_none()
            && cfg.server_name == "合成旧服务"
            && remote::list(conn, 1)?.is_empty())
    })
    .unwrap()
}

#[test]
fn detach_timeout_releases_the_window_and_revokes_before_retry() {
    let temp = tempdir().unwrap();
    let (host, b) = pair(temp.path());
    let old = context(host.desktop().unwrap());
    let held = host.service().unwrap().db.clone();
    add_session(&held);
    let index = &b.catalog;
    let revision = index.revision().unwrap();
    let uid = &old.library_uid;
    fails(
        host.detach_library(MAIN, Some(&old), revision - 1, uid),
        Code::Conflict,
    );
    assert!(!revoked(&held));
    assert!(!index.data.join(crate::remote::REVOKING).exists());
    let failure = host
        .detach_library(MAIN, Some(&old), revision, uid)
        .unwrap_err();
    assert_eq!(failure.code, Code::Busy);
    assert!(failure.message.contains("重新加载"));
    assert!(revoked(&held));
    assert_eq!(index.revision().unwrap(), revision);
    assert!(index.guard().unwrap().find(uid).is_some());
    let initial = crate::management::bootstrap(&host, MAIN);
    assert!(initial.context.is_none() && initial.fault.is_none());
    drop(held);
    assert!(host.release_idle(uid).unwrap());
    host.detach_library(MAIN, None, revision, uid).unwrap();
    assert!(index.guard().unwrap().find(uid).is_none());
    assert_eq!(
        choose(&host, &b.record.library_uid).library_uid,
        b.record.library_uid
    );
    host.shutdown();
}

#[test]
fn queued_or_late_empty_window_operations_cannot_issue_or_consume_tickets_after_reload() {
    use crate::management::{Confirmations, Management};
    use benzi_ipc::{DetachConfirmation, DetachTarget, LibraryTarget};
    let temp = tempdir().unwrap();
    let host = launch(&temp.path().join("data"));
    let catalog = host.catalog.as_ref().unwrap();
    let uid = catalog
        .create(
            catalog.revision().unwrap(),
            "未选".into(),
            Preset::Manga,
            "book".into(),
            None,
        )
        .unwrap();
    let window = host.desktop().unwrap();
    let confirmations = Confirmations::default();
    let target = DetachTarget {
        library_uid: uid.clone(),
        revision: catalog.revision().unwrap().to_string(),
    };
    let library = LibraryTarget {
        library_uid: uid.clone(),
    };
    let document = window.document(MAIN).unwrap();
    let acquire = || Management::acquire(&host, MAIN, None, document, &confirmations);
    let manager = acquire().unwrap();
    let before = manager.library_detach_preview(target.clone()).unwrap();
    let old = manager.begin(library.clone()).unwrap();
    // 工作线程已取得管理锁，影响清单或开库结果尚未返回时重载。
    host.page_load(MAIN, tauri::webview::PageLoadEvent::Started);
    fails(manager.begin(library), Code::Conflict);
    fails(manager.library_detach_preview(target), Code::Conflict);
    fails(
        manager.library_detach(DetachConfirmation {
            library_uid: uid.clone(),
            revision: before.revision,
            token: before.token,
            confirmed: true,
        }),
        Code::Conflict,
    );
    drop(manager);
    // 先收到、后拿到管理锁的命令不能把旧请求变成新意图。
    let latest = window.begin(MAIN, None, &uid).unwrap();
    fails(acquire(), Code::Conflict);
    fails(
        window.finish(MAIN, old, host.open_library(&uid)),
        Code::Conflict,
    );
    window.prepare(MAIN, latest, &host).unwrap();
    assert_eq!(window.commit(MAIN, latest).unwrap().library_uid, uid);
    host.shutdown();
}

#[test]
fn single_startup_library_retries_detachment_via_list_and_preview_once_reader_leaves() {
    use crate::management::{Confirmations, Management};
    use benzi_ipc::{DetachConfirmation, DetachTarget, LibraryDetachPreview};
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    drop(LibraryDb::open(&data).unwrap());
    let host = launch(&data);
    let window = host.desktop().unwrap();
    let old = context(window);
    let reader = window.request(MAIN, &old, false).unwrap();
    let confirmations = Confirmations::default();
    let target = DetachTarget {
        library_uid: old.library_uid.clone(),
        revision: host
            .catalog
            .as_ref()
            .unwrap()
            .revision()
            .unwrap()
            .to_string(),
    };
    let confirm = |preview: LibraryDetachPreview| DetachConfirmation {
        library_uid: preview.library_uid,
        revision: preview.revision,
        token: preview.token,
        confirmed: true,
    };
    {
        let manager = Management::acquire(
            &host,
            MAIN,
            Some(&old),
            window.document(MAIN).unwrap(),
            &confirmations,
        )
        .unwrap();
        let preview = manager.library_detach_preview(target.clone()).unwrap();
        assert!(preview.current && preview.last_library);
        fails(manager.library_detach(confirm(preview)), Code::Busy);
    }
    let entry = crate::management::bootstrap(&host, MAIN);
    assert!(entry.context.is_none() && entry.fault.is_none());
    {
        let manager = Management::acquire(
            &host,
            MAIN,
            None,
            window.document(MAIN).unwrap(),
            &confirmations,
        )
        .unwrap();
        let waiting = manager.libraries_list().unwrap();
        assert_eq!(
            waiting.libraries[0].unavailable.as_ref().unwrap().code,
            Code::Busy
        );
        fails(manager.library_detach_preview(target.clone()), Code::Busy);
        drop(reader);
        // 只有初始库，从未启动空闲回收线程，也不调用显式 release。
        let menu = manager.libraries_list().unwrap();
        assert_eq!(menu.revision, target.revision);
        assert!(menu.libraries[0].unavailable.is_none());
        let preview = manager.library_detach_preview(target).unwrap();
        assert!(!preview.current && preview.last_library);
        manager.library_detach(confirm(preview)).unwrap();
        assert!(manager.libraries_list().unwrap().libraries.is_empty());
    }
    assert!(data.join("library.db").is_file());
    host.shutdown();
}

#[test]
fn pinned_snapshot_preserves_revocation_marker_until_empty_restart_retry() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    {
        let (host, _b) = pair(temp.path());
        let a = host.service().unwrap();
        add_session(&a.db);
        crate::remote::begin_revocation(&data, &a.record).unwrap();
        a.begin_stop();
        a.db.read(|db| {
            let snapshot = db.unchecked_transaction()?;
            assert!(benzi_core::db::repo::remote::get(&snapshot)?.enabled);
            fails(
                crate::remote::revoke_access(&data, &a.record, &a.db),
                Code::Busy,
            );
            assert!(data.join(crate::remote::REVOKING).exists());
            assert!(revoked(&a.db));
            assert!(benzi_core::db::repo::remote::get(&snapshot)?.enabled);
            snapshot.rollback()?;
            Ok(())
        })
        .unwrap();
        host.shutdown();
    }
    let recovered = launch(&data);
    assert!(revoked(&recovered.legacy_service().unwrap().db));
    assert!(!data.join(crate::remote::REVOKING).exists());
    recovered.shutdown();
}

#[test]
fn failed_revocation_cannot_reenable_access_after_restart() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    {
        let (host, b) = pair(temp.path());
        let old = context(host.desktop().unwrap());
        let a = host.service().unwrap();
        add_session(&a.db);
        a.db.write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER refuse_revoke BEFORE DELETE ON remote_sessions
             BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        drop(a);
        let failure = host
            .detach_library(
                MAIN,
                Some(&old),
                b.catalog.revision().unwrap(),
                &old.library_uid,
            )
            .unwrap_err();
        assert!(failure.message.contains("解除登记未完成"));
        assert!(data.join(crate::remote::REVOKING).exists());
        assert!(host.desktop().unwrap().context(MAIN).unwrap().is_none());
        assert!(host.open_library(&old.library_uid).is_err());
        host.shutdown();
    }
    {
        let failed = launch(&data);
        assert!(failed.desktop().is_err());
        assert!(failed.legacy_service().is_err());
        assert!(data.join(crate::remote::REVOKING).exists());
    }
    LibraryDb::open(&data)
        .unwrap()
        .write(|tx| {
            tx.execute_batch("DROP TRIGGER refuse_revoke")?;
            Ok(())
        })
        .unwrap();
    let recovered = launch(&data);
    assert!(revoked(&recovered.legacy_service().unwrap().db));
    assert!(!data.join(crate::remote::REVOKING).exists());
    recovered.shutdown();
}

#[cfg(windows)]
fn block_registry(data: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(data.join("registry.json"))
        .unwrap()
}

#[cfg(windows)]
#[test]
fn failed_choice_persist_does_not_publish_or_consume_the_ticket() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let (host, b) = pair(temp.path());
    let expected_uid = b.record.library_uid.clone();
    let window = host.desktop().unwrap();
    let old = context(window);
    let ticket = prepare(window, &b);
    let locked = block_registry(&data);
    assert!(window.commit(MAIN, ticket).is_err());
    assert_eq!(context(window), old);
    assert_eq!(
        b.catalog
            .guard()
            .unwrap()
            .selected()
            .unwrap()
            .unwrap()
            .library_uid,
        old.library_uid
    );
    drop(locked);
    let chosen = window.commit(MAIN, ticket).unwrap();
    assert_eq!(chosen.library_uid, expected_uid);
    host.shutdown();
    drop((host, b));
    let next = launch(&data);
    let reboot = context(next.desktop().unwrap());
    assert_eq!(reboot.library_uid, expected_uid);
    assert_ne!(reboot.selection_epoch, chosen.selection_epoch);
    fails(
        next.desktop().unwrap().request(MAIN, &chosen, true),
        Code::Conflict,
    );
    next.shutdown();
}

#[cfg(windows)]
#[test]
fn failed_detach_persist_never_restores_credentials_or_a_retired_context() {
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    {
        let (host, b) = pair(temp.path());
        let old = context(host.desktop().unwrap());
        add_session(&host.service().unwrap().db);
        let locked = block_registry(&data);
        let revision = b.catalog.revision().unwrap();
        let failure = host
            .detach_library(MAIN, Some(&old), revision, &old.library_uid)
            .unwrap_err();
        assert!(failure.message.contains("解除登记未完成"));
        let entry = crate::management::bootstrap(&host, MAIN);
        assert!(entry.context.is_none() && entry.fault.is_none());
        assert_eq!(b.catalog.revision().unwrap(), revision);
        drop(locked);
        host.shutdown();
    }
    let next = launch(&data);
    assert!(revoked(&next.legacy_service().unwrap().db));
    next.shutdown();
}

#[test]
fn remote_legacy_loopback_stays_on_its_library_across_switch_restart_choose_and_detach() {
    use benzi_core::db::repo::remote;
    use benzi_ipc::{LibraryEdit, LibraryStartup};
    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}/api/v1");
    let me = |token: &str| {
        client
            .get(format!("{base}/auth/me"))
            .bearer_auth(token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .unwrap()["serverId"]
            .as_str()
            .unwrap()
            .replace('-', "")
    };
    let (legacy, managed, token) = {
        let password_hash = Some(benzi_server::hash_password("452713").unwrap());
        LibraryDb::open(&data)
            .unwrap()
            .write(move |tx| {
                remote::set(
                    tx,
                    remote::Config {
                        enabled: true,
                        bind_mode: "loopback".into(),
                        port,
                        password_hash,
                        ..Default::default()
                    },
                    0,
                )
            })
            .unwrap();
        let (host, b) = pair(temp.path());
        let a = host.service().unwrap();
        let legacy = a.record.library_uid.clone();
        let managed = b.record.library_uid.clone();
        host.start();
        let until = Instant::now() + Duration::from_secs(10);
        while a.services_status().state != ServicesState::Ready {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        // 等调度器就绪，image 才能在添加根目录前暂停扫描，保持两库的合成版本不变。
        let (rev, red) = image(&a, &temp.path().join("red"), [0, 0, 255]);
        let (same, blue) = image(&b, &temp.path().join("blue"), [255, 0, 0]);
        assert_eq!(rev, same);
        let token = client
            .post(format!("{base}/auth/login"))
            .json(&serde_json::json!({"password":"452713", "deviceName":"合成手机"}))
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .unwrap()["token"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(me(&token), legacy);
        choose(&host, &managed);
        assert_eq!(b.remote_sessions_list().unwrap().len(), 1);
        let grants = b.remote_permissions_get().unwrap();
        assert_eq!(grants.sessions[0].grants.len(), 1);
        assert_eq!(grants.sessions[0].grants[0].library_uid, legacy);
        drop(a);
        let detail = client
            .get(format!("{base}/works/1?ratingVersion=2"))
            .bearer_auth(&token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .unwrap();
        assert_eq!(detail["title"], "A");
        // 同一会话显式获得第二库授权，桌面停留 B，手机仍在 A。协商后旧请求不再降级。
        use benzi_ipc::{RemoteGrantDto, RemotePermissionsArgs, RemoteRole};
        let id = grants.sessions[0].session_id;
        let set = |revision: String, include_b: bool| {
            let mut allowed = grants.defaults.clone();
            if include_b {
                allowed.push(RemoteGrantDto {
                    library_uid: managed.clone(),
                    data_generation: "1".into(),
                    role: RemoteRole::Admin,
                });
            }
            b.remote_permissions_set(RemotePermissionsArgs {
                session_id: Some(id),
                revision,
                grants: allowed,
            })
            .unwrap()
        };
        set(grants.revision.clone(), true);
        let list = client
            .get(format!("{base}/libraries"))
            .bearer_auth(&token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .unwrap();
        assert_eq!(list["libraries"].as_array().unwrap().len(), 2);
        assert_eq!(list["libraryUid"], legacy);
        let stale = client
            .get(format!("{base}/works/1?ratingVersion=2"))
            .bearer_auth(&token)
            .send()
            .unwrap();
        assert_eq!(stale.status(), 409);
        let select = |uid: &str, epoch: &serde_json::Value| {
            client.post(format!("{base}/libraries/select")).bearer_auth(&token).json(&serde_json::json!({"libraryUid":uid,"dataGeneration":"1","selectionEpoch":epoch})).send().unwrap().error_for_status().unwrap().json::<serde_json::Value>().unwrap()
        };
        let media = |uid: &str, epoch: &str, route: &str, etag: &str| {
            client.get(format!("{base}/comic/editions/1/{route}?libraryUid={uid}&dataGeneration=1&selectionEpoch={epoch}&v={rev}&quality=original")).bearer_auth(&token).header("If-None-Match",etag).send().unwrap()
        };
        let first = list["selectionEpoch"].as_str().unwrap();
        let page = media(&legacy, first, "pages/0", "none")
            .error_for_status()
            .unwrap();
        let tag = page.headers()["etag"].to_str().unwrap().to_owned();
        assert_eq!(page.bytes().unwrap().as_ref(), red);
        assert_eq!(media(&legacy, first, "pages/0", &tag).status(), 304);
        let selected = select(&managed, &list["selectionEpoch"]);
        let epoch = selected["selectionEpoch"].as_str().unwrap();
        assert_eq!(media(&legacy, first, "pages/0", &tag).status(), 409);
        let page = media(&managed, epoch, "pages/0", &tag)
            .error_for_status()
            .unwrap();
        let second_tag = page.headers()["etag"].to_str().unwrap().to_owned();
        assert_ne!(tag, second_tag);
        assert_eq!(page.bytes().unwrap().as_ref(), blue);
        let write = |uid: &str, epoch: &str| {
            client
                .put(format!("{base}/works/1/rating-v2"))
                .bearer_auth(&token)
                .header("x-library-uid", uid)
                .header("x-data-generation", "1")
                .header("x-selection-epoch", epoch)
                .json(&serde_json::json!({"rating":7,"ratingVersion":2}))
                .send()
                .unwrap()
                .status()
        };
        assert_eq!(
            write(&legacy, list["selectionEpoch"].as_str().unwrap()),
            409
        );
        assert_eq!(write(&managed, epoch), 200);
        let rating = |s: &Service| {
            s.db.read(|db| {
                Ok(
                    db.query_row("SELECT rating FROM works WHERE id=1", [], |r| {
                        r.get::<_, Option<i64>>(0)
                    })?,
                )
            })
            .unwrap()
        };
        assert_eq!(rating(&b), Some(7));
        assert_eq!(rating(&host.open_library(&legacy).unwrap()), None);
        set(b.remote_permissions_get().unwrap().revision, false);
        assert_eq!(write(&managed, epoch), 404);
        assert_eq!(media(&managed, epoch, "pages/0", &second_tag).status(), 404);
        assert_eq!(me(&token), legacy);
        super::runtime::shutdown_during_managed_write(&host, port, || {
            assert!(client
                .get(format!("{base}/auth/me"))
                .bearer_auth(&token)
                .timeout(Duration::from_secs(2))
                .send()
                .is_err());
        });
        (legacy, managed, token)
    };
    {
        let host = launch(&data);
        assert_eq!(context(host.desktop().unwrap()).library_uid, managed);
        host.start();
        assert_eq!(me(&token), legacy);
        let catalog = host.catalog.as_ref().unwrap();
        catalog
            .edit(
                catalog.revision().unwrap(),
                LibraryEdit::Startup(LibraryStartup::Choose),
            )
            .unwrap();
        let _a = host.open_library(&legacy).unwrap();
        host.pool.check_shutdown_during_failed_detach(&legacy);
    }
    {
        let host = launch(&data);
        assert_eq!(host.desktop().unwrap().context(MAIN).unwrap(), None);
        host.start();
        assert_eq!(me(&token), legacy);
        let b = choose(&host, &managed);
        let pending = {
            let other = WindowSelection::initial(MAIN, &host, &legacy).unwrap();
            other.request(MAIN, &context(&other), true).unwrap()
        };
        let revision = host.catalog.as_ref().unwrap().revision().unwrap();
        thread::scope(|scope| {
            let stopping = scope.spawn(|| host.detach_library(MAIN, Some(&b), revision, &legacy));
            let until = Instant::now() + Duration::from_secs(10);
            while !pending.service().is_stopping() && Instant::now() < until {
                thread::sleep(Duration::from_millis(5));
            }
            let denied = !client
                .get(format!("{base}/works/1?ratingVersion=2"))
                .bearer_auth(&token)
                .send()
                .unwrap()
                .status()
                .is_success();
            let waiting = !stopping.is_finished();
            drop(pending);
            stopping.join().unwrap().unwrap();
            assert!(denied && waiting, "等待旧写入期间必须先撤销该库的访问");
        });
        assert_eq!(context(host.desktop().unwrap()), b);
        assert!(host.legacy_service().is_err());
        assert!(host.remote().gate().unwrap().defaults().unwrap().is_empty());
        assert!(host
            .remote()
            .gate()
            .unwrap()
            .list(crate::state::now_ms())
            .unwrap()[0]
            .grants
            .is_empty());
        host.shutdown();
    }
    let old = LibraryDb::open(&data).unwrap();
    let cfg = old.read(remote::get).unwrap();
    assert!(!cfg.enabled && cfg.password_hash.is_none());
    assert!(old.read(|c| remote::list(c, 0)).unwrap().is_empty());
    drop(old);
    let host = launch(&data);
    host.start();
    assert!(host.legacy_service().is_err());
    assert!(host.desktop().unwrap().context(MAIN).unwrap().is_none());
    host.shutdown();
}

#[test]
fn log_level_changes_only_on_explicit_selection_or_current_settings_write() {
    if !crate::logging::in_log_test_child("state::selection_tests::resources::log_level_changes_only_on_explicit_selection_or_current_settings_write") {
        return;
    }
    let temp = tempdir().unwrap();
    let (host, b) = pair(temp.path());
    let a = host.service().unwrap();
    crate::logging::install(&a.catalog.data);
    let mut options = b.settings_get().unwrap();
    options.log_level = benzi_ipc::LogLevel::Debug;
    b.settings_set(options, false).unwrap();
    assert_eq!(log::max_level(), log::LevelFilter::Info);
    let uid = b.record.library_uid.clone();
    drop(b);
    let until = Instant::now() + Duration::from_secs(10);
    while !host.release_idle(&uid).unwrap() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    let window = host.desktop().unwrap();
    let ticket = window.begin(MAIN, Some(&context(window)), &uid).unwrap();
    window.prepare(MAIN, ticket, &host).unwrap();
    assert_eq!(log::max_level(), log::LevelFilter::Info);
    window.commit(MAIN, ticket).unwrap();
    assert_eq!(log::max_level(), log::LevelFilter::Debug);
    choose(&host, &a.record.library_uid);
    assert_eq!(log::max_level(), log::LevelFilter::Info);
    host.shutdown();
}

#[test]
fn remote_first_managed_login_scope_is_explicit_and_survives_only_the_same_generation() {
    use benzi_ipc::{
        RemoteBindMode, RemoteGrantDto, RemotePermissionsArgs, RemoteRole, RemoteSettingsArgs,
    };
    let root = tempdir().unwrap();
    let data = root.path().join("new");
    let uid;
    {
        let state = launch(&data);
        state.start();
        let catalog = state.catalog.as_ref().unwrap();
        uid = catalog
            .create(
                catalog.revision().unwrap(),
                "首库".into(),
                Preset::Manga,
                "book".into(),
                None,
            )
            .unwrap();
        choose(&state, &uid);
        let service = state.open_library(&uid).unwrap();
        let initial = service.remote_permissions_get().unwrap();
        assert!(initial.defaults.is_empty() && initial.sessions.is_empty());
        let mut edit = RemotePermissionsArgs {
            session_id: None,
            revision: initial.revision,
            grants: vec![RemoteGrantDto {
                library_uid: uid.clone(),
                data_generation: "2".into(),
                role: RemoteRole::Reader,
            }],
        };
        fails(service.remote_permissions_set(edit.clone()), Code::Conflict);
        edit.grants[0].data_generation = "1".into();
        let saved = service.remote_permissions_set(edit.clone()).unwrap();
        fails(service.remote_permissions_set(edit.clone()), Code::Conflict);
        assert!(!service.remote_status().unwrap().running);
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = RemoteSettingsArgs {
            enabled: true,
            bind_mode: RemoteBindMode::Loopback,
            port,
            external_url: None,
            trust_proxy: false,
            server_name: "合成".into(),
            guest_enabled: None,
            guest_password: None,
            new_password: Some("452713".into()),
            revoke_sessions_on_password_change: true,
        };
        assert!(
            service
                .remote_settings_set(settings.clone())
                .unwrap()
                .status
                .running
        );
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let base = format!("http://127.0.0.1:{port}/api/v1");
        let login = client
            .post(format!("{base}/auth/login"))
            .json(&serde_json::json!({"password":"452713","deviceName":"合成"}))
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<serde_json::Value>()
            .unwrap();
        let token = login["token"].as_str().unwrap();
        let list = || {
            client
                .get(format!("{base}/libraries"))
                .bearer_auth(token)
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<serde_json::Value>()
                .unwrap()
        };
        let available = list();
        assert_eq!(available["libraries"][0]["libraryUid"], uid);
        assert_eq!(available["libraries"][0]["role"], "reader");
        assert_eq!(
            crate::remote::Remote::shared_sessions(
                &state.remote().gate().unwrap(),
                &service.record
            )
            .unwrap()
            .len(),
            1
        );
        edit.revision = saved.revision;
        fails(service.remote_permissions_set(edit.clone()), Code::Conflict);
        edit.session_id = login["sessionId"].as_i64();
        assert!(edit.session_id.is_some());
        edit.grants.clear();
        edit.revision = service.remote_permissions_get().unwrap().revision;
        let empty = service.remote_permissions_set(edit).unwrap();
        assert_eq!(empty.defaults.len(), 1);
        assert_eq!(list()["libraries"], serde_json::json!([]));
        assert_eq!(
            crate::remote::Remote::shared_sessions(
                &state.remote().gate().unwrap(),
                &service.record
            )
            .unwrap()
            .len(),
            0
        );
        assert!(
            !service
                .remote_settings_set(RemoteSettingsArgs {
                    enabled: false,
                    new_password: None,
                    ..settings
                })
                .unwrap()
                .status
                .running
        );
        state.shutdown();
    }
    {
        let state = launch(&data);
        let service = state.open_library(&uid).unwrap();
        assert_eq!(service.remote_permissions_get().unwrap().defaults.len(), 1);
        crate::libraries::set_generation(&service.db, 2).unwrap();
        service
            .catalog
            .guard()
            .unwrap()
            .restored(&uid, 2, &data)
            .unwrap();
        state.shutdown();
    }
    let state = launch(&data);
    let service = state.open_library(&uid).unwrap();
    assert_eq!(service.record.data_generation, 2);
    assert!(service
        .remote_permissions_get()
        .unwrap()
        .defaults
        .is_empty());
    state.shutdown();
}

#[test]
fn remote_missing_global_files_never_reseed_and_local_library_remains_usable() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    {
        let (host, _) = pair(tmp.path());
        assert!(host.remote().gate().is_ok());
        add_session(&host.service().unwrap().db);
        host.shutdown();
    }
    for name in ["remote-access.db", "remote-access.json"] {
        fs::remove_file(data.join(name)).unwrap();
    }
    let host = launch(&data);
    host.start();
    let a = host.service().unwrap();
    assert_eq!(title(&a), "A");
    assert!(a.remote_status().is_err());
    assert!(!host.remote().manager.lock().unwrap().running());
    assert!(!data.join("remote-access.db").exists());
    host.shutdown();
}

#[test]
fn remote_revocation_survives_missing_authority_until_recovered() {
    let tmp = tempdir().unwrap();
    let data = tmp.path().join("data");
    {
        let (host, _) = pair(tmp.path());
        let a = host.service().unwrap();
        let now = crate::state::now_ms();
        let guard = host.remote().gate().unwrap();
        guard
            .set_grants(
                None,
                &[benzi_core::remote_access::Grant {
                    library_uid: a.record.library_uid.clone(),
                    data_generation: 1,
                    role: "admin".into(),
                }],
                now,
            )
            .unwrap();
        guard
            .create_role_session([7; 32], "合成", "", None, now, "admin")
            .unwrap();
        drop(guard);
        fails(
            host.detach_library_checked(
                MAIN,
                Some(&context(host.desktop().unwrap())),
                a.catalog.revision().unwrap(),
                &a.record.library_uid,
                Some(&[]),
            ),
            Code::Conflict,
        );
        crate::remote::begin_revocation(&data, &a.record).unwrap();
        host.shutdown();
    }
    let auth = data.join("remote-access.json");
    let saved = fs::read(&auth).unwrap();
    fs::remove_file(&auth).unwrap();
    {
        let state = launch(&data);
        assert!(state.remote().gate().is_err());
        assert_eq!(title(&state.service().unwrap()), "A");
        assert!(data.join(crate::remote::REVOKING).is_file());
        state.shutdown();
    }
    fs::write(auth, saved).unwrap();
    let state = launch(&data);
    let permissions = state.service().unwrap().remote_permissions_get().unwrap();
    assert!(permissions.defaults.is_empty() && permissions.sessions[0].grants.is_empty());
    assert!(!data.join(crate::remote::REVOKING).exists());
    state.shutdown();
}

#[path = "cold_tests.rs"]
mod cold;
