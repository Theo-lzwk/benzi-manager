//! benzi:// 请求解析和后台响应。适配层提供数据库、卷和调度器访问。
#[cfg(test)]
mod tests;

use crate::{
    db::repo::{thumbs::Cover, EditionId, VolumeId},
    error::ErrorCode,
    jobs::{JobSpec, WaitResult},
    pages::{EditionLocation, EditionSource, ImageMime, PageBytes},
    thumbs::cover_job,
};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use thiserror::Error;

const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const COVER_TIMEOUT: Duration = Duration::from_secs(5);
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const NO_STORE: &str = "no-store";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Route {
    Cover {
        id: EditionId,
        rev: String,
    },
    Page {
        id: EditionId,
        index: u32,
        rev: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum Reject {
    #[error("找不到协议路由")]
    NotFound,
    #[error("协议不支持此请求方法")]
    MethodNotAllowed,
}

impl Reject {
    /// 转为可以直接返回给浏览器的空响应。
    pub fn response(self) -> Response {
        match self {
            Self::NotFound => error_response(404, ErrorCode::NotFound),
            Self::MethodNotAllowed => {
                let mut response = error_response(405, ErrorCode::InvalidArgument);
                response.headers.push(("Allow".into(), "GET".into()));
                response
            }
        }
    }
}

fn digits(value: &str) -> bool {
    (1..=19).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
}

/// 在原始 URI 上匹配协议语法，避免 URL 库预先折叠路径或解码百分号。
pub fn parse(method: &str, uri: &str) -> Result<Route, Reject> {
    use Reject::{MethodNotAllowed, NotFound};
    if method != "GET" {
        return Err(MethodNotAllowed);
    }
    let path_query = uri
        .strip_prefix("http://benzi.localhost/")
        .or_else(|| uri.strip_prefix("benzi://localhost/"))
        .ok_or(NotFound)?;
    let (path, query) = path_query.split_once('?').ok_or(NotFound)?;
    let rev = query.strip_prefix("v=").ok_or(NotFound)?;
    if !(1..=32).contains(&rev.len())
        || !rev
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(NotFound);
    }
    let mut segments = path.split('/');
    let kind = segments.next().ok_or(NotFound)?;
    let id = segments.next().filter(|s| digits(s)).ok_or(NotFound)?;
    let id = EditionId(id.parse().map_err(|_| NotFound)?);
    match (kind, segments.next(), segments.next()) {
        ("cover", None, None) => Ok(Route::Cover {
            id,
            rev: rev.into(),
        }),
        ("page", Some(index), None) if digits(index) => Ok(Route::Page {
            id,
            index: index.parse().map_err(|_| NotFound)?,
            rev: rev.into(),
        }),
        _ => Err(NotFound),
    }
}

/// 适配层的共享状态。查询方法应在收到的截止时间前返回。
pub trait ProtocolContext: Send + Sync + 'static {
    /// 克隆共享句柄供后台使用。此方法只应复制句柄，不做阻塞操作。
    fn clone_for_request(&self) -> Box<dyn ProtocolContext>;
    /// 根据版本 ID 查主库中的来源。
    fn edition(&self, id: EditionId, deadline: Instant)
        -> Result<Option<EditionSource>, ErrorCode>;
    /// 获取当前挂载点，离线卷返回 None。
    fn volume_mount(&self, id: VolumeId, deadline: Instant) -> Result<Option<PathBuf>, ErrorCode>;
    /// 查缩略图库当前保存的封面。
    fn cover(&self, id: EditionId, deadline: Instant) -> Result<Option<Cover>, ErrorCode>;
    /// 按给定参数入队并等待终态。等待时间包含入队所用时间。
    fn enqueue_and_wait(&self, job: JobSpec, timeout: Duration) -> Result<WaitResult, ErrorCode>;
    /// 从已检查的绝对路径读取页面。
    fn page(
        &self,
        location: &EditionLocation,
        index: u32,
        deadline: Instant,
    ) -> Result<PageBytes, ErrorCode>;
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn response(status: u16, cache: &str, body: Vec<u8>) -> Response {
    Response {
        status,
        headers: vec![
            ("Cache-Control".into(), cache.into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
        ],
        body,
    }
}

fn error_response(status: u16, code: ErrorCode) -> Response {
    let mut response = response(status, NO_STORE, Vec::new());
    response
        .headers
        .push(("X-Benzi-Error".into(), code.as_str().into()));
    if status == 503 {
        response.headers.push(("Retry-After".into(), "2".into()));
    }
    response
}

fn image_response(bytes: Vec<u8>, cache: &str) -> Response {
    let Some(mime) = ImageMime::detect(&bytes) else {
        return error_response(415, ErrorCode::UnsupportedFormat);
    };
    let mut response = response(200, cache, bytes);
    response
        .headers
        .push(("Content-Type".into(), mime.as_str().into()));
    response
}

fn cover_response(cover: Cover, rev: &str) -> Response {
    let cache = if cover.rev == rev {
        IMMUTABLE
    } else {
        NO_STORE
    };
    image_response(cover.bytes, cache)
}

enum Event {
    Waiting(Instant),
    WaitFinished,
    Complete(Response),
}

fn check_time(deadline: Instant) -> Result<(), ErrorCode> {
    if Instant::now() >= deadline {
        return Err(ErrorCode::Timeout);
    }
    Ok(())
}

fn resolve(
    source: &EditionSource,
    mount: &std::path::Path,
    id: EditionId,
) -> Result<EditionLocation, ErrorCode> {
    source.resolve(mount).map_err(|e| {
        if e.code() == ErrorCode::PathNotAllowed {
            log::warn!("拒绝访问根目录之外的版本 id={}", id.0);
            ErrorCode::NotFound
        } else {
            e.code()
        }
    })
}

fn serve(
    route: Route,
    ctx: &dyn ProtocolContext,
    deadline: Instant,
    cover_timeout: Duration,
    events: &Sender<Event>,
) -> Result<Response, ErrorCode> {
    let (Route::Cover { id, .. } | Route::Page { id, .. }) = route;
    check_time(deadline)?;
    let source = ctx.edition(id, deadline)?.ok_or(ErrorCode::NotFound)?;
    if source.validate().is_err() {
        log::warn!("拒绝无效的版本相对路径 id={}", id.0);
        return Err(ErrorCode::NotFound);
    }
    check_time(deadline)?;
    let mount = ctx.volume_mount(source.volume_id, deadline)?;
    check_time(deadline)?;
    let location = mount
        .as_deref()
        .map(|mount| resolve(&source, mount, id))
        .transpose()?;
    check_time(deadline)?;
    if let Route::Cover { rev, .. } = &route {
        if let Some(cover) = ctx.cover(id, deadline)? {
            return Ok(cover_response(cover, rev));
        }
    }
    check_time(deadline)?;
    let location = location.ok_or(ErrorCode::LibraryOffline)?;
    match route {
        Route::Page { index, .. } => match ctx.page(&location, index, deadline) {
            Ok(page) => Ok(image_response(page.bytes, NO_STORE)),
            Err(ErrorCode::UnsupportedFormat) => {
                Ok(error_response(415, ErrorCode::UnsupportedFormat))
            }
            Err(error) => Err(error),
        },
        Route::Cover { rev, .. } => {
            let wait_until = deadline.min(Instant::now() + cover_timeout);
            events
                .send(Event::Waiting(wait_until))
                .map_err(|_| ErrorCode::Timeout)?;
            let wait = ctx.enqueue_and_wait(
                cover_job(id, 1),
                wait_until.saturating_duration_since(Instant::now()),
            );
            check_time(wait_until)?;
            events
                .send(Event::WaitFinished)
                .map_err(|_| ErrorCode::Timeout)?;
            match wait? {
                WaitResult::Done => {
                    check_time(deadline)?;
                    ctx.cover(id, deadline)?
                        .map(|cover| cover_response(cover, &rev))
                        .ok_or(ErrorCode::NotFound)
                }
                WaitResult::Timeout => Err(ErrorCode::Timeout),
                WaitResult::Failed | WaitResult::Cancelled => Err(ErrorCode::NotFound),
            }
        }
    }
}

fn failed(code: ErrorCode) -> Response {
    let status = match code {
        ErrorCode::Timeout | ErrorCode::Busy => 503,
        ErrorCode::Database | ErrorCode::Internal => 500,
        _ => 404,
    };
    error_response(status, code)
}

// 超时无法取消已开始的系统调用，限制仍在后台占用资源的请求数。
static WORKERS: AtomicUsize = AtomicUsize::new(0);
const MAX_WORKERS: usize = 512;
struct WorkerSlot;

impl WorkerSlot {
    fn take() -> Option<Self> {
        WORKERS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                (active < MAX_WORKERS).then_some(active + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for WorkerSlot {
    fn drop(&mut self) {
        WORKERS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 处理合法路由并执行总请求与封面等待的两个截止时间。
pub fn handle(route: Route, ctx: &dyn ProtocolContext) -> Response {
    handle_with_timeouts(route, ctx, TOTAL_TIMEOUT, COVER_TIMEOUT)
}

fn handle_with_timeouts(
    route: Route,
    ctx: &dyn ProtocolContext,
    total: Duration,
    cover: Duration,
) -> Response {
    let deadline = Instant::now() + total;
    let Some(slot) = WorkerSlot::take() else {
        return failed(ErrorCode::Busy);
    };
    let ctx = ctx.clone_for_request();
    let (send, receive) = mpsc::channel();
    if thread::Builder::new()
        .name("benzi-protocol".into())
        .spawn(move || {
            let _slot = slot;
            let result = serve(route, &*ctx, deadline, cover, &send).unwrap_or_else(failed);
            let _ = send.send(Event::Complete(result));
        })
        .is_err()
    {
        return failed(ErrorCode::Internal);
    }
    let mut next = deadline;
    loop {
        if check_time(next).is_err() {
            return failed(ErrorCode::Timeout);
        }
        match receive.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Ok(Event::Waiting(until)) => next = until,
            Ok(Event::WaitFinished) => next = deadline,
            Ok(Event::Complete(response)) if check_time(next).is_ok() => return response,
            Ok(Event::Complete(_)) | Err(mpsc::RecvTimeoutError::Timeout) => {
                return failed(ErrorCode::Timeout);
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return failed(ErrorCode::Internal),
        }
    }
}
