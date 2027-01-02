use super::*;
use std::{collections::BTreeMap, fs, path::Path, time::SystemTime};

fn setup_with_reader() -> (Arc<Host>, App) {
    let (host, mut app) = setup();
    Arc::get_mut(&mut app).unwrap().cfg.guest_enabled = true;
    (host, app)
}

async fn paired(app: &App, role: &str) -> Client {
    let mut client = Client::new(app);
    let code = pair_for(app, role == "reader");
    let identity = client
        .api(
            "POST",
            "auth/pair",
            json!({"pairToken":code,"deviceName":role}),
            200,
        )
        .await;
    assert_eq!(identity["role"], role);
    client.token = identity["token"].as_str().unwrap().into();
    assert_eq!(client.get("auth/me").await["role"], role);
    client
}

#[test]
fn desktop_search_never_expands_either_http_role_even_after_warming_the_same_pool() {
    use benzi_core::query::{DesktopView, LibraryQuery, SortKey, StatusFilter};
    use std::io::{Read, Write};
    let (host, app) = setup_with_reader();
    fs::write(
        host.dir
            .path()
            .join("private-root/private-folder/ComicInfo.xml"),
        "<ComicInfo><Tags>other:sidecaronly</Tags><PageCount>2</PageCount></ComicInfo>",
    )
    .unwrap();
    let uid = host
        .db
        .read(benzi_core::db::registration::identity)
        .unwrap();
    benzi_core::local_import::save(&host.db, &uid, true, false, Default::default(), false).unwrap();
    let ids = host
        .db
        .write(|tx| {
            tx.execute("UPDATE editions SET page_count=2 WHERE id=1", [])?;
            benzi_core::db::repo::works::set_notes(tx, WorkId(1), Some("noteonly full-body"), 1)?;
            ["sidecaronly", "noteonly"]
                .map(|word| {
                    collections::create(
                        tx,
                        word,
                        json!({
                            "text":word,"includeTags":[],"excludeTags":[],"expandAliases":true
                        }),
                        2,
                    )
                })
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap();
    let mut config = app.cfg.clone();
    config.port = 0;
    config.guest_password_hash = Some(hash_password("654321").unwrap());
    let mut handle = RemoteServerHandle::start(config, host.clone()).unwrap();
    let addr = handle.local_addr();
    assert!(addr.ip().is_loopback());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (role, password) in [("admin", "123456"), ("reader", "654321")] {
        let mut client = Client::new(&handle.state);
        let auth = rt.block_on(client.api("POST", "auth/login", json!({"password":password}), 200));
        assert_eq!(auth["role"], role);
        client.token = auth["token"].as_str().unwrap().into();
        let get = |path: &str| {
            let mut stream =
                std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(stream,"GET /api/v1/{path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",client.token).unwrap();
            let mut reply = String::new();
            stream.read_to_string(&mut reply).unwrap();
            assert!(reply.starts_with("HTTP/1.1 200"), "{path}");
            let body = reply.split_once("\r\n\r\n").unwrap().1;
            assert!(!body.contains("full-body"));
            serde_json::from_str::<Value>(body).unwrap()
        };
        for (word, id) in ["sidecaronly", "noteonly"].into_iter().zip(&ids) {
            let q = LibraryQuery {
                text: Some(word),
                root: None,
                include: &[],
                exclude: &[],
                rating_min: None,
                rating_max: None,
                unrated: false,
                formats: &[],
                series_id: None,
                status: StatusFilter::Ok,
                sort: SortKey::Added,
                descending: false,
                seed: 0,
            };
            DesktopView::read_saved(&host.db, |v| {
                let expected = u64::from(word == "noteonly");
                assert_eq!(v.list(&q, true)?.len() as u64, expected);
                assert_eq!(v.facets(&q, true)?.total, expected);
                assert_eq!(v.collection(&q, true)?.1.len() as u64, expected);
                Ok(())
            })
            .unwrap();
            for route in ["works", "facets"] {
                for filter in [format!("q={word}"), format!("collectionId={id}")] {
                    let path = format!("library/{route}?{filter}&ratingVersion=2");
                    let reply = get(&path);
                    assert_eq!(reply["total"], 0, "{role} {path}");
                    if route == "works" {
                        assert_eq!(reply["items"], json!([]));
                    }
                }
                assert_eq!(
                    get(&format!("library/{route}?q=-{word}&ratingVersion=2"))["total"],
                    1
                );
            }
            let collections = get("library/collections?ratingVersion=2");
            let item = collections["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == *id)
                .unwrap();
            assert_eq!(item["previewCovers"], json!([]));
        }
        assert_eq!(get("library/works?q=sample&ratingVersion=2")["total"], 1);
    }
    handle.shutdown();
}

#[tokio::test]
async fn reader_notes_are_read_only() {
    let (host, app) = setup_with_reader();
    let reader = paired(&app, "reader").await;
    let saved = || {
        host.db
            .read(|db| {
                Ok(db.query_row(
                    "SELECT notes, notes_updated_at FROM works WHERE id=1",
                    [],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<i64>>(1)?)),
                )?)
            })
            .unwrap()
    };
    let before = saved();
    assert_eq!(before, (None, None));
    let (status, _, body) = reader
        .send(
            "PUT",
            "/api/v1/works/1/notes",
            json!({"notes":"访客写入"}),
            ("accept", "application/json"),
        )
        .await;
    assert_eq!(
        (status, saved(), host.updated.load(Ordering::Relaxed)),
        (403, before, 0),
        "reader 笔记请求的状态、库中笔记及时间、作品通知数"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["error"]["code"],
        "forbidden"
    );
}

// 会话可正常续期、注销。只比较小型合成库内的业务行，不读取认证信息。
#[derive(Debug, PartialEq)]
pub(super) struct Snapshot {
    rows: BTreeMap<&'static str, Vec<Vec<rusqlite::types::Value>>>,
    work_updates: usize,
    suggestions: usize,
    favorites: usize,
    trash: usize,
    source: Vec<(PathBuf, SystemTime, Vec<u8>)>,
}

fn source_tree(root: &Path) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
    let mut result = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let bytes = if path.is_dir() {
            result.extend(source_tree(&path));
            Vec::new()
        } else {
            fs::read(&path).unwrap()
        };
        // 同 core/tests/local_metadata.rs，NTFS 枚举值可能滞后于最后一次写入。
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        result.push((path, modified, bytes));
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result
}

pub(super) fn snapshot(host: &Host) -> Snapshot {
    let rows = host
        .db
        .read(|db| {
            let mut tables = BTreeMap::new();
            for table in [
                "works",
                "editions",
                "progress",
                "reading_sessions",
                "reading_policy",
                "reading_targets",
                "reading_choices",
                "reading_keys",
                "reading_denials",
                "reading_blocks",
                "reading_block_keys",
                "reading_receipts",
                "page_favorites",
                "tags",
                "work_tags",
                "tag_vetoes",
                "tag_suggestions",
                "series",
                "work_series",
                "gloss_cache",
                "jobs",
            ] {
                let mut stmt = db.prepare(&format!("SELECT * FROM {table} ORDER BY 1,2"))?;
                let columns = stmt.column_count();
                let rows = stmt
                    .query_map([], |row| {
                        (0..columns)
                            .map(|i| row.get(i))
                            .collect::<rusqlite::Result<Vec<_>>>()
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                tables.insert(table, rows);
            }
            Ok(tables)
        })
        .unwrap();
    Snapshot {
        rows,
        work_updates: host.updated.load(Ordering::Relaxed),
        suggestions: host.suggestions_changed.load(Ordering::Relaxed),
        favorites: host.favorites.load(Ordering::Relaxed),
        trash: host.trash_calls.load(Ordering::Relaxed),
        source: source_tree(&host.dir.path().join("private-root")),
    }
}

// 实际目录只有两页，索引为八页，同时保留已超出当前页数的进度和旧书签位置。
fn seed_reading(host: &Host) {
    host.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO reading_sessions(id,edition_id,started_at,ended_at,start_page,end_page,max_page,page_count)
                VALUES(1,1,1,12001,0,5,5,8);
             INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES(1,5,8,12001);
             INSERT INTO page_favorites(id,work_id,edition_id,page_name,page_index,created_at)
                VALUES(1,1,1,'002.png',5,1);",
        )?;
        Ok(())
    }).unwrap();
}

#[tokio::test]
async fn business_writes_require_admin_before_target_or_version_checks() {
    let (host, app) = setup_with_reader();
    seed_reading(&host);
    host.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'author','甲','甲',1);
             INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(1,1,'manual',1,1);
             INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
                VALUES(2,1,'author','乙','乙',0.9,'title','pending',1,1);
             INSERT INTO series(id,name,name_norm,source,created_at) VALUES(1,'系列','系列','manual',1);
             INSERT INTO work_series(work_id,series_id,source) VALUES(1,1,'manual');",
        )?;
        Ok(())
    }).unwrap();
    let anonymous = Client::new(&app);
    let reader = paired(&app, "reader").await;
    let admin = paired(&app, "admin").await;
    admin
        .api("PUT", "works/1/notes", json!({"notes":"原笔记"}), 200)
        .await;
    assert_eq!(reader.get("works/1").await["notes"], "原笔记");
    let before = snapshot(&host);
    assert_eq!(before.work_updates, 1);
    for (method, path, data) in [
        ("PUT", "works/1/notes", json!({"notes":null})),
        (
            "PUT",
            "works/1/rating",
            json!({"rating":9,"ratingVersion":2}),
        ),
        (
            "PUT",
            "works/1/rating-v2",
            json!({"rating":2,"ratingVersion":2}),
        ),
        ("DELETE", "works/1/tags/1", Value::Null),
        ("POST", "works/1/tags/2/accept", Value::Null),
        ("DELETE", "works/1/tags/2/ignore", Value::Null),
        (
            "POST",
            "works/series",
            json!({"workIds":[1],"name":"新系列"}),
        ),
        ("POST", "works/trash", json!({"workIds":[1]})),
        ("PATCH", "library/series/1", json!({"name":"改名"})),
        ("PUT", "library/series/1/cover", json!({"editionId":1})),
        ("DELETE", "library/series/1", Value::Null),
        ("DELETE", "library/history/1", Value::Null),
        ("POST", "library/refresh", json!({})),
        (
            "PUT",
            "comic/editions/1/progress",
            json!({"page":0,"force":true}),
        ),
        ("POST", "comic/editions/1/favorites", json!({"page":0})),
        ("DELETE", "comic/favorites/1", Value::Null),
        ("PUT", "works/1/rating", json!({"rating":9})),
        ("PUT", "works/1/notes", json!({"notes":"z".repeat(131072)})),
        ("PUT", "works/999/notes", json!({"notes":"无此作品"})),
        ("PUT", "comic/editions/999/progress", json!({"page":0})),
        ("POST", "comic/editions/999/favorites", json!({"page":0})),
        ("DELETE", "comic/favorites/999", Value::Null),
    ] {
        let denied = anonymous.api(method, path, data.clone(), 401).await;
        assert_eq!(denied["error"]["code"], "unauthorized", "{method} {path}");
        let denied = reader.api(method, path, data, 403).await;
        assert_eq!(denied["error"]["code"], "forbidden", "{method} {path}");
        assert_eq!(snapshot(&host), before, "{method} {path}");
    }
    assert_eq!(admin.get("works/1").await["notes"], "原笔记");
    assert_eq!(
        admin
            .api("POST", "works/trash", json!({"workIds":[1]}), 200)
            .await["trashed"],
        1
    );
    assert_eq!(host.trash_calls.load(Ordering::Relaxed), 1);
    assert_eq!(snapshot(&host).source, before.source);
}

#[tokio::test]
async fn reader_queries_keep_rating_negotiation_and_read_only_post() {
    let (host, app) = setup_with_reader();
    seed_reading(&host);
    let reader = paired(&app, "reader").await;
    let admin = paired(&app, "admin").await;
    let anonymous = Client::new(&app);
    let before = snapshot(&host);
    for path in [
        "works/1",
        "library/works",
        "library/facets",
        "library/collections",
    ] {
        anonymous.api("GET", path, Value::Null, 401).await;
        let response = reader.api("GET", path, Value::Null, 400).await;
        assert_eq!(response["error"]["code"], "rating_version");
        assert_eq!(reader.get(path).await["ratingVersion"], 2);
    }
    for path in [
        "works/1?ratingVersion=2",
        "library/works?ratingVersion=2",
        "library/facets?ratingVersion=2",
        "library/collections?ratingVersion=2",
        "library/series",
        "library/tags",
        "library/history",
        "library/favorites",
        "update/check",
    ] {
        anonymous.api("GET", path, Value::Null, 401).await;
        anonymous.api("HEAD", path, Value::Null, 401).await;
        assert_eq!(reader.get(path).await, admin.get(path).await, "{path}");
        assert_eq!(
            reader.api("HEAD", path, Value::Null, 200).await,
            Value::Null
        );
    }
    // Host::check_update 只有离线替身，词典命中已有缓存，未命中也不回填。
    assert_eq!(reader.get("update/check").await["latestVersion"], "2");
    let gloss = reader
        .api(
            "POST",
            "library/gloss",
            json!({"texts":["テストテスト","ミステリー"]}),
            200,
        )
        .await;
    assert_eq!(gloss["items"][0][0]["gloss"], "命中");
    for (method, path) in [
        ("GET", "audio/editions/1/tracks"),
        ("GET", "audio/editions/1/tracks/0"),
        ("PUT", "audio/editions/1/progress"),
        ("GET", "novel/editions/1/chapters"),
        ("GET", "novel/editions/1/chapters/0"),
        ("PUT", "novel/editions/1/progress"),
    ] {
        assert_eq!(
            reader.api(method, path, Value::Null, 501).await["error"]["code"],
            "not_implemented"
        );
    }
    assert_eq!(snapshot(&host), before);
}

#[tokio::test]
async fn reader_cookie_and_bearer_can_logout_only_their_own_session() {
    let (host, mut app) = setup_with_reader();
    Arc::get_mut(&mut app).unwrap().cfg.guest_password_hash =
        Some(hash_password("654321").unwrap());
    let before = snapshot(&host);
    let admin = paired(&app, "admin").await;
    let anonymous = Client::new(&app);
    let (headers, body) = anonymous
        .request(
            "POST",
            "/api/v1/auth/login",
            json!({"password":"654321","deviceName":"reader"}),
            ("accept", "application/json"),
            200,
        )
        .await;
    let identity: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(identity["role"], "reader");
    let mut reader = Client::new(&app);
    reader.token = identity["token"].as_str().unwrap().to_owned();
    // 访客身份仍可续期，无需实际等待心跳间隔。
    let session_id = identity["sessionId"].as_i64().unwrap();
    host.db
        .write(move |tx| {
            tx.execute(
                "UPDATE remote_sessions SET last_seen_at=1 WHERE id=?1",
                [session_id],
            )?;
            Ok(())
        })
        .unwrap();
    let me = reader.get("auth/me").await;
    assert_eq!(me["role"], "reader");
    let sessions = host.db.read(|c| remote::list(c, now())).unwrap();
    let renewed = sessions.iter().find(|s| s.id == session_id).unwrap();
    assert!(renewed.last_seen_at > 1);
    assert_eq!(renewed.expires_at, renewed.last_seen_at + remote::TTL);
    assert_eq!(me["expiresAt"], renewed.expires_at);
    let cookie = headers["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let (_, body) = anonymous
        .request(
            "GET",
            "/api/v1/auth/me",
            Value::Null,
            ("cookie", cookie),
            200,
        )
        .await;
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap()["role"],
        "reader"
    );
    anonymous
        .request(
            "PUT",
            "/api/v1/works/1/notes",
            json!({"notes":"不可写"}),
            ("cookie", cookie),
            403,
        )
        .await;
    let admin_cookie = format!("benzi_session={}", admin.token);
    reader
        .request(
            "PUT",
            "/api/v1/works/1/notes",
            json!({"notes":"仍不可写"}),
            ("cookie", &admin_cookie),
            403,
        )
        .await;
    let (headers, _) = anonymous
        .request(
            "POST",
            "/api/v1/auth/logout",
            Value::Null,
            ("cookie", cookie),
            204,
        )
        .await;
    assert!(headers["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
    anonymous
        .request(
            "GET",
            "/api/v1/auth/me",
            Value::Null,
            ("cookie", cookie),
            401,
        )
        .await;
    reader.api("GET", "auth/me", Value::Null, 401).await;
    reader
        .api("PUT", "works/1/notes", json!({"notes":null}), 401)
        .await;
    assert_eq!(admin.get("auth/me").await["role"], "admin");
    admin.api("POST", "auth/logout", Value::Null, 204).await;
    admin.api("GET", "auth/me", Value::Null, 401).await;
    assert!(host.db.read(|c| remote::list(c, now())).unwrap().is_empty());
    assert_eq!(snapshot(&host), before);
}

fn assert_pages(pages: &Value) {
    assert_eq!(pages["pageCount"], 2);
    assert_eq!(pages["currentPage"], 1);
    assert_eq!(
        pages["mediaProgress"],
        json!({"kind":"comic","page":1,"pageCount":2,"updatedAt":12001})
    );
    assert_eq!(
        pages["favoritePages"],
        json!([{"id":1,"pageName":"002.png","pageIndex":1}])
    );
}

#[tokio::test]
async fn only_admin_open_commits_page_count_and_history() {
    let (host, app) = setup_with_reader();
    seed_reading(&host);
    let reader = paired(&app, "reader").await;
    let admin = paired(&app, "admin").await;
    let before = snapshot(&host);
    assert_eq!(before.rows["reading_sessions"].len(), 1);
    assert_eq!(reader.get("works/1").await["editions"][0]["pageCount"], 8);
    let path = "comic/editions/1/pages";
    for client in [&admin, &reader] {
        for suffix in ["", "?preview=0", "?preview=1"] {
            let url = format!("{path}{suffix}");
            assert_eq!(
                client.api("HEAD", &url, Value::Null, 200).await,
                Value::Null
            );
            assert_eq!(snapshot(&host), before, "HEAD {url}");
        }
        for suffix in ["?preview=1", "?preview=true"] {
            let url = format!("{path}{suffix}");
            assert_pages(&client.get(&url).await);
            assert_eq!(snapshot(&host), before, "GET {url}");
        }
    }
    for suffix in ["", "?preview=0", "?preview=false"] {
        let url = format!("{path}{suffix}");
        assert_pages(&reader.get(&url).await);
        assert_eq!(snapshot(&host), before, "reader GET {url}");
    }
    assert_pages(&admin.get(path).await);
    let opened = snapshot(&host);
    assert_eq!(opened.work_updates, 1);
    assert_eq!(opened.rows["reading_sessions"].len(), 2);
    assert_eq!(opened.rows["page_favorites"], before.rows["page_favorites"]);
    assert_eq!(admin.get("works/1").await["editions"][0]["pageCount"], 2);
    // 已有活跃会话时访客也不能续写它。
    assert_pages(&reader.get(path).await);
    assert_eq!(snapshot(&host), opened);

    let progress = admin
        .api("PUT", "comic/editions/1/progress", json!({"page":0}), 200)
        .await;
    assert_eq!(progress["applied"], true);
    assert_eq!(progress["pageCount"], 2);
    let saved = admin
        .api("POST", "comic/editions/1/favorites", json!({"page":0}), 200)
        .await;
    assert_eq!(saved["pageIndex"], 0);
    assert_eq!(reader.get("library/favorites").await["total"], 2);
    let favorite = format!("comic/favorites/{}", saved["id"].as_i64().unwrap());
    admin.api("DELETE", &favorite, Value::Null, 204).await;
    assert_eq!(reader.get("library/favorites").await["total"], 1);
    let after = snapshot(&host);
    assert_eq!(after.work_updates, 2);
    assert_eq!(after.favorites, 2);
    assert_eq!(after.rows["reading_sessions"].len(), 2);
    assert_eq!(after.rows["page_favorites"], before.rows["page_favorites"]);
    assert_eq!(after.source, before.source);
    let page = reader.get(path).await;
    assert_eq!(page["currentPage"], 0);
    assert_eq!(page["progressUpdatedAt"], progress["updatedAt"]);
    assert_eq!(snapshot(&host), after);
}

#[tokio::test]
async fn reader_media_get_head_and_revalidation_do_not_write() {
    let (host, app) = setup_with_reader();
    let reader = paired(&app, "reader").await;
    let anonymous = Client::new(&app);
    let before = snapshot(&host);
    let pages = reader.get("comic/editions/1/pages").await;
    assert_eq!(pages["pageCount"], 2);
    assert_eq!(pages["currentPage"], 0);
    assert_eq!(pages["mediaProgress"], Value::Null);
    assert_eq!(snapshot(&host), before);
    let rev = pages["rev"].as_str().unwrap();
    store_cover(&host, rev);
    for suffix in [
        "pages/0?quality=original",
        "pages/1?quality=medium",
        "thumb/1?w=192",
        "cover?v=stale",
    ] {
        let path = format!("/api/v1/comic/editions/1/{suffix}");
        let (headers, body) = reader
            .request("GET", &path, Value::Null, ("accept", "*/*"), 200)
            .await;
        assert_eq!(benzi_core::thumbs::page_dimensions(&body), Some((1, 1)));
        let validator = ("if-none-match", headers["etag"].to_str().unwrap());
        let (_, head) = reader
            .request("HEAD", &path, Value::Null, ("accept", "*/*"), 200)
            .await;
        assert!(head.is_empty());
        for method in ["GET", "HEAD"] {
            anonymous
                .request(method, &path, Value::Null, validator, 401)
                .await;
            let (_, body) = reader
                .request(method, &path, Value::Null, validator, 304)
                .await;
            assert!(body.is_empty());
        }
        assert_eq!(snapshot(&host), before, "{suffix}");
    }
    reader
        .api("GET", "comic/editions/1/pages/9", Value::Null, 404)
        .await;
    let url = "/api/v1/comic/editions/1/pages/0?quality=original";
    let (headers, _) = reader
        .request("GET", url, Value::Null, ("accept", "*/*"), 200)
        .await;
    reader.api("POST", "auth/logout", Value::Null, 204).await;
    reader
        .request(
            "GET",
            url,
            Value::Null,
            ("if-none-match", headers["etag"].to_str().unwrap()),
            401,
        )
        .await;
    assert_eq!(snapshot(&host), before);
}
