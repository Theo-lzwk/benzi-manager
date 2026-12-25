use super::*;
use axum::{
    body::{to_bytes, Body},
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use benzi_core::{
    db::{
        repo::{collections, VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    pages::{CatalogCache, EditionSource},
    thumbs::PageThumbCache,
};
use http::{HeaderMap, Request};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use tower::ServiceExt;

struct Host {
    db: Arc<LibraryDb>,
    thumbs: Arc<ThumbsDb>,
    pages: PageThumbCache,
    updated: AtomicUsize,
    suggestions_changed: AtomicUsize,
    favorites: AtomicUsize,
    dir: tempfile::TempDir,
}
impl ServerBackend for Host {
    fn check_update(&self) -> Option<Value> {
        Some(
            json!({"serverVersion":"1","latestVersion":"2","hasUpdate":true,"releaseUrl":"https://example.org","apkUrl":null,"notes":"test"}),
        )
    }
    fn db(&self) -> Arc<LibraryDb> {
        self.db.clone()
    }
    fn thumbs(&self) -> Arc<ThumbsDb> {
        self.thumbs.clone()
    }
    fn catalogs(&self) -> Arc<CatalogCache> {
        Arc::default()
    }
    fn page_thumbs(&self) -> &PageThumbCache {
        &self.pages
    }
    fn volume_mount(&self, _: VolumeId) -> Option<PathBuf> {
        Some(self.dir.path().into())
    }
    fn root_mount(&self, _: &EditionSource) -> Result<PathBuf, ErrorCode> {
        Ok(self.dir.path().into())
    }
    fn trash_works(&self, ids: &[WorkId]) -> Result<(usize, usize), ErrorCode> {
        assert_eq!(ids, &[WorkId(1)]);
        Ok((1, 0))
    }
    fn notify_work_updated(&self, id: WorkId) {
        assert!((1..=7).contains(&id.0));
        self.updated.fetch_add(1, Ordering::Relaxed);
    }
    fn notify_suggestions_changed(&self) {
        self.suggestions_changed.fetch_add(1, Ordering::Relaxed);
    }
    fn notify_favorites_changed(&self) {
        self.favorites.fetch_add(1, Ordering::Relaxed);
    }
}
fn setup() -> (Arc<Host>, App) {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,1);
 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'private-root','test',1);
 INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'sample','sample',1,1);
 INSERT INTO editions(id,work_id,root_id,rel_path,name,format,
     size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
 VALUES(1,1,1,'private-folder','display','folder',1,1,8,'ok',1,1,1);",
        )?;
        collections::create(
            tx,
            "test",
            json!({"includeTags":[],"excludeTags":[],"ratingMin":5}),
            1,
        )?;
        benzi_core::gloss::cache::store(tx, &[("テストテスト".into(), Some("命中".into()))], 1)?;
        Ok(())
    })
    .unwrap();
    let folder = dir.path().join("private-root/private-folder");
    std::fs::create_dir_all(&folder).unwrap();
    let png=STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    for name in ["001.png", "002.png"] {
        std::fs::write(folder.join(name), &png).unwrap()
    }
    let host = Arc::new(Host {
        db,
        thumbs: Arc::new(ThumbsDb::open(dir.path()).unwrap()),
        pages: Default::default(),
        updated: 0.into(),
        suggestions_changed: 0.into(),
        favorites: 0.into(),
        dir,
    });
    let cfg = Config {
        enabled: true,
        bind_mode: "loopback".into(),
        password_hash: Some(hash_password("123456").unwrap()),
        ..Default::default()
    };
    let app = Shared::new(cfg, host.clone()).unwrap();
    (host, app)
}
struct Client {
    router: Router,
    token: String,
}
impl Client {
    fn new(a: &App) -> Self {
        Self {
            router: routes::router(a.clone()),
            token: String::new(),
        }
    }
    async fn request(
        &self,
        method: &str,
        path: &str,
        data: Value,
        extra: (&str, &str),
        status: u16,
    ) -> (HeaderMap, bytes::Bytes) {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header(extra.0, extra.1);
        if !self.token.is_empty() {
            req = req.header("authorization", format!("Bearer {}", self.token))
        }
        let res = self
            .router
            .clone()
            .oneshot(
                req.body(if data.is_null() {
                    Body::empty()
                } else {
                    Body::from(data.to_string())
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let (parts, body) = res.into_parts();
        let b = to_bytes(body, 1024 * 1024).await.unwrap();
        assert_eq!(
            parts.status,
            status,
            "{path}: {}",
            String::from_utf8_lossy(&b)
        );
        assert_eq!(parts.headers["x-frame-options"], "DENY");
        if parts
            .headers
            .get("content-type")
            .is_some_and(|h| h == "application/json")
        {
            let s = String::from_utf8_lossy(&b);
            for secret in [
                "private-root",
                "private-folder",
                "rel_path",
                "relPath",
                "rootPath",
                "C:\\",
                "J:\\",
            ] {
                assert!(!s.contains(secret), "{s}")
            }
        }
        (parts.headers, b)
    }
    async fn api(&self, m: &str, path: &str, data: Value, status: u16) -> Value {
        let (_, b) = self
            .request(
                m,
                &format!("/api/v1/{path}"),
                data,
                ("accept", "application/json"),
                status,
            )
            .await;
        if b.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&b).unwrap()
        }
    }
    async fn get(&self, path: &str) -> Value {
        let mut url = path.to_owned();
        let route = path.split('?').next().unwrap();
        if (matches!(
            route,
            "library/works" | "library/facets" | "library/collections"
        ) || route
            .strip_prefix("works/")
            .is_some_and(|id| id.parse::<i64>().is_ok()))
            && !path.contains("ratingVersion=")
        {
            url.push(if path.contains('?') { '&' } else { '?' });
            url.push_str("ratingVersion=2");
        }
        self.api("GET", &url, Value::Null, 200).await
    }
}
fn pair(a: &App) -> String {
    let p = network::create(a, "http://127.0.0.1:18420", true, false).unwrap();
    assert_eq!(p.qr.modules.len(), (p.qr.size * p.qr.size) as usize);
    assert!((now() + 295000..=now() + 300000).contains(&p.expires_at));
    p.url
        .split("pair=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap()
        .into()
}
#[tokio::test]
async fn same_device_pair_and_login() {
    let (_, app) = setup();
    let mut c = Client::new(&app);
    let base = "http://127.0.0.1:18420";
    let first = network::create(&app, base, false, false).unwrap();
    let reused = network::create(&app, base, false, false).unwrap();
    assert_eq!(
        (first.url, first.expires_at),
        (reused.url.clone(), reused.expires_at)
    );
    app.pair
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .pairing
        .expires_at = now() + 15_000;
    let renewed = network::create(&app, base, false, false).unwrap();
    assert_ne!(renewed.url, reused.url);
    let code = pair(&app);
    let data = c
        .api(
            "POST",
            "auth/pair",
            json!({"pairToken":code,"deviceId":" abc "}),
            200,
        )
        .await;
    assert!(app.pair.lock().unwrap().is_none());
    c.token = data["token"].as_str().unwrap().into();
    c.api(
        "POST",
        "auth/login",
        json!({"password":"123456","deviceId":"abc"}),
        200,
    )
    .await;
    c.api("GET", "auth/me", Value::Null, 401).await;
    assert_eq!(
        app.backend
            .db()
            .read(|db| benzi_core::db::repo::remote::list(db, now()))
            .unwrap()
            .len(),
        1
    );
}
#[tokio::test]
async fn authentication() {
    let (_, app) = setup();
    let mut c = Client::new(&app);
    assert_eq!(c.get("health").await["apiVersion"], 1);
    for (method, path) in [
        ("GET", "auth/me"),
        ("POST", "auth/logout"),
        ("GET", "library/works"),
        ("GET", "library/facets"),
        ("GET", "library/collections"),
        ("GET", "library/tags"),
        ("GET", "library/history"),
        ("GET", "library/favorites"),
        ("POST", "library/gloss"),
        ("GET", "works/1"),
        ("PUT", "works/1/rating"),
        ("PUT", "works/1/notes"),
        ("GET", "comic/editions/1/pages"),
        ("GET", "comic/editions/1/pages/0"),
        ("GET", "comic/editions/1/cover"),
        ("GET", "comic/editions/1/thumb/0"),
        ("PUT", "comic/editions/1/progress"),
        ("POST", "comic/editions/1/favorites"),
        ("DELETE", "comic/favorites/1"),
        ("GET", "audio/editions/1/tracks"),
        ("GET", "audio/editions/1/tracks/0"),
        ("PUT", "audio/editions/1/progress"),
        ("GET", "novel/editions/1/chapters"),
        ("GET", "novel/editions/1/chapters/0"),
        ("PUT", "novel/editions/1/progress"),
    ] {
        c.api(method, path, Value::Null, 401).await;
    }
    assert!(network::create(&app, "https://bad.invalid", false, false).is_err());
    let old = pair(&app);
    let fresh = pair(&app);
    c.api("POST", "auth/pair", json!({"pairToken":old}), 401)
        .await;
    let data = json!({"pairToken":fresh});
    let (h, b) = c
        .request(
            "POST",
            "/api/v1/auth/pair",
            data.clone(),
            ("x-forwarded-proto", "https"),
            200,
        )
        .await;
    let cookie = h["set-cookie"].to_str().unwrap();
    assert!(cookie.contains("HttpOnly; SameSite=Lax; Path=/; Max-Age=315360000"));
    assert!(!cookie.contains("Secure"));
    c.request(
        "GET",
        "/api/v1/auth/me",
        Value::Null,
        ("cookie", cookie.split(';').next().unwrap()),
        200,
    )
    .await;
    c.api("POST", "auth/pair", data, 401).await;
    let token = serde_json::from_slice::<Value>(&b).unwrap()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    c.api("GET", &format!("auth/me?token={token}"), Value::Null, 401)
        .await;
    c.token = token;
    assert_eq!(c.token.len(), 43);
    c.get("auth/me").await;
    c.api("POST", "auth/logout", Value::Null, 204).await;
    c.api("GET", "auth/me", Value::Null, 401).await;
    c.token.clear();
    let expired = pair(&app);
    app.pair
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .pairing
        .expires_at = now() - 1;
    c.api("POST", "auth/pair", json!({"pairToken":expired}), 401)
        .await;
    for _ in 0..2 {
        c.api("POST", "auth/pair", json!({}), 401).await;
    }
    let (h, _) = c
        .request(
            "POST",
            "/api/v1/auth/login",
            json!({"password":"123456"}),
            ("accept", "*/*"),
            200,
        )
        .await;
    assert!(h.contains_key("set-cookie"));
    for _ in 0..4 {
        c.api("POST", "auth/pair", json!({}), 401).await;
    }
    let (h, _) = c
        .request(
            "POST",
            "/api/v1/auth/pair",
            json!({}),
            ("x-forwarded-for", "192.0.2.1"),
            429,
        )
        .await;
    assert_eq!(h["retry-after"], "60");
    c.api("POST", "auth/login", json!({"password":"123456"}), 429)
        .await;
}
#[tokio::test]
async fn closing_does_not_issue_or_consume_pair_session() {
    let (host, app) = setup();
    let client = Client::new(&app);
    let data = json!({"pairToken":pair(&app)});
    app.closing
        .store(true, std::sync::atomic::Ordering::Release);
    client.api("POST", "auth/pair", data.clone(), 400).await;
    assert!(host.db.read(|c| remote::list(c, now())).unwrap().is_empty());
    // 模拟写入恢复，必须仍然可以兑换尚未消费的码。
    app.closing
        .store(false, std::sync::atomic::Ordering::Release);
    client.api("POST", "auth/pair", data.clone(), 200).await;
    client.api("POST", "auth/pair", data, 401).await;
}
#[tokio::test]
async fn previews_limit_and_order() {
    let (host, app) = setup();
    host.db.write(|tx|{
 for n in 2..=7{
 tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at,rating) VALUES(?1,?1,?1,1,1,10)",[n])?;
 tx.execute("INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
 VALUES(?1,?1,1,?1,?1,'folder',1,1,8,'ok',?1,1,1)",[n])?;
 }
 Ok(())
 }).unwrap();
    let mut c = Client::new(&app);
    c.token = c
        .api("POST", "auth/pair", json!({"pairToken":pair(&app)}), 200)
        .await["token"]
        .as_str()
        .unwrap()
        .into();
    let result = c
        .api(
            "POST",
            "works/series",
            json!({"name":"示例","workIds":[1,2,3,4,5,6,7],"autoOrdinal":true}),
            200,
        )
        .await;
    let url = format!("library/series/{}/cover", result["seriesId"]);
    c.api("PUT", &url, json!({"editionId":6}), 200).await;
    for (path, expected) in [
        ("library/collections", [7, 6, 5, 4]),
        ("library/series", [6, 1, 2, 3]),
    ] {
        let list = c.get(path).await;
        let item = if path == "library/collections" {
            list["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["name"] == "test")
                .unwrap()
        } else {
            &list["items"][0]
        };
        let covers = item["previewCovers"].as_array().unwrap();
        assert_eq!(
            covers
                .iter()
                .map(|row| row["editionId"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        assert!(covers.iter().all(|row| row["coverRev"].is_string()));
    }
}

#[tokio::test]
async fn reading_and_images() {
    let (host, app) = setup();
    let mut c = Client::new(&app);
    c.token = c
        .api("POST", "auth/pair", json!({"pairToken":pair(&app)}), 200)
        .await["token"]
        .as_str()
        .unwrap()
        .into();
    for path in [
        "settings",
        "roots",
        "backup",
        "restore",
        "comic/editions/1/ads",
        "editions/1/trash",
    ] {
        c.api("POST", path, Value::Null, 404).await;
    }
    c.api("DELETE", "comic/editions/1", Value::Null, 404).await;
    for (method, path) in [
        ("GET", "audio/editions/1/tracks"),
        ("GET", "audio/editions/1/tracks/0"),
        ("PUT", "audio/editions/1/progress"),
        ("GET", "novel/editions/1/chapters"),
        ("GET", "novel/editions/1/chapters/0"),
        ("PUT", "novel/editions/1/progress"),
    ] {
        assert_eq!(
            c.api(method, path, Value::Null, 501).await["error"]["code"],
            "not_implemented"
        )
    }
    assert_eq!(
        c.get("library/works?kind=comic&status=ok").await["items"][0]["kind"],
        "comic"
    );
    assert_eq!(c.get("library/works?collectionId=1").await["total"], 0);
    assert_eq!(c.get("library/facets?kind=comic").await["total"], 1);
    c.get("library/tags").await;
    c.get("library/collections").await;
    let v = c
        .api(
            "POST",
            "library/gloss",
            json!({"texts":["テストテスト"]}),
            200,
        )
        .await;
    assert_eq!(v["items"][0][0]["gloss"], "命中");
    assert!(c.get("health").await["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("integerRatings")));
    for path in [
        "library/works",
        "works/1",
        "library/collections",
        "library/facets",
        "library/works?ratingMin=17",
    ] {
        assert_eq!(
            c.api("GET", path, Value::Null, 400).await["error"]["code"],
            "rating_version"
        );
    }
    for data in [
        json!({"rating":17}),
        json!({"rating":null}),
        json!({"rating":6}),
        json!({"rating":6,"ratingVersion":1}),
        json!({"rating":0,"ratingVersion":2}),
        json!({"rating":11,"ratingVersion":2}),
        json!({"rating":1.5,"ratingVersion":2}),
    ] {
        c.api("PUT", "works/1/rating", data, 400).await;
    }
    c.api(
        "PUT",
        "works/1/rating-v2",
        json!({"rating":9,"ratingVersion":2}),
        200,
    )
    .await;
    let list = c.get("library/works?ratingMin=9&ratingMax=9").await;
    assert_eq!(list["ratingVersion"], 2);
    assert_eq!(list["items"][0]["rating"], 9);
    assert_eq!(c.get("works/1").await["rating"], 9);
    assert_eq!(
        c.get("library/facets?ratingMax=9").await["ratings"],
        json!([{"rating":9,"count":1}])
    );
    assert_eq!(c.get("library/works?ratingMax=8").await["total"], 0);
    for rating in [Some(1), Some(10), None] {
        let saved = c
            .api(
                "PUT",
                "works/1/rating",
                json!({"rating":rating,"ratingVersion":2}),
                200,
            )
            .await;
        assert_eq!(saved["rating"], json!(rating));
        assert_eq!(c.get("works/1").await["rating"], json!(rating));
    }
    c.api(
        "PUT",
        "works/1/rating",
        json!({"rating":6,"ratingVersion":2}),
        200,
    )
    .await;
    for path in [
        "library/works?ratingMin=6",
        "library/facets?ratingMax=6&ratingVersion=1",
        "library/works?ratingMin=0&ratingVersion=2",
        "library/works?ratingMax=11&ratingVersion=2",
        "library/works?ratingMin=1.5&ratingVersion=2",
        "library/works?ratingMin=9&ratingMax=6&ratingVersion=2",
    ] {
        c.api("GET", path, Value::Null, 400).await;
    }
    assert_eq!(
        c.get("library/works?collectionId=1&ratingMax=8&ratingVersion=2")
            .await["total"],
        1
    );
    c.api("PUT", "works/1/notes", json!({"notes":"a\r\nb"}), 200)
        .await;
    assert_eq!(c.get("works/1").await["notes"], "a\nb");
    c.api(
        "PUT",
        "works/1/notes",
        json!({"notes":"C:\\private-root\\test"}),
        200,
    )
    .await;
    c.api(
        "PUT",
        "works/1/notes",
        json!({"notes":"z".repeat(131072)}),
        413,
    )
    .await;
    c.request(
        "HEAD",
        "/api/v1/comic/editions/1/pages",
        Value::Null,
        ("accept", "*/*"),
        200,
    )
    .await;
    assert_eq!(
        host.db
            .read(|db| Ok(
                db.query_row("SELECT count(*) FROM reading_sessions", [], |r| {
                    r.get::<_, i64>(0)
                })?
            ))
            .unwrap(),
        0
    );
    let v = c.get("comic/editions/1/pages?preview=1").await;
    assert_eq!(v["pageCount"], 2);
    assert_eq!(c.get("library/history").await["entries"], json!([]));
    let v = c.get("comic/editions/1/pages").await;
    let rev = v["rev"].as_str().unwrap();
    let path = "comic/editions/1/progress";
    assert_eq!(c.api("PUT", path, json!({"page":8}), 200).await["page"], 1);
    assert_eq!(
        c.api("PUT", path, json!({"page":0,"clientUpdatedAt":1}), 200)
            .await["applied"],
        false
    );
    assert_eq!(
        c.api(
            "PUT",
            path,
            json!({"page":0,"clientUpdatedAt":1,"force":true}),
            200
        )
        .await["applied"],
        true
    );
    assert_eq!(host.updated.load(Ordering::Relaxed), 10);
    // 历史列表只展示阅读至少十秒的会话。
    host.db
        .write(|tx| {
            tx.execute(
                "UPDATE reading_sessions SET started_at=started_at-11000",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(c.get("library/history").await["entries"][0]["workId"], 1);
    c.api("POST", "comic/editions/1/favorites", json!({"page":1}), 200)
        .await;
    assert_eq!(c.get("library/favorites").await["items"][0]["pageIndex"], 1);
    assert_eq!(
        c.get("comic/editions/1/pages?preview=1").await["favoritePages"][0]["id"],
        1
    );
    // 作品级收藏保留首次记录，即使后来版本中的索引与之不同。
    host.db
        .write(|tx| {
            tx.execute("UPDATE page_favorites SET page_index=0 WHERE id=1", [])?;
            Ok(())
        })
        .unwrap();
    let duplicate = c
        .api("POST", "comic/editions/1/favorites", json!({"page":1}), 200)
        .await;
    assert_eq!(duplicate["id"], 1);
    assert_eq!(duplicate["pageIndex"], 0);
    c.api("DELETE", "comic/favorites/1", Value::Null, 204).await;
    assert_eq!(host.favorites.load(Ordering::Relaxed), 3);
    for q in ["original", "high", "medium", "data_saver", "medium"] {
        let path = format!("/api/v1/comic/editions/1/pages/0?v={rev}&quality={q}");
        let (h, b) = c
            .request("GET", &path, Value::Null, ("accept", "*/*"), 200)
            .await;
        assert_eq!(
            h["x-benzi-image-mode"],
            if q == "original" { "original" } else { "webp" }
        );
        assert!(h["cache-control"].to_str().unwrap().contains("immutable"));
        assert_eq!(benzi_core::thumbs::page_dimensions(&b), Some((1, 1)));
        if q == "original" {
            assert_eq!(
                b.as_ref(),
                std::fs::read(host.dir.path().join("private-root/private-folder/001.png"))
                    .unwrap()
                    .as_slice()
            );
        }
        c.request(
            "GET",
            &path,
            Value::Null,
            ("if-none-match", h["etag"].to_str().unwrap()),
            304,
        )
        .await;
    }
    assert_eq!(app.images.lock().unwrap().hits, 1);
    c.request(
        "GET",
        "/api/v1/comic/editions/1/thumb/0?w=192",
        Value::Null,
        ("accept", "*/*"),
        200,
    )
    .await;
    c.api("GET", "comic/editions/1/cover", Value::Null, 404)
        .await;
    use benzi_core::db::repo::{thumbs, EditionId};
    let bytes = benzi_core::thumbs::render_page_webp(
        &std::fs::read(host.dir.path().join("private-root/private-folder/001.png")).unwrap(),
        128,
        80,
    )
    .unwrap();
    let cover = thumbs::Cover {
        rev: rev.to_owned(),
        bytes: bytes.clone(),
    };
    host.thumbs
        .write(move |tx| {
            thumbs::put(
                tx,
                &thumbs::NewCover {
                    edition_id: EditionId(1),
                    cover,
                    page_index: 0,
                    width: 1,
                    height: 1,
                    created_at: 1,
                },
            )
        })
        .unwrap();
    let (headers, body) = c
        .request(
            "GET",
            "/api/v1/comic/editions/1/cover?v=stale",
            Value::Null,
            ("accept", "*/*"),
            200,
        )
        .await;
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(body, bytes);
}
#[test]
fn sliding_window_and_capacity() {
    use routes::ApiError;
    let mut limits = auth::Limits::default();
    let ip = std::net::Ipv4Addr::LOCALHOST.into();
    for i in 1..=10 {
        let outcome = limits.check(ip, i * 60000, true);
        match i {
            1..=4 => outcome.unwrap(),
            5..=9 => assert!(matches!(outcome, Err(ApiError::Limited(60)))),
            _ => assert!(matches!(outcome, Err(ApiError::Limited(300)))),
        }
    }
    limits.check(ip, 1600000, true).unwrap();
    for i in 1..4096 {
        limits
            .check(std::net::Ipv4Addr::from(i as u32).into(), 1600000, true)
            .unwrap();
    }
    let extra = std::net::Ipv4Addr::from(5000u32).into();
    assert!(limits.check(extra, 1600000, true).is_err());
    limits.check(extra, 2600000, true).unwrap();
}

#[tokio::test]
async fn trusted_proxy_and_revoke() {
    let (host, mut app) = setup();
    Arc::get_mut(&mut app).unwrap().cfg.trust_proxy = true;
    let mut c = Client::new(&app);
    let (h, b) = c
        .request(
            "POST",
            "/api/v1/auth/login",
            json!({"password":"123456"}),
            ("x-forwarded-proto", "https"),
            200,
        )
        .await;
    assert!(h["set-cookie"].to_str().unwrap().ends_with("; Secure"));
    c.token = serde_json::from_slice::<Value>(&b).unwrap()["token"]
        .as_str()
        .unwrap()
        .into();
    c.get("auth/me").await;
    assert_eq!(host.db.write(|tx| remote::revoke(tx, None)).unwrap(), 1);
    c.api("GET", "auth/me", Value::Null, 401).await;
}

#[test]
fn loopback_shutdown() {
    let (host, a) = setup();
    let mut cfg = a.cfg.clone();
    cfg.port = 0;
    let mut handle = RemoteServerHandle::start(cfg, host).unwrap();
    let addr = handle.local_addr();
    assert!(addr.ip().is_loopback());
    // 只访问本测试分配的环回端口，验证实际 TCP 服务与路由接线。
    use std::io::{Read, Write};
    let mut stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
        .write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).unwrap();
    assert!(reply.starts_with("HTTP/1.1 200") && reply.contains("\"apiVersion\":1"));
    drop(stream);
    handle.shutdown();
    TcpListener::bind(addr).unwrap();
}
#[tokio::test]
async fn assets_and_traversal() {
    let (host, mut a) = setup();
    let root = host.dir.path().join("web");
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(root.join("index.html"), "spa").unwrap();
    std::fs::write(root.join("assets/a.js"), "js").unwrap();
    Arc::get_mut(&mut a).unwrap().dist = Some(root);
    let c = Client::new(&a);
    for (path, status) in [
        ("/", 302),
        ("/mobile/", 200),
        ("/mobile/reader/1", 200),
        ("/mobile/assets/a.js", 200),
        ("/mobile/%2e%2e/secret", 400),
        ("/mobile/a%5cb", 400),
    ] {
        let (h, _) = c
            .request("GET", path, Value::Null, ("accept", "*/*"), status)
            .await;
        if status == 200 {
            assert_eq!(
                h["cache-control"].to_str().unwrap().contains("immutable"),
                path.ends_with(".js")
            )
        }
    }
}

#[tokio::test]
async fn remote_roles_and_management() {
    let (host, mut app) = setup();
    let base = "http://127.0.0.1:18420";
    assert!(network::create(&app, base, false, true).is_err());
    Arc::get_mut(&mut app).unwrap().cfg.guest_password_hash =
        Some(hash_password("654321").unwrap());
    {
        let c = Client::new(&app);
        c.api("POST", "auth/login", json!({"password":"654321"}), 401)
            .await;
        c.api("GET", "library/series", Value::Null, 401).await;
        for op in ["series", "trash"] {
            c.api(
                "POST",
                &format!("works/{op}"),
                json!({"workIds":[1],"name":"示例"}),
                401,
            )
            .await;
        }
    }
    Arc::get_mut(&mut app).unwrap().cfg.guest_enabled = true;
    let mut c = Client::new(&app);
    let pair = network::create(&app, base, false, true).unwrap();
    let token = pair
        .url
        .split("pair=")
        .nth(1)
        .unwrap()
        .split('&')
        .next()
        .unwrap();
    let (rh, b) = c
        .request(
            "POST",
            "/api/v1/auth/pair",
            json!({"pairToken":token}),
            ("accept", "application/json"),
            200,
        )
        .await;
    assert!(rh["set-cookie"]
        .to_str()
        .unwrap()
        .contains("Max-Age=2592000"));
    let result: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(result["role"], "reader");
    assert_eq!(result["userId"], 1);
    assert!(!benzi_core::db::repo::remote::is_permanent(
        result["expiresAt"].as_i64().unwrap()
    ));
    c.token = result["token"].as_str().unwrap().to_owned();
    assert_eq!(c.get("auth/me").await["role"], "reader");
    for path in ["works/1/rating", "works/1/rating-v2"] {
        c.api("PUT", path, json!({"rating":9,"ratingVersion":2}), 403)
            .await;
    }
    c.get("library/series?q=&limit=20").await;
    host.db.write(|tx|{
        tx.execute_batch("INSERT INTO page_marks(edition_id,page_index,kind,source,created_at)
            VALUES(1,2,'ad','manual',1),(1,0,'ad','auto',1),(1,1,'not_ad','manual',1);
            INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
            VALUES(1,'author','示例','示例',0.8,'title','pending',1,1),
                  (1,'author','忽略','忽略',0.7,'title','rejected',1,1);")?;
        Ok(())
    }).unwrap();
    let detail = c.get("works/1").await;
    assert_eq!(detail["addedAt"], 1);
    assert_eq!(detail["editions"][0]["adPages"], json!([0, 2]));
    assert_eq!(
        detail["suggestions"],
        json!([{"id":1,"namespace":"author","name":"示例","source":"title","confidence":0.8}])
    );
    assert!(detail.get("lastReadAt").unwrap().is_null());
    host.db.write(|tx|{
tx.execute_batch("INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count)
VALUES(1,0,12000,0,2,2,8),(1,16000,28000,2,5,5,8);
INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES(1,5,8,28000);")?;
Ok(())
}).unwrap();
    assert_eq!(c.get("works/1").await["lastReadAt"], 28000);
    let history = c.get("library/history?limit=1").await;
    assert!(history["next"].is_null());
    assert_eq!(history["entries"][0]["sessionCount"], 2);
    assert_eq!(history["entries"][0]["endPage"], 5);
    assert_eq!(history["entries"][0]["pageCount"], 8);
    assert_eq!(history["entries"][0]["endedAt"], 28000);
    let entry = &history["entries"][0];
    assert_eq!(entry["startedAt"], 16000);
    assert_eq!(entry["id"], entry["sessionId"]);
    let deletion = format!("library/history/{}", entry["sessionId"]);
    for (password, role) in [("654321", "reader"), ("123456", "admin")] {
        let result = c
            .api("POST", "auth/login", json!({"password":password}), 200)
            .await;
        assert_eq!(result["role"], role);
        assert_eq!(result["userId"], 1);
        c.token = result["token"].as_str().unwrap().into();
        assert_eq!(c.get("auth/me").await["role"], role);
        let body = json!({"workIds":[1],"name":"示例"});
        assert_eq!(c.get("update/check").await["latestVersion"], "2");
        if role == "reader" {
            c.api("DELETE", &deletion, Value::Null, 403).await;
            c.api("POST", "works/1/tags/1/accept", Value::Null, 403)
                .await;
            c.api("DELETE", "works/1/tags/1/ignore", Value::Null, 403)
                .await;
            c.api("DELETE", "library/series/1", Value::Null, 403).await;
            c.api("PUT", "library/series/1/cover", json!({"editionId":1}), 403)
                .await;
            c.api("PATCH", "library/series/1", json!({"name":"拒绝"}), 403)
                .await;
            for op in ["series", "trash"] {
                assert_eq!(
                    c.api("POST", &format!("works/{op}"), body.clone(), 403)
                        .await["error"]["code"],
                    "forbidden"
                );
            }
        } else {
            assert_eq!(
                c.api("POST", "works/series", body, 200).await["assigned"],
                1
            );
            assert_eq!(c.get("library/series").await["items"][0]["workCount"], 1);
            assert_eq!(host.updated.load(Ordering::Relaxed), 1);
            let item = &c.get("library/series").await["items"][0];
            assert_eq!(item["coverEditionId"], 1);
            assert!(item["coverRev"].is_string());
            let url = format!("library/series/{}", item["seriesId"]);
            assert_eq!(
                c.api("PATCH", &url, json!({"name":" 新名 "}), 200).await["name"],
                "新名"
            );
            assert_eq!(host.updated.load(Ordering::Relaxed), 2);
            c.api(
                "POST",
                "works/series",
                json!({"workIds":[1],"name":"Other"}),
                200,
            )
            .await;
            c.api("PATCH", &url, json!({"name":" other "}), 409).await;
            c.api("PATCH", &url, json!({"name":" "}), 400).await;
            let series_id = item["seriesId"].as_i64().unwrap();
            host.db.write(move|tx|{
                tx.execute_batch("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(2,'b','b',1,1),(3,'c','c',1,1);
                    INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
                    VALUES(2,2,1,'b','b','folder',2,1,8,'ok',1,1,1),(3,3,1,'c','c','folder',3,1,8,'missing',1,1,1);")?;
                tx.execute("UPDATE work_series SET ordinal=NULL WHERE series_id=?1",[series_id])?;
                tx.execute("INSERT INTO work_series(work_id,series_id,ordinal,source) VALUES(2,?1,2,'manual'),(3,?1,1,'manual')",[series_id])?;
                Ok(())
            }).unwrap();
            assert_eq!(
                c.get("library/series").await["items"][0]["coverEditionId"],
                2
            );
            assert_eq!(
                c.api("POST", "works/trash", json!({"workIds":[1,1]}), 200)
                    .await,
                json!({"trashed":1,"failed":0})
            );
            c.api(
                "POST",
                "works/series",
                json!({"workIds":[1],"name":" ".repeat(20)}),
                400,
            )
            .await;
            c.api(
                "POST",
                "works/series",
                json!({"workIds":[1],"name":"a".repeat(129)}),
                400,
            )
            .await;
            c.api("POST", "works/trash", json!({"workIds":vec![1;101]}), 400)
                .await;
            host.db.write(|tx|{
                tx.execute_batch("WITH RECURSIVE pages(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM pages WHERE n<7)
                    INSERT INTO page_marks(edition_id,page_index,kind,source,created_at) SELECT 2,n,'ad','auto',1 FROM pages;")?;
                Ok(())
            }).unwrap();
            assert_eq!(
                c.get("library/series").await["items"][0]["coverEditionId"],
                1
            );
            host.db
                .write(|tx| {
                    tx.execute("DELETE FROM page_marks WHERE edition_id=2", [])?;
                    Ok(())
                })
                .unwrap();
            c.api("DELETE", &deletion, Value::Null, 204).await;
            assert_eq!(
                c.get("library/history").await["entries"][0]["endedAt"],
                12000
            );
            let before = host.updated.load(Ordering::Relaxed);
            c.api("POST", "works/2/tags/1/accept", Value::Null, 404)
                .await;
            c.api("POST", "works/1/tags/1/accept", Value::Null, 204)
                .await;
            host.db
                .write(|tx| {
                    tx.execute("UPDATE tag_suggestions SET state='pending' WHERE id=2", [])?;
                    collections::create(
                        tx,
                        "all",
                        json!({"includeTags":[],"excludeTags":[],"status":"all","sort":"title","descending":false}),
                        1,
                    )?;
                    Ok(())
                })
                .unwrap();
            c.api("DELETE", "works/1/tags/2/ignore", Value::Null, 204)
                .await;
            assert_eq!(host.updated.load(Ordering::Relaxed), before + 2);
            assert_eq!(host.suggestions_changed.load(Ordering::Relaxed), 2);
            assert_eq!(c.get("works/1").await["suggestions"], json!([]));
            let items = c.get("library/collections").await;
            let all = items["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == "all")
                .unwrap();
            assert_eq!(all["previewCovers"].as_array().unwrap().len(), 2);
            assert_eq!(all["previewCovers"][0]["editionId"], 2);
            let cover = format!("{url}/cover");
            c.api("PUT", &cover, json!({"editionId":3}), 400).await;
            c.api("PUT", &cover, json!({"editionId":999}), 400).await;
            assert_eq!(
                c.api("PUT", &cover, json!({"editionId":1}), 200).await["coverEditionId"],
                1
            );
            let previews = &c.get("library/series").await["items"][0]["previewCovers"];
            assert_eq!(previews.as_array().unwrap().len(), 2);
            assert_eq!(previews[0]["editionId"], 1);
            assert!(previews[0]["coverRev"].is_string());
            assert_eq!(previews[1]["editionId"], 2);
            assert_eq!(
                c.api("PUT", &cover, json!({"editionId":null}), 200).await["coverEditionId"],
                2
            );
            c.api("DELETE", &url, Value::Null, 204).await;
            assert_eq!(
                c.get("library/series").await["items"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
            c.get("works/1").await;
            c.api("POST", "works/trash", json!({"workIds":[]}), 400)
                .await;
        }
    }
}

#[tokio::test]
async fn series_and_grouped_favorites_paging() {
    let (host, mut app) = setup();
    let cfg = &mut Arc::get_mut(&mut app).unwrap().cfg;
    cfg.guest_enabled = true;
    cfg.guest_password_hash = Some(hash_password("654321").unwrap());
    let mut c = Client::new(&app);
    for url in [
        "library/works?seriesId=1",
        "library/favorites?groupBy=work",
        "library/favorites?groupBy=work&workId=1",
    ] {
        c.api("GET", url, Value::Null, 401).await;
    }
    c.token = c
        .api("POST", "auth/pair", json!({"pairToken":pair(&app)}), 200)
        .await["token"]
        .as_str()
        .unwrap()
        .into();
    host.db.write(|tx|{
        tx.execute_batch("INSERT INTO series(id,name,name_norm,source,created_at) VALUES(1,'a','a','manual',1),(2,'b','b','manual',1);
            INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(2,'b','b',1,1),(3,'c','c',1,1);
            INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
            VALUES(2,2,1,'b','b','folder',2,1,8,'ok',1,1,1),(3,3,1,'c','c','folder',3,1,8,'ok',1,1,1);
            INSERT INTO work_series(work_id,series_id,ordinal,source) VALUES
            (1,1,NULL,'manual'),(1,2,1,'manual'),(3,1,2.5,'manual'),(2,1,2.5,'manual');
            INSERT INTO page_favorites(work_id,edition_id,page_name,page_index,created_at) VALUES(2,2,'x',3,1);")?;
        for i in 0..80 {
            tx.execute("INSERT INTO page_favorites(work_id,edition_id,page_name,page_index,created_at) VALUES(1,1,?1,?2,2)",rusqlite::params![format!("folder/{i}"),i])?;
        }
        Ok(())
    }).unwrap();
    for (offset, id) in [2, 3, 1].into_iter().enumerate() {
        let page = c
            .get(&format!("library/works?seriesId=1&limit=1&offset={offset}"))
            .await;
        assert_eq!(page["seriesOrdinals"], true);
        assert_eq!(page["items"][0]["workId"], id);
        assert_eq!(
            page["items"][0].get("ordinal"),
            Some(&if id == 1 { Value::Null } else { json!(2.5) })
        );
    }
    assert_eq!(
        c.get("library/works?seriesId=2").await["items"][0]["ordinal"],
        json!(1.0)
    );
    let url = "library/favorites?groupBy=work";
    let page = c.get(&format!("{url}&limit=1")).await;
    assert_eq!(page["groupedByWork"], true);
    assert_eq!(page["groups"][0]["count"], 80);
    assert_eq!(page["groups"][0]["items"].as_array().unwrap().len(), 4);
    assert_eq!(page["groups"][0]["items"][0]["pageName"], "79");
    let next = c.get(&format!("{url}&limit=1&offset=1")).await;
    assert_eq!(next["groups"][0]["workId"], 2);
    let empty = c.get(&format!("{url}&offset=2")).await;
    assert_eq!(empty["groups"], json!([]));
    assert_eq!(empty["workCount"], 2);
    assert_eq!(empty["favoriteCount"], 81);
    for (start, len) in [(4, 60), (64, 16), (80, 0)] {
        let group = c.get(&format!("{url}&workId=1&offset={start}")).await;
        let items = group["groups"][0]["items"].as_array().unwrap();
        assert_eq!(items.len(), len);
        for (i, item) in items.iter().enumerate() {
            assert_eq!(item["pageIndex"], 79 - start - i);
            assert_eq!(item["editionId"], 1);
        }
    }
    c.api("GET", &format!("{url}&limit=21"), Value::Null, 400)
        .await;
    assert_eq!(c.get("library/favorites?limit=1").await["total"], 81);
    assert_eq!(
        c.get(&format!("{url}&workId=999")).await["groups"],
        json!([])
    );

    // 访客可读取同一分页契约，不能借新接口提升整理权限。
    let mut guest = Client::new(&app);
    let identity = guest
        .api("POST", "auth/login", json!({"password":"654321"}), 200)
        .await;
    assert_eq!(identity["role"], "reader");
    guest.token = identity["token"].as_str().unwrap().into();
    for path in [
        "library/works?seriesId=1",
        url,
        "library/favorites?groupBy=work&workId=1",
    ] {
        assert_eq!(guest.get(path).await, c.get(path).await);
    }
    guest
        .api("DELETE", "library/series/1", Value::Null, 403)
        .await;

    // 版本删除后，收藏保留原页码并标记不可用。
    host.db
        .write(|tx| {
            tx.execute("DELETE FROM editions WHERE id=2", [])?;
            Ok(())
        })
        .unwrap();
    let unavailable = c.get(&format!("{url}&workId=2")).await;
    let item = &unavailable["groups"][0]["items"][0];
    assert_eq!(item["editionId"], Value::Null);
    assert_eq!(item["available"], false);
    assert_eq!(item["pageIndex"], 3);
}
