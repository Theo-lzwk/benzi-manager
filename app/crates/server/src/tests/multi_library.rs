use super::reader_permissions::snapshot;
use super::*;
use benzi_core::{
    db::registration::identity,
    remote_access::{Grant, RemoteAccess},
};
use tower_http::set_header::SetRequestHeaderLayer;

mod reading_tags;

struct Libraries {
    access: Arc<RemoteAccess>,
    first: Arc<Host>,
    second: Arc<Host>,
    a: Grant,
    b: Grant,
    writable: AtomicUsize,
    deny_read: AtomicBool,
    pause: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
}
impl ServerHost for Libraries {
    fn supports_reading_tags(&self) -> bool {
        true
    }
    fn access(&self) -> Arc<RemoteAccess> {
        self.access.clone()
    }
    fn summary(&self, uid: &str, generation: u64) -> Option<LibrarySummary> {
        let name = if uid == self.a.library_uid && generation == 1 {
            "甲"
        } else if uid == self.b.library_uid && generation == 2 {
            "乙"
        } else {
            return None;
        };
        Some(LibrarySummary {
            name: name.into(),
            icon: "books".into(),
            work_count: 1,
            unavailable: false,
        })
    }
    fn resolve(
        &self,
        uid: &str,
        generation: u64,
        read_only: bool,
    ) -> Option<Arc<dyn ServerBackend>> {
        self.summary(uid, generation)?;
        if !read_only {
            self.writable.fetch_add(1, Ordering::Relaxed);
        } else if self.deny_read.load(Ordering::Relaxed) {
            return None;
        }
        if let Some((started, finish)) = self.pause.lock().unwrap().take() {
            started.send(()).unwrap();
            finish.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        Some(if uid == self.a.library_uid {
            self.first.clone()
        } else {
            self.second.clone()
        })
    }
}

fn setup_libraries() -> (Arc<Libraries>, App, Client) {
    let (first, legacy) = setup();
    let (second, _) = setup();
    let mut cfg = legacy.cfg.clone();
    cfg.guest_enabled = true;
    let persisted = cfg.clone();
    first
        .db
        .write(move |tx| remote::set(tx, persisted, now()))
        .unwrap();
    let token = auth::token().unwrap();
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(token.as_bytes()).into();
    first
        .db
        .write(move |tx| remote::create_role_session(tx, hash, "旧端", "", None, now(), "admin"))
        .unwrap();
    let a = Grant {
        library_uid: first.db.read(identity).unwrap(),
        data_generation: 1,
        role: "admin".into(),
    };
    let b = Grant {
        library_uid: second.db.read(identity).unwrap(),
        data_generation: 2,
        role: "reader".into(),
    };
    let access = Arc::new(
        RemoteAccess::open(
            first.dir.path(),
            Some((&first.db, &a.library_uid, 1)),
            now(),
        )
        .unwrap(),
    );
    let host = Arc::new(Libraries {
        first,
        second,
        a,
        b,
        access: access.clone(),
        writable: 0.into(),
        deny_read: false.into(),
        pause: Mutex::default(),
    });
    let app = Shared::from_source(cfg, Source::Hosted(host.clone(), access)).unwrap();
    let mut old = Client::new(&app);
    old.token = token;
    (host, app, old)
}
fn context(grant: &Grant, list: &Value) -> Value {
    json!({"libraryUid":grant.library_uid,"dataGeneration":grant.data_generation.to_string(),"selectionEpoch":list["selectionEpoch"]})
}
fn scoped(client: &Client, ctx: &Value) -> Client {
    let mut router = client.router.clone();
    for (key, name) in [
        ("libraryUid", "x-library-uid"),
        ("dataGeneration", "x-data-generation"),
        ("selectionEpoch", "x-selection-epoch"),
    ] {
        router = router.layer(SetRequestHeaderLayer::overriding(
            http::HeaderName::from_static(name),
            http::HeaderValue::from_str(ctx[key].as_str().unwrap()).unwrap(),
        ));
    }
    Client {
        router,
        token: client.token.clone(),
    }
}
fn media(ctx: &Value, path: &str, rev: &str) -> String {
    format!(
        "/api/v1/comic/editions/1/{path}?v={rev}&libraryUid={}&dataGeneration={}&selectionEpoch={}",
        ctx["libraryUid"].as_str().unwrap(),
        ctx["dataGeneration"].as_str().unwrap(),
        ctx["selectionEpoch"].as_str().unwrap()
    )
}

#[tokio::test]
async fn scoped_access_and_same_id_media() {
    let (host, app, old) = setup_libraries();
    let me = old.get("auth/me").await;
    assert!(me["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("multiLibrary")));
    let id = me["sessionId"].as_i64();
    old.api("HEAD", "libraries", Value::Null, 200).await;
    old.get("health").await;
    old.api("PUT", "works/1/notes", json!({"notes":"原库"}), 200)
        .await;
    let initial = old.get("libraries").await;
    assert_eq!(initial["libraries"].as_array().unwrap().len(), 1);
    assert_eq!(initial["libraryUid"], host.a.library_uid);
    assert_eq!(initial["libraries"][0]["workCount"], "1");
    old.api("GET", "library/history", Value::Null, 409).await;
    let forbidden = old
        .api("POST", "libraries/select", context(&host.b, &initial), 404)
        .await;
    let mut missing = context(&host.b, &initial);
    missing["libraryUid"] = json!("f".repeat(32));
    assert_eq!(
        forbidden,
        old.api("POST", "libraries/select", missing, 404).await
    );
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[host.a.clone(), host.b.clone()], now())
        .unwrap();
    old.api("POST", "libraries/select", context(&host.b, &initial), 409)
        .await;
    let list = old.get("libraries").await;
    let a = context(&host.a, &list);
    let first = scoped(&old, &a);
    assert_eq!(first.get("works/1").await["notes"], "原库");
    let pages = first.get("comic/editions/1/pages?preview=1").await;
    let rev = pages["rev"].as_str().unwrap();
    let url_a = media(&a, "pages/0", rev);
    let (headers, _) = old
        .request("GET", &url_a, Value::Null, ("accept", "*/*"), 200)
        .await;
    let etag = ("if-none-match", headers["etag"].to_str().unwrap());
    assert_eq!(headers["cache-control"], "no-store");
    old.request("HEAD", &url_a, Value::Null, etag, 304).await;
    old.request(
        "GET",
        &format!("{url_a}&selectionEpoch=1"),
        Value::Null,
        etag,
        409,
    )
    .await;
    old.request("GET", &url_a, Value::Null, ("x-data-generation", "7"), 409)
        .await;
    let target = context(&host.b, &list);
    let stale_reader = scoped(&old, &target);
    stale_reader
        .api("PUT", "works/1/notes", Value::Null, 403)
        .await;
    stale_reader
        .api("GET", "library/history", Value::Null, 409)
        .await;
    old.request(
        "POST",
        "/api/v1/libraries/select",
        target.clone(),
        ("origin", "https://invalid.example"),
        403,
    )
    .await;
    let selected = old.api("POST", "libraries/select", target, 200).await;
    let b = context(&host.b, &selected);
    let second = scoped(&old, &b);
    old.request("GET", &url_a, Value::Null, etag, 409).await;
    first
        .api("PUT", "works/1/notes", json!({"notes":null}), 409)
        .await;
    let before = snapshot(&host.second);
    assert_eq!(second.get("works/1").await["notes"], Value::Null);
    assert_eq!(second.get("comic/editions/1/pages").await["rev"], rev);
    store_cover(&host.second, rev);
    for suffix in ["pages/0", "thumb/0", "cover"] {
        let url = media(&b, suffix, rev);
        let (headers, _) = old.request("GET", &url, Value::Null, etag, 200).await;
        assert_ne!(headers["etag"], etag.1);
        old.request(
            "HEAD",
            &url,
            Value::Null,
            ("if-none-match", headers["etag"].to_str().unwrap()),
            304,
        )
        .await;
        old.request("GET", &media(&b, suffix, "old"), Value::Null, etag, 409)
            .await;
    }
    for (method, path) in [
        ("PUT", "works/1/notes"),
        ("PUT", "works/1/rating-v2"),
        ("POST", "works/trash"),
        ("DELETE", "works/1/tags/1"),
        ("POST", "works/1/tags/1/accept"),
        ("DELETE", "works/1/tags/1/ignore"),
        ("PATCH", "library/series/1"),
        ("DELETE", "library/history/1"),
        ("POST", "works/series"),
        ("POST", "library/refresh"),
        ("GET", "library/refresh?jobs=1"),
        ("HEAD", "library/refresh?jobs=1"),
        ("PUT", "comic/editions/1/progress"),
        ("POST", "comic/editions/1/favorites"),
        ("DELETE", "comic/favorites/1"),
    ] {
        second.api(method, path, Value::Null, 403).await;
    }
    assert_eq!(snapshot(&host.second), before);
    host.access
        .gate()
        .unwrap()
        .remove_library(&host.b.library_uid)
        .unwrap();
    old.request("HEAD", &media(&b, "pages/0", rev), Value::Null, etag, 404)
        .await;
    let cleared = old.get("libraries").await;
    assert!(cleared["libraryUid"].is_null());
    let back = old
        .api("POST", "libraries/select", context(&host.a, &cleared), 200)
        .await;
    first.api("GET", "library/history", Value::Null, 409).await;
    assert_eq!(
        scoped(&old, &context(&host.a, &back)).get("works/1").await["notes"],
        "原库"
    );
    old.api("POST", "auth/logout", Value::Null, 204).await;
    old.request("GET", &url_a, Value::Null, etag, 401).await;
    assert!(app.capabilities().contains(&"multiLibrary"));
}

#[tokio::test]
async fn reader_negotiation_empty_grants_and_replacement() {
    let (host, app, old) = setup_libraries();
    host.access
        .gate()
        .unwrap()
        .set_grants(None, &[], now())
        .unwrap();
    let mut guest = Client::new(&app);
    let code = pair_for(&app, true);
    let login = guest
        .api(
            "POST",
            "auth/pair",
            json!({"pairToken":code,"deviceId":"test-guest"}),
            200,
        )
        .await;
    guest.token = login["token"].as_str().unwrap().into();
    guest.api("GET", "library/history", Value::Null, 404).await;
    let empty = guest.get("libraries").await;
    assert_eq!(empty["libraries"], json!([]));
    assert!(empty["libraryUid"].is_null());
    host.access
        .gate()
        .unwrap()
        .set_grants(
            login["sessionId"].as_i64(),
            std::slice::from_ref(&host.a),
            now(),
        )
        .unwrap();
    let list = guest.get("libraries").await;
    assert_eq!(list["libraries"][0]["role"], "reader");
    let selected = guest
        .api("POST", "libraries/select", context(&host.a, &list), 200)
        .await;
    let ctx = context(&host.a, &selected);
    let read = scoped(&guest, &ctx);
    read.get("library/history").await;
    read.api("PUT", "works/1/notes", json!({"notes":"访客"}), 403)
        .await;
    old.get("library/history").await;
    let replacement = guest
        .api(
            "POST",
            "auth/login",
            json!({"password":"123456","deviceId":"test-guest"}),
            200,
        )
        .await;
    read.api("GET", "library/history", Value::Null, 401).await;
    guest.token = replacement["token"].as_str().unwrap().into();
    assert_eq!(guest.get("libraries").await["libraries"], json!([]));
    old.get("library/history").await;
    app.closing.store(true, Ordering::Release);
    old.api("GET", "library/history", Value::Null, 503).await;
}

#[tokio::test]
async fn disconnect_does_not_unlock_in_flight_write() {
    use std::{io::Write, net::TcpStream, sync::mpsc};
    let (host, app, old) = setup_libraries();
    let mut cfg = app.cfg.clone();
    cfg.port = 0;
    let mut handle = RemoteServerHandle::start_host(cfg, host.clone()).unwrap();
    let mut socket =
        TcpStream::connect_timeout(&handle.local_addr(), Duration::from_secs(3)).unwrap();
    let (started, waiting) = mpsc::channel();
    let (finish, resume) = mpsc::channel();
    *host.pause.lock().unwrap() = Some((started, resume));
    let body = r#"{"notes":"pending"}"#;
    write!(socket,"PUT /api/v1/works/1/notes HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",old.token,body.len(),body).unwrap();
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(socket);
    let (done, revoked) = mpsc::channel();
    let access = host.access.clone();
    let first = host.first.clone();
    let thread = std::thread::spawn(move || {
        let guard = access.gate().unwrap();
        guard.revoke(None).unwrap();
        done.send(first.updated.load(Ordering::Relaxed)).unwrap();
    });
    assert_eq!(
        revoked.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    finish.send(()).unwrap();
    assert_eq!(revoked.recv_timeout(Duration::from_secs(5)).unwrap(), 1);
    thread.join().unwrap();
    old.api("GET", "library/history", Value::Null, 401).await;
    handle.shutdown();
}

#[tokio::test]
async fn pairing_is_bound_to_authorization_at_issue() {
    let (host, app, client) = setup_libraries();
    let exchange =
        |token: String, status| client.api("POST", "auth/pair", json!({"pairToken":token}), status);
    let previous = pair(&app);
    host.access
        .gate()
        .unwrap()
        .set_grants(None, &[host.a.clone(), host.b.clone()], now())
        .unwrap();
    exchange(previous, 401).await;
    let fresh = pair(&app);
    host.access.gate().unwrap().revoke(None).unwrap();
    let replaced = network::create(&app, "http://127.0.0.1:18420", false, false).unwrap();
    assert!(!replaced.url.contains(&fresh));
    exchange(fresh, 401).await;
    let login = exchange(pair(&app), 200).await;
    let mut granted = Client::new(&app);
    granted.token = login["token"].as_str().unwrap().into();
    assert_eq!(
        granted.get("libraries").await["libraries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let code = pair(&app);
    app.closing.store(true, Ordering::Release);
    exchange(code, 400).await;
    assert!(network::create(&app, "http://127.0.0.1:18420", false, false).is_err());
}

#[tokio::test]
async fn selecting_or_reading_as_guest_never_activates_writer() {
    let (host, app, old) = setup_libraries();
    let id = old.get("auth/me").await["sessionId"].as_i64();
    let mut reader = Client::new(&app);
    let login = reader
        .api(
            "POST",
            "auth/pair",
            json!({"pairToken":pair_for(&app,true)}),
            200,
        )
        .await;
    reader.token = login["token"].as_str().unwrap().into();
    // 旧客户端没有库字段。访客与在原库降级为只读的管理员均不得走写服务。
    reader.get("works/1").await;
    let mut capped = host.a.clone();
    capped.role = "reader".into();
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[capped], now())
        .unwrap();
    old.get("library/works").await;
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[host.a.clone(), host.b.clone()], now())
        .unwrap();
    let start = old.get("libraries").await;
    let original = old
        .api("POST", "libraries/select", context(&host.a, &start), 200)
        .await;
    let target = context(&host.b, &original);
    // 冷库登记可见，但实际打开失败或文件已变化时，不能改变选择及代次。
    host.deny_read.store(true, Ordering::Relaxed);
    old.api("POST", "libraries/select", target.clone(), 404)
        .await;
    host.deny_read.store(false, Ordering::Relaxed);
    host.second.invalid_read.store(true, Ordering::Relaxed);
    old.api("POST", "libraries/select", target.clone(), 404)
        .await;
    assert_eq!(old.get("libraries").await, original);
    host.second.invalid_read.store(false, Ordering::Relaxed);
    let selected = old.api("POST", "libraries/select", target, 200).await;
    let b = context(&host.b, &selected);
    let client = scoped(&old, &b);
    let before = snapshot(&host.second);
    for path in [
        "library/works",
        "library/collections",
        "works/1",
        "library/history",
    ] {
        client.get(path).await;
    }
    let pages = client.get("comic/editions/1/pages").await;
    let rev = pages["rev"].as_str().unwrap();
    store_cover(&host.second, rev);
    for suffix in ["cover", "thumb/0", "pages/0"] {
        let url = media(&b, suffix, rev);
        let (headers, _) = old
            .request("GET", &url, Value::Null, ("accept", "*/*"), 200)
            .await;
        host.second.invalid_read.store(true, Ordering::Relaxed);
        old.request(
            "HEAD",
            &url,
            Value::Null,
            ("if-none-match", headers["etag"].to_str().unwrap()),
            404,
        )
        .await;
        host.second.invalid_read.store(false, Ordering::Relaxed);
    }
    host.deny_read.store(true, Ordering::Relaxed);
    client.api("GET", "library/history", Value::Null, 404).await;
    assert_eq!(snapshot(&host.second), before);
    assert_eq!(host.writable.load(Ordering::Relaxed), 0);
    host.deny_read.store(false, Ordering::Relaxed);
    let back = old
        .api("POST", "libraries/select", context(&host.a, &selected), 200)
        .await;
    assert_eq!(host.writable.load(Ordering::Relaxed), 0);
    scoped(&old, &context(&host.a, &back))
        .api("PUT", "works/1/notes", json!({"notes":"允许写入"}), 200)
        .await;
    assert_eq!(host.writable.load(Ordering::Relaxed), 1);
}
