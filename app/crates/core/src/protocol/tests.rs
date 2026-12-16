use super::*;
use crate::db::repo::editions::EditionFormat;
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nraw";
const WEBP: &[u8] = b"RIFF\0\0\0\0WEBP";

#[test]
fn page_probe_uses_the_protocol_deadline() {
    let (_dir, mut ctx) = Fake::new();
    let blocked = Arc::new(Mutex::new(()));
    let release = blocked.lock().unwrap();
    let (entered, started) = mpsc::channel();
    ctx.page_hook = Some(Arc::new({
        let blocked = Arc::clone(&blocked);
        move || {
            let _ = entered.send(());
            drop(blocked.lock().unwrap());
        }
    }));
    let handler = ProtocolHandler::new(2).unwrap();
    assert_eq!(
        handler.probe_until(
            &ctx,
            EditionId(1),
            0,
            Instant::now() + Duration::from_millis(500)
        ),
        Err(ErrorCode::Timeout)
    );
    started.try_recv().unwrap();
    drop(release);
}

#[derive(Clone)]
struct Fake {
    thumbs: Arc<crate::thumbs::PageThumbCache>,
    rev: String,
    mount: PathBuf,
    source: EditionSource,
    online: bool,
    cover: Arc<Mutex<Option<Cover>>>,
    generated: Option<Cover>,
    page: Result<Option<Vec<u8>>, ErrorCode>,
    wait: WaitResult,
    page_calls: Arc<Mutex<Vec<u32>>>,
    queue: Arc<Mutex<Vec<JobSpec>>>,
    delay_lookup: Duration,
    delay_wait: Duration,
    wait_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    page_hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Fake {
    fn new() -> (tempfile::TempDir, Self) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("library/book")).unwrap();
        let fake = Self {
            thumbs: Default::default(),
            rev: "a".into(),
            mount: dir.path().to_owned(),
            source: EditionSource {
                volume_id: VolumeId(1),
                root_rel_path: "library".into(),
                edition_rel_path: "book".into(),
                format: EditionFormat::Folder,
            },
            online: true,
            cover: Default::default(),
            generated: None,
            page: Ok(Some(PNG.to_vec())),
            wait: WaitResult::Done,
            page_calls: Default::default(),
            queue: Default::default(),
            delay_lookup: Duration::ZERO,
            delay_wait: Duration::ZERO,
            wait_hook: None,
            page_hook: None,
        };
        (dir, fake)
    }
}

impl ProtocolContext for Fake {
    fn clone_for_request(&self) -> Box<dyn ProtocolContext> {
        Box::new(self.clone())
    }
    fn edition(&self, id: EditionId, _: Instant) -> Result<Option<EditionSource>, ErrorCode> {
        thread::sleep(self.delay_lookup);
        Ok((id == EditionId(1)).then(|| self.source.clone()))
    }
    fn volume_mount(&self, _: VolumeId, _: Instant) -> Result<Option<PathBuf>, ErrorCode> {
        Ok(self.online.then(|| self.mount.clone()))
    }
    fn cover(&self, _: EditionId, _: Instant) -> Result<Option<Cover>, ErrorCode> {
        Ok(self.cover.lock().unwrap().clone())
    }
    fn current_cover_failed(&self, _: EditionId, _: Instant) -> Result<bool, ErrorCode> {
        Ok(false)
    }
    fn enqueue_and_wait(&self, job: JobSpec, timeout: Duration) -> Result<WaitResult, ErrorCode> {
        assert!(timeout <= COVER_TIMEOUT);
        self.queue.lock().unwrap().push(job);
        if let Some(hook) = &self.wait_hook {
            hook();
        }
        thread::sleep(self.delay_wait);
        if self.wait == WaitResult::Done {
            *self.cover.lock().unwrap() = self.generated.clone();
        }
        Ok(self.wait)
    }
    fn page_thumb(
        &self,
        _: &EditionSource,
        path: &EditionLocation,
        id: EditionId,
        index: u32,
        width: u32,
        deadline: Instant,
    ) -> Result<(Arc<[u8]>, String), ErrorCode> {
        let key = crate::thumbs::PageThumbKey {
            id,
            rev: self.rev.clone(),
            index,
            width,
        };
        Ok((
            self.thumbs.get(key, || self.page(path, index, deadline))?,
            self.rev.clone(),
        ))
    }
    fn page(&self, path: &EditionLocation, index: u32, _: Instant) -> Result<PageBytes, ErrorCode> {
        assert_eq!(
            path.path,
            fs::canonicalize(self.mount.join("library/book")).unwrap()
        );
        self.page_calls.lock().unwrap().push(index);
        if let Some(hook) = &self.page_hook {
            hook();
        }
        Ok(PageBytes {
            mime: ImageMime::Jpeg,
            bytes: self.page.clone()?.ok_or(ErrorCode::NotFound)?,
        })
    }
}

fn header<'a>(response: &'a Response, key: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn assert_error(response: Response, status: u16, code: ErrorCode) {
    assert_eq!(response.status, status);
    assert!(response.body.is_empty());
    assert_eq!(header(&response, "X-Benzi-Error"), Some(code.as_str()));
    assert_eq!(header(&response, "X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));
    assert_eq!(
        header(&response, "Retry-After"),
        (status == 503).then_some("2")
    );
}

fn request(path: &str, ctx: &Fake) -> Response {
    handle(
        parse("GET", &format!("benzi://localhost{path}")).unwrap(),
        ctx,
    )
}

fn webp(rev: &str) -> Cover {
    Cover {
        rev: rev.into(),
        bytes: WEBP.to_vec(),
    }
}

#[test]
fn rejects_invalid_requests() {
    for path in [
        "/cover/x?v=a",
        "/cover/-1?v=a",
        "/cover/12345678901234567890?v=a",
        "/cover/9999999999999999999?v=a",
        "/cover/+1?v=a",
        "/cover/１?v=a",
        "/cover/.?v=a",
        "/cover/..?v=a",
        "/cover/%2e%2e?v=a",
        "/cover/%2F?v=a",
        "/cover//etc/passwd?v=a",
        "/cover/C:/page.png?v=a",
        "/cover/1\\2?v=a",
        "/cover/1/2?v=a",
        "/cover//1?v=a",
        "/cover/1?v=a&x=1",
        "/cover/1?x=a",
        "/cover/1?v=A",
        "/cover/1?v=123456789012345678901234567890abc",
        "/cover/1?v=",
        "/cover/1?v=%61",
        "/cover/1?v=a#b",
        "/cover/?v=a",
        "/cover/1",
        "/page/1?v=a",
        "/page/1/-1?v=a",
        "/page/1/4294967296?v=a",
        "/page/1/00000000000000000000?v=a",
        "/page/1/0/?v=a",
    ] {
        let url = format!("benzi://localhost{path}");
        assert_error(
            parse("GET", &url).unwrap_err().response(),
            404,
            ErrorCode::NotFound,
        );
    }
    for url in [
        "http://benzi.localhost.evil/cover/1?v=a",
        "http://benzi.localhost:80/cover/1?v=a",
        "https://benzi.localhost/cover/1?v=a",
        "benzi://other/cover/1?v=a",
        "/cover/1?v=a",
    ] {
        assert_eq!(parse("GET", url), Err(Reject::NotFound));
    }
    for method in ["POST", "PUT", "DELETE", "HEAD"] {
        let response = parse(method, "http://benzi.localhost/cover/1?v=a")
            .unwrap_err()
            .response();
        assert_eq!(header(&response, "Allow"), Some("GET"));
        assert_error(response, 405, ErrorCode::InvalidArgument);
    }
    assert_eq!(
        parse("GET", "http://benzi.localhost/page/9223372036854775807/0000000004294967295?v=0123456789abcdef0123456789abcdef"),
        Ok(Route::Page { id: EditionId(i64::MAX), index: u32::MAX, rev: "0123456789abcdef0123456789abcdef".into() })
    );
}

#[test]
fn missing_outside_and_offline_do_not_read() {
    let (dir, mut ctx) = Fake::new();
    assert_error(request("/page/2/0?v=a", &ctx), 404, ErrorCode::NotFound);
    assert_error(request("/cover/2?v=a", &ctx), 404, ErrorCode::NotFound);
    fs::create_dir(dir.path().join("x")).unwrap();
    ctx.source.edition_rel_path = "../x".into();
    assert_error(request("/page/1/0?v=a", &ctx), 404, ErrorCode::NotFound);
    assert_error(request("/cover/1?v=a", &ctx), 404, ErrorCode::NotFound);
    ctx.source.edition_rel_path = "book".into();
    ctx.online = false;
    assert_error(
        request("/page/1/0?v=a", &ctx),
        404,
        ErrorCode::LibraryOffline,
    );
    assert_error(
        request("/cover/1?v=a", &ctx),
        404,
        ErrorCode::LibraryOffline,
    );
    *ctx.cover.lock().unwrap() = Some(webp("a"));
    assert_eq!(request("/cover/1?v=a", &ctx).status, 200);
    let stale = request("/cover/1?v=b", &ctx);
    assert_eq!(stale.status, 200);
    assert_eq!(stale.body, WEBP);
    assert_eq!(header(&stale, "Cache-Control"), Some(NO_STORE));
    assert!(ctx.page_calls.lock().unwrap().is_empty());
    assert!(ctx.queue.lock().unwrap().is_empty());
}

#[test]
fn canonical_path_checks_symlink_target() {
    let (dir, mut ctx) = Fake::new();
    let outside = dir.path().join("outside");
    let link = dir.path().join("library/link");
    fs::create_dir(&outside).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    #[cfg(windows)]
    {
        // Windows 的目录联接点不需要创建符号链接的权限。
        let output = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J", "library\\link", "outside"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }
    assert_eq!(
        fs::canonicalize(&link).unwrap(),
        fs::canonicalize(&outside).unwrap()
    );
    ctx.source.edition_rel_path = "link".into();
    assert_error(request("/page/1/0?v=a", &ctx), 404, ErrorCode::NotFound);
    assert_error(request("/cover/1?v=a", &ctx), 404, ErrorCode::NotFound);
    *ctx.cover.lock().unwrap() = Some(webp("a"));
    assert_error(request("/cover/1?v=a", &ctx), 404, ErrorCode::NotFound);
    assert!(ctx.page_calls.lock().unwrap().is_empty());
    assert!(ctx.queue.lock().unwrap().is_empty());
}

#[test]
fn cover_queue_and_cache_headers() {
    let (_dir, mut ctx) = Fake::new();
    ctx.generated = Some(webp("a"));
    let response = request("/cover/1?v=a", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, WEBP);
    assert_eq!(header(&response, "Cache-Control"), Some(IMMUTABLE));
    assert_eq!(header(&response, "Content-Type"), Some("image/webp"));
    assert_eq!(header(&response, "X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(header(&response, "X-Benzi-Error"), None);
    {
        let queue = ctx.queue.lock().unwrap();
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].priority, 1);
        assert_eq!(queue[0].dedupe_key.as_deref(), Some("cover:1"));
    }
    let response = request("/cover/1?v=a", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(header(&response, "Cache-Control"), Some(IMMUTABLE));
    assert_eq!(ctx.queue.lock().unwrap().len(), 1);
    *ctx.cover.lock().unwrap() = None;
    ctx.generated = None;
    assert_error(request("/cover/1?v=a", &ctx), 404, ErrorCode::NotFound);
    ctx.wait = WaitResult::Failed;
    assert_error(request("/cover/1?v=a", &ctx), 404, ErrorCode::NotFound);
    ctx.wait = WaitResult::Timeout;
    assert_error(request("/cover/1?v=a", &ctx), 503, ErrorCode::Timeout);
}

#[test]
fn stale_cover_queues_at_visible_priority_and_serves_generated_bytes() {
    let (_dir, mut ctx) = Fake::new();
    *ctx.cover.lock().unwrap() = Some(webp("a"));
    let mut generated = webp("b");
    generated.bytes.extend_from_slice(b"new");
    ctx.generated = Some(generated.clone());
    let response = request("/cover/1?v=b", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, generated.bytes);
    assert_eq!(header(&response, "Cache-Control"), Some(IMMUTABLE));
    let queue = ctx.queue.lock().unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].priority, 1);
    assert_eq!(queue[0].dedupe_key.as_deref(), Some("cover:1"));
}

#[test]
fn stale_cover_falls_back_when_wait_times_out_or_finishes_without_a_new_rev() {
    let (_dir, mut ctx) = Fake::new();
    *ctx.cover.lock().unwrap() = Some(webp("a"));
    ctx.generated = Some(webp("a"));
    let response = request("/cover/1?v=b", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, WEBP);
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));

    ctx.wait = WaitResult::Failed;
    assert_error(request("/cover/1?v=b", &ctx), 404, ErrorCode::NotFound);

    ctx.wait = WaitResult::Timeout;
    let response = request("/cover/1?v=b", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, WEBP);
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));

    let handler = ProtocolHandler::new(2).unwrap();
    let route = parse("GET", "benzi://localhost/cover/1?v=b").unwrap();
    let short = Duration::from_millis(150);
    let long = Duration::from_secs(2);
    ctx.delay_wait = long;
    let begin = Instant::now();
    let response = handler.handle_until(route.clone(), &ctx, begin + TOTAL_TIMEOUT, short);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, WEBP);
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));
    assert!(begin.elapsed() < long);

    let response = handler.handle_until(route, &ctx, Instant::now() + short, long);
    assert_error(response, 503, ErrorCode::Timeout);
}

#[test]
fn page_is_original_bytes_and_magic_determines_content_type() {
    let (_dir, mut ctx) = Fake::new();
    let response = request("/page/1/2?v=a", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, PNG);
    assert_eq!(header(&response, "Content-Type"), Some("image/png"));
    assert_eq!(header(&response, "X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));
    assert_eq!(*ctx.page_calls.lock().unwrap(), [2]);
    ctx.page = Ok(Some(b"unknown".to_vec()));
    assert_error(
        request("/page/1/2?v=a", &ctx),
        415,
        ErrorCode::UnsupportedFormat,
    );
    ctx.page = Err(ErrorCode::UnsupportedFormat);
    assert_error(
        request("/page/1/2?v=a", &ctx),
        415,
        ErrorCode::UnsupportedFormat,
    );
    ctx.page = Err(ErrorCode::CorruptFile);
    assert_error(request("/page/1/2?v=a", &ctx), 404, ErrorCode::CorruptFile);
}

#[test]
fn both_deadlines_bound_blocking_callbacks() {
    let (_dir, mut ctx) = Fake::new();
    let handler = ProtocolHandler::new(2).unwrap();
    assert_eq!(TOTAL_TIMEOUT, Duration::from_secs(10));
    assert_eq!(COVER_TIMEOUT, Duration::from_secs(5));
    let short = Duration::from_millis(35);
    let long = Duration::from_secs(2);
    ctx.delay_wait = long;
    let begin = Instant::now();
    let route = parse("GET", "benzi://localhost/cover/1?v=a").unwrap();
    let response = handler.handle_until(route, &ctx, begin + long, short);
    assert_error(response, 503, ErrorCode::Timeout);
    assert!(begin.elapsed() < long / 2);
    ctx.delay_lookup = long;
    let begin = Instant::now();
    let route = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
    let response = handler.handle_until(route, &ctx, begin + short, long);
    assert_error(response, 503, ErrorCode::Timeout);
    assert!(begin.elapsed() < long / 2);
    assert!(ctx.page_calls.lock().unwrap().is_empty());
}

#[test]
fn hundred_slow_reads_wait_for_configured_slots() {
    const LIMIT: usize = 4;
    const REQUESTS: usize = 100;
    let (_dir, mut ctx) = Fake::new();
    let handler = ProtocolHandler::new(LIMIT).unwrap();
    let peak = Arc::new(AtomicUsize::new(0));
    let release = Arc::new((Mutex::new(false), Condvar::new()));
    let (entered, reads) = mpsc::channel();
    ctx.page_hook = Some({
        let peak = Arc::clone(&peak);
        let release = Arc::clone(&release);
        let active = AtomicUsize::new(0);
        Arc::new(move || {
            let running = active.fetch_add(1, Ordering::Relaxed) + 1;
            peak.fetch_max(running, Ordering::Relaxed);
            entered.send(()).unwrap();
            drop(
                release
                    .1
                    .wait_while(release.0.lock().unwrap(), |released| !*released)
                    .unwrap(),
            );
            thread::sleep(Duration::from_millis(10));
            active.fetch_sub(1, Ordering::Relaxed);
        })
    });
    let route = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
    thread::scope(|scope| {
        let requests: Vec<_> = (0..REQUESTS)
            .map(|_| scope.spawn(|| handler.handle(route.clone(), &ctx)))
            .collect();
        let filled = (0..LIMIT).all(|_| reads.recv_timeout(Duration::from_secs(3)).is_ok());
        *release.0.lock().unwrap() = true;
        release.1.notify_all();
        assert!(filled, "线程池未能填满配置的槽位");
        for request in requests {
            assert_eq!(request.join().unwrap().status, 200);
        }
    });
    assert_eq!(ctx.page_calls.lock().unwrap().len(), REQUESTS);
    assert_eq!(peak.load(Ordering::Relaxed), LIMIT);
}

#[test]
fn page_reads_while_cover_waiters_fill_their_quota() {
    let (_dir, mut ctx) = Fake::new();
    let handler = ProtocolHandler::with_limits(4, 1).unwrap();
    let (entered, waiting) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let blocked = Mutex::new(blocked);
    ctx.wait_hook = Some(Arc::new(move || {
        entered.send(()).unwrap();
        let _ = blocked.lock().unwrap().recv_timeout(Duration::from_secs(3));
    }));
    ctx.generated = Some(webp("a"));

    let cover = parse("GET", "benzi://localhost/cover/1?v=a").unwrap();
    let page = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
    thread::scope(|scope| {
        let waiter = scope.spawn(|| handler.handle(cover.clone(), &ctx));
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();

        let excess = handler.handle_until(
            cover.clone(),
            &ctx,
            Instant::now() + Duration::from_millis(50),
            COVER_TIMEOUT,
        );
        assert_error(excess, 503, ErrorCode::Timeout);
        assert_eq!(ctx.queue.lock().unwrap().len(), 1);

        let response = handler.handle(page, &ctx);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, PNG);
        assert!(!waiter.is_finished());
        release.send(()).unwrap();
        assert_eq!(waiter.join().unwrap().status, 200);
    });
    assert_eq!(handler.handle(cover, &ctx).status, 200);
}

#[test]
fn timed_out_read_retains_slot_and_expired_queued_request_never_reads() {
    let (_dir, mut ctx) = Fake::new();
    let handler = ProtocolHandler::new(2).unwrap();
    let _reserve = handler.slots.take(Instant::now() + TOTAL_TIMEOUT).unwrap();
    let (entered, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    ctx.page_hook = Some(Arc::new(move || {
        if entered.send(()).is_ok() {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(5));
        }
    }));
    thread::scope(|scope| {
        let first = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
        let first = scope.spawn(|| {
            handler.handle_until(
                first,
                &ctx,
                Instant::now() + Duration::from_millis(500),
                COVER_TIMEOUT,
            )
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_error(first.join().unwrap(), 503, ErrorCode::Timeout);

        let queued = parse("GET", "benzi://localhost/page/1/1?v=a").unwrap();
        let response = handler.handle_until(
            queued,
            &ctx,
            Instant::now() + Duration::from_millis(50),
            COVER_TIMEOUT,
        );
        assert_error(response, 503, ErrorCode::Timeout);
        assert_eq!(*ctx.page_calls.lock().unwrap(), [0]);

        drop(started);
        release.send(()).unwrap();
        let next = parse("GET", "benzi://localhost/page/1/2?v=a").unwrap();
        assert_eq!(handler.handle(next, &ctx).status, 200);
        assert_eq!(*ctx.page_calls.lock().unwrap(), [0, 2]);
    });
}

#[test]
fn thumb_grammar() {
    for origin in ["http://benzi.localhost", "benzi://localhost"] {
        for width in [128, 192, 256, 384, 512] {
            let uri = format!("{origin}/thumb/1/2/{width}?v=ab");
            assert_eq!(
                parse("GET", &uri),
                Ok(Route::PageThumb {
                    id: EditionId(1),
                    index: 2,
                    width,
                    rev: "ab".into()
                })
            );
            assert_eq!(parse("POST", &uri).unwrap_err().response().status, 405);
        }
        for path in [
            "1/2/0",
            "1/2/100",
            "1/2/513",
            "1/2/256px",
            "1/2/0256",
            "1/2/256/",
            "1/2/256/x",
            "../2/256",
            "1/../256",
            "1/%32/256",
            "1/2/%32%35%36",
            "1/4294967296/256",
            "1/2/256?v=b&x=1",
        ] {
            assert_eq!(
                parse("GET", &format!("{origin}/thumb/{path}?v=a"))
                    .unwrap_err()
                    .response()
                    .status,
                404
            );
        }
    }
}

#[test]
fn queued_thumbnail_times_out_without_blocking_original_page() {
    let (_dir, ctx) = Fake::new();
    let handler = ProtocolHandler::new(2).unwrap();
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    let limit = *handler.thumb_slots.available.lock().unwrap();
    let slots: Vec<_> = (0..limit)
        .map(|_| handler.thumb_slots.take(deadline).unwrap())
        .collect();
    let thumb = parse("GET", "benzi://localhost/thumb/1/1/128?v=a").unwrap();
    let excess = handler.handle_until(
        thumb.clone(),
        &ctx,
        Instant::now() + Duration::from_millis(50),
        COVER_TIMEOUT,
    );
    assert_error(excess, 503, ErrorCode::Timeout);
    assert!(ctx.page_calls.lock().unwrap().is_empty());

    let page = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
    let response = handler.handle(page, &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(response.body, PNG);
    assert_eq!(*ctx.page_calls.lock().unwrap(), [0]);

    drop(slots);
    assert_error(handler.handle(thumb, &ctx), 404, ErrorCode::CorruptFile);
    assert_eq!(*ctx.page_calls.lock().unwrap(), [0, 1]);
}

fn synthetic_png(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(1200, 1600, |x, y| image::Rgb([x as u8, y as u8, seed]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut buf, image::ImageOutputFormat::Png)
        .unwrap();
    buf.into_inner()
}

#[test]
fn thumb_revision_and_access() {
    let (_dir, mut ctx) = Fake::new();
    let original = synthetic_png(0);
    ctx.page = Ok(Some(original.clone()));
    let url = "/thumb/1/0/256?v=a";
    let first = request(url, &ctx);
    assert_eq!(first.status, 200);
    assert_eq!(header(&first, "Content-Type"), Some("image/webp"));
    assert_eq!(header(&first, "Cache-Control"), Some(IMMUTABLE));
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(&first.body)).unwrap();
    assert_eq!(decoder.dimensions(), (256, 341));
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut pixels).unwrap();
    assert!(first.body.len() * 4 < original.len());
    println!("bytes {} {}", original.len(), first.body.len());
    assert_eq!(request(url, &ctx).body, first.body);
    assert_eq!(*ctx.page_calls.lock().unwrap(), [0]);
    ctx.online = false;
    assert_error(request(url, &ctx), 404, ErrorCode::LibraryOffline);
    ctx.online = true;
    ctx.source.edition_rel_path = "../book".into();
    assert_error(request(url, &ctx), 404, ErrorCode::NotFound);
    ctx.source.edition_rel_path = "book".into();
    ctx.rev = "b".into();
    ctx.page = Ok(Some(synthetic_png(255)));
    let changed = request("/thumb/1/0/256?v=b", &ctx);
    assert_eq!(changed.status, 200);
    assert_ne!(changed.body, first.body);
    let stale = request(url, &ctx);
    assert_eq!(header(&stale, "Cache-Control"), Some(NO_STORE));
    assert_eq!(stale.body, changed.body);
    assert_eq!(*ctx.page_calls.lock().unwrap(), [0, 0]);
    ctx.page = Ok(Some(PNG.to_vec()));
    assert_error(
        request("/thumb/1/1/128?v=b", &ctx),
        404,
        ErrorCode::CorruptFile,
    );
    ctx.page = Ok(Some(vec![1]));
    assert_error(
        request("/thumb/1/2/128?v=b", &ctx),
        415,
        ErrorCode::UnsupportedFormat,
    );
}
