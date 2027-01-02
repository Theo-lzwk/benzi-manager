//! 回环访问必须真正走关闭状态的库。冷启动前放置未完成的恢复和扫描记录。
use super::*;
use benzi_ipc::{
    RemoteBindMode, RemoteGrantDto, RemotePermissionsArgs, RemoteRole, RemoteSettingsArgs,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn snapshot(dir: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    fn walk(dir: &Path, files: &mut BTreeMap<std::path::PathBuf, Vec<u8>>) {
        for item in fs::read_dir(dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                walk(&path, files);
            } else {
                files.insert(path.clone(), fs::read(path).unwrap());
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, &mut files);
    files
}

fn marker(dir: &Path) {
    let db = LibraryDb::open(dir).unwrap();
    db.write(|tx|{
        tx.execute_batch("INSERT INTO scan_runs(id,root_id,mode,status,threads,started_at) VALUES(9001,1,'full','running',1,1);
        INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES ('index.pending.1','true',1);")?;
        Ok(())
    }).unwrap();
}

fn scan(db: &LibraryDb) -> String {
    db.read(|c| {
        Ok(
            c.query_row("SELECT status FROM scan_runs WHERE id=9001", [], |r| {
                r.get(0)
            })?,
        )
    })
    .unwrap()
}

#[test]
fn remote_cold_reader_and_downgraded_admin_only_read_until_desktop_activation() {
    loopback(false);
}

#[test]
fn remote_cold_legacy_reader_without_negotiation_does_not_recover_until_admin_activation() {
    loopback(true);
}

fn loopback(legacy: bool) {
    let temp = tempdir().unwrap();
    let source = temp.path().join("content-b");
    let (uid, dir, rev, bytes) = {
        let (host, b) = pair(temp.path());
        let target = if legacy {
            host.service().unwrap()
        } else {
            b.clone()
        };
        let (rev, bytes) = image(&target, &source, [255, 0, 0]);
        if legacy {
            choose(&host, &b.record.library_uid);
        }
        host.shutdown();
        (
            target.record.library_uid.clone(),
            target.data_dir.clone(),
            rev,
            bytes,
        )
    };
    marker(&dir);
    let business = || {
        if !legacy {
            return snapshot(&dir);
        }
        // 原库根目录还承载全局认证及热库。仅对原库本身和伴随文件做逐字节对账。
        fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n.starts_with("library.db") || n.starts_with("thumbs.db") || n == "roots.json"
                })
            })
            .map(|p| (p.clone(), fs::read(p).unwrap()))
            .collect()
    };
    let initial = business();
    let original = snapshot(&source);
    let state = launch(&temp.path().join("data"));
    state.start();
    let a = state.service().unwrap();
    assert_ne!(a.record.library_uid, uid);
    let (client, base) = serve(&a, &[&uid]);
    let unchanged = || {
        assert!(state.running_library(&uid).unwrap().is_none());
        assert!(
            initial == business(),
            "业务库、任务、历史、进度或缓存发生变化"
        );
        assert!(original == snapshot(&source), "合成资料根发生变化");
    };
    for (password, role) in [("731648", "reader"), ("819675", "admin")] {
        let login = client
            .post(format!("{base}/auth/login"))
            .json(&json!({"password":password,"deviceName":role}))
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .unwrap();
        let token = login["token"].as_str().unwrap();
        if legacy {
            let read = || {
                client
                    .get(format!("{base}/works/1?ratingVersion=2"))
                    .bearer_auth(token)
                    .send()
                    .unwrap()
            };
            assert_eq!(
                read().error_for_status().unwrap().json::<Value>().unwrap()["title"],
                "A"
            );
            let pages = client
                .get(format!("{base}/comic/editions/1/pages"))
                .bearer_auth(token)
                .send()
                .unwrap();
            assert_eq!(pages.status(), 200);
            unchanged();
            if role == "admin" {
                let p = a.remote_permissions_get().unwrap();
                a.remote_permissions_set(RemotePermissionsArgs {
                    revision: p.revision,
                    session_id: Some(login["sessionId"].as_i64().unwrap()),
                    grants: vec![RemoteGrantDto {
                        library_uid: uid.clone(),
                        data_generation: "1".into(),
                        role: RemoteRole::Admin,
                    }],
                })
                .unwrap();
                let write = client
                    .put(format!("{base}/works/1/notes"))
                    .bearer_auth(token)
                    .json(&json!({"notes":"已授权"}))
                    .send()
                    .unwrap();
                assert_eq!(write.status(), 200);
                assert_eq!(read().json::<Value>().unwrap()["notes"], "已授权");
            }
            continue;
        }
        let list = client
            .get(format!("{base}/libraries"))
            .bearer_auth(token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .unwrap();
        assert_eq!(list["libraries"][0]["role"], "reader");
        unchanged();
        let selected=client.post(format!("{base}/libraries/select")).bearer_auth(token)
            .json(&json!({"libraryUid":uid,"dataGeneration":"1","selectionEpoch":list["selectionEpoch"]}))
            .send().unwrap().error_for_status().unwrap().json::<Value>().unwrap();
        assert_eq!(selected["libraryUid"], uid);
        assert_eq!(selected["libraries"][0]["unavailable"], false);
        unchanged();
        let epoch = selected["selectionEpoch"].as_str().unwrap();
        let bind = |request: reqwest::blocking::RequestBuilder| {
            request
                .bearer_auth(token)
                .header("x-library-uid", &uid)
                .header("x-data-generation", "1")
                .header("x-selection-epoch", epoch)
        };
        for route in [
            "library/works?ratingVersion=2",
            "works/1?ratingVersion=2",
            "comic/editions/1/pages",
        ] {
            let result = bind(client.get(format!("{base}/{route}")))
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .unwrap();
            if route.starts_with("works") {
                assert_eq!(result["title"], "B");
            }
            if route.starts_with("library") {
                assert_eq!(result["items"][0]["title"], "B");
            }
        }
        let gloss = bind(client.post(format!("{base}/library/gloss")))
            .json(&json!({"texts":["テスト"]}))
            .send()
            .unwrap();
        assert_eq!(gloss.status(), 200);
        let media = |route: &str| {
            format!("{base}/comic/editions/1/{route}?libraryUid={uid}&dataGeneration=1&selectionEpoch={epoch}&v={rev}&quality=original")
        };
        for route in ["cover", "pages/0", "thumb/0"] {
            assert_eq!(
                client
                    .head(media(route))
                    .bearer_auth(token)
                    .send()
                    .unwrap()
                    .status(),
                200,
                "{route}"
            );
            let data = client
                .get(media(route))
                .bearer_auth(token)
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes()
                .unwrap();
            if route == "thumb/0" {
                assert_eq!(&data[8..12], b"WEBP");
            } else {
                assert_eq!(data.as_ref(), bytes);
            }
        }
        assert_eq!(
            bind(client.put(format!("{base}/works/1/notes")))
                .json(&json!({"notes":"拒绝"}))
                .send()
                .unwrap()
                .status(),
            403
        );
        unchanged();
        let p = a.remote_permissions_get().unwrap();
        a.remote_permissions_set(RemotePermissionsArgs {
            revision: p.revision,
            session_id: Some(login["sessionId"].as_i64().unwrap()),
            grants: vec![],
        })
        .unwrap();
        assert_eq!(
            client
                .get(media("cover"))
                .bearer_auth(token)
                .send()
                .unwrap()
                .status(),
            404
        );
        unchanged();
    }
    if legacy {
        assert!(state.running_library(&uid).unwrap().is_some());
    } else {
        choose(&state, &uid);
    }
    let active = state.open_library(&uid).unwrap();
    assert_eq!(scan(&active.db), "cancelled");
    state.shutdown();
}

fn serve(a: &Arc<Service>, uids: &[&String]) -> (reqwest::blocking::Client, String) {
    let permissions = a.remote_permissions_get().unwrap();
    a.remote_permissions_set(RemotePermissionsArgs {
        session_id: None,
        revision: permissions.revision,
        grants: uids
            .iter()
            .map(|uid| RemoteGrantDto {
                library_uid: (*uid).clone(),
                data_generation: "1".into(),
                role: RemoteRole::Reader,
            })
            .collect(),
    })
    .unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let enabled = a
        .remote_settings_set(RemoteSettingsArgs {
            enabled: true,
            bind_mode: RemoteBindMode::Loopback,
            port,
            external_url: None,
            trust_proxy: false,
            server_name: "合成".into(),
            guest_enabled: Some(true),
            guest_password: Some("731648".into()),
            new_password: Some("819675".into()),
            revoke_sessions_on_password_change: true,
        })
        .unwrap();
    assert!(enabled.status.running);
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}/api/v1");
    (client, base)
}

#[test]
fn remote_cold_dictionary_is_public_but_name_mappings_are_private() {
    use benzi_core::{
        db::repo::tags::TagNamespace,
        local_metadata::mapping::{self, Action, Rule},
    };

    let temp = tempdir().unwrap();
    let data = temp.path().join("data");
    let source = temp.path().join("content-b");
    let (uid, dir) = {
        let (host, b) = pair(temp.path());
        let a = host.service().unwrap();
        image(&a, &temp.path().join("content-a"), [0, 255, 0]);
        image(&b, &source, [255, 0, 0]);
        for service in [&a, &b] {
            service
                .db
                .write(|tx| {
                    tx.execute_batch(
                        "INSERT INTO tags(id,namespace,name,name_norm,created_at)
                    VALUES(3,'author','合成作者','合成作者',0);
                    INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(1,3,'manual',0)",
                    )?;
                    Ok(())
                })
                .unwrap();
        }
        mapping::save(
            &b.db,
            &benzi_core::local_import::status(&b.db).unwrap().library_uid,
            vec![Rule {
                raw_tag: "artist:spring".into(),
                action: Action::Map,
                namespace: Some(TagNamespace::Author),
                name: Some("合成作者".into()),
            }],
        )
        .unwrap();
        host.shutdown();
        (b.record.library_uid.clone(), b.data_dir.clone())
    };
    let original = snapshot(&source);
    let initial = snapshot(&dir);
    let state = launch(&data);
    state.start();
    let a = state.service().unwrap();
    let (client, base) = serve(&a, &[&a.record.library_uid, &uid]);
    let login = client
        .post(format!("{base}/auth/login"))
        .json(&json!({"password":"731648","deviceName":"合成检索"}))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .unwrap();
    let token = login["token"].as_str().unwrap();
    let select = |id: &str| {
        let list = client
            .get(format!("{base}/libraries"))
            .bearer_auth(token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .unwrap();
        let selected = client.post(format!("{base}/libraries/select")).bearer_auth(token)
            .json(&json!({"libraryUid":id,"dataGeneration":"1","selectionEpoch":list["selectionEpoch"]}))
            .send().unwrap().error_for_status().unwrap().json::<Value>().unwrap();
        assert_eq!(selected["libraryUid"], id);
        selected["selectionEpoch"].as_str().unwrap().to_owned()
    };
    let check = |id: &str, epoch: &str, term: &str, aliases: bool, expected: usize| {
        for route in ["works", "facets"] {
            let mut url =
                reqwest::Url::parse(&format!("{base}/library/{route}?ratingVersion=2")).unwrap();
            url.query_pairs_mut().append_pair("q", term);
            if !aliases {
                url.query_pairs_mut().append_pair("expandAliases", "false");
            }
            let request = client
                .get(url)
                .bearer_auth(token)
                .header("x-library-uid", id)
                .header("x-data-generation", "1")
                .header("x-selection-epoch", epoch);
            let result = request
                .send()
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .unwrap();
            assert_eq!(
                result["total"], expected,
                "{route} {term} aliases={aliases}"
            );
            if route == "works" {
                assert_eq!(result["items"].as_array().unwrap().len(), expected);
                if expected > 0 {
                    assert_eq!(result["items"][0]["title"], "B");
                }
            }
        }
    };
    let epoch = select(&uid);
    check(&uid, &epoch, "author:spring", true, 1);
    check(&uid, &epoch, "author:春天", true, 0);
    let dict = data.join("ehtag");
    assert!(!dict.exists());
    // 宿主尚未加载过词表。冷库从磁盘首次加载，不依赖桌面打开目标库。
    let fixture = |name: &str| {
        serde_json::to_vec(&json!({"version":6,"data":[
        {"namespace":"artist","data":{"spring":{"name":name}}}]}))
        .unwrap()
    };
    fs::create_dir(&dict).unwrap();
    let file = dict.join("db.text.json");
    fs::write(&file, fixture("春天")).unwrap();
    check(&uid, &epoch, "author:春天", true, 1);
    check(&uid, &epoch, "author:春天", false, 0);
    assert_eq!(fs::read(&file).unwrap(), fixture("春天"));
    let other = &a.record.library_uid;
    check(other, &select(other), "author:春天", true, 0);
    let epoch = select(&uid);
    check(&uid, &epoch, "author:春天", true, 1);
    crate::online::tests::install_dictionary(&a, &fixture("春日"));
    check(&uid, &epoch, "author:春天", true, 0);
    check(&uid, &epoch, "author:春日", true, 1);
    assert!(state.running_library(&uid).unwrap().is_none());
    assert!(initial == snapshot(&dir));
    assert!(original == snapshot(&source));
    choose(&state, &uid);
    check(&uid, &epoch, "author:春日", true, 1);
    check(&uid, &epoch, "author:春日", false, 0);
    let active = state.running_library(&uid).unwrap().unwrap();
    assert!(!active.online_settings_get().unwrap().enabled);
    assert!(original == snapshot(&source));
    state.shutdown();
}

#[test]
fn remote_cold_private_wal_missing_cache_and_concurrent_activation() {
    let temp = tempdir().unwrap();
    let (uid, dir) = {
        let (state, b) = pair(temp.path());
        state.shutdown();
        (b.record.library_uid.clone(), b.data_dir.clone())
    };
    // 只放置已提交的 WAL 和主文件，不携带共享内存。主库查询应能读到 WAL 中的新标题。
    let copy = tempdir().unwrap();
    let file = copy.path().join("library.db");
    fs::copy(dir.join("library.db"), &file).unwrap();
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;PRAGMA wal_autocheckpoint=0;UPDATE works SET title='after WAL' WHERE id=1;").unwrap();
    for name in ["library.db", "library.db-wal"] {
        fs::copy(copy.path().join(name), dir.join(name)).unwrap();
    }
    drop(db);
    if dir.join("thumbs.db").exists() {
        fs::remove_file(dir.join("thumbs.db")).unwrap();
    }
    let state = launch(&temp.path().join("data"));
    let listener = state.remote().test_listener();
    assert!(listener.resolve(&uid, 2, true).is_none());
    assert!(!dir.join("library.db-shm").exists());
    // 孤立附带文件不得伪装成缓存缺失。失败路径也必须归还占位。
    let stray = dir.join("thumbs.db-wal");
    fs::write(&stray, b"synthetic").unwrap();
    assert!(listener.resolve(&uid, 1, true).is_none());
    fs::remove_file(stray).unwrap();
    let before = snapshot(&dir);
    let backend = listener.resolve(&uid, 1, true).unwrap();
    assert!(backend.thumbs().read(|_| Ok(())).is_err());
    let reader = backend.db();
    assert!(reader.write(|_| Ok(())).is_err());
    let title: String = reader
        .read(|db| Ok(db.query_row("SELECT title FROM works WHERE id=1", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(title, "after WAL");
    assert!(backend.validate_read());
    drop(backend);
    let (send, rx) = mpsc::channel();
    thread::scope(|scope| {
        let opening = scope.spawn(|| {
            send.send(()).unwrap();
            state.open_library(&uid).unwrap()
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        thread::sleep(Duration::from_millis(80));
        assert!(!opening.is_finished());
        assert!(snapshot(&dir) == before);
        drop(reader);
        let opened = opening.join().unwrap();
        let admin = listener.resolve(&uid, 1, false).unwrap();
        assert!(Arc::ptr_eq(&opened.db, &admin.db()));
        assert!(Arc::ptr_eq(
            &opened.db,
            &listener.resolve(&uid, 1, true).unwrap().db()
        ));
    });
    state.shutdown();
}
