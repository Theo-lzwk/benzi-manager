use super::*;
use crate::db::repo::editions::EditionFormat;
use std::{
    fs,
    sync::{Arc, Mutex},
};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nraw";
const WEBP: &[u8] = b"RIFF\0\0\0\0WEBP";

#[derive(Clone)]
struct Fake {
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
}

impl Fake {
    fn new() -> (tempfile::TempDir, Self) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("library/book")).unwrap();
        let fake = Self {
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
    fn enqueue_and_wait(&self, job: JobSpec, timeout: Duration) -> Result<WaitResult, ErrorCode> {
        assert!(timeout <= COVER_TIMEOUT);
        self.queue.lock().unwrap().push(job);
        thread::sleep(self.delay_wait);
        *self.cover.lock().unwrap() = self.generated.clone();
        Ok(self.wait)
    }
    fn page(&self, path: &EditionLocation, index: u32, _: Instant) -> Result<PageBytes, ErrorCode> {
        assert_eq!(
            path.path,
            fs::canonicalize(self.mount.join("library/book")).unwrap()
        );
        self.page_calls.lock().unwrap().push(index);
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
    let response = request("/cover/1?v=b", &ctx);
    assert_eq!(response.status, 200);
    assert_eq!(header(&response, "Cache-Control"), Some(NO_STORE));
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
    assert_eq!(TOTAL_TIMEOUT, Duration::from_secs(10));
    assert_eq!(COVER_TIMEOUT, Duration::from_secs(5));
    let short = Duration::from_millis(35);
    let long = Duration::from_secs(2);
    ctx.delay_wait = long;
    let begin = Instant::now();
    let route = parse("GET", "benzi://localhost/cover/1?v=a").unwrap();
    let response = handle_with_timeouts(route, &ctx, long, short);
    assert_error(response, 503, ErrorCode::Timeout);
    assert!(begin.elapsed() < long / 2);
    ctx.delay_lookup = long;
    let begin = Instant::now();
    let route = parse("GET", "benzi://localhost/page/1/0?v=a").unwrap();
    let response = handle_with_timeouts(route, &ctx, short, long);
    assert_error(response, 503, ErrorCode::Timeout);
    assert!(begin.elapsed() < long / 2);
    assert!(ctx.page_calls.lock().unwrap().is_empty());
}
