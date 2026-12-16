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
use rayon::{ThreadPool, ThreadPoolBuilder};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc, Condvar, LazyLock, Mutex,
    },
    time::{Duration, Instant},
};
use thiserror::Error;

const TOTAL_TIMEOUT: Duration = Duration::from_secs(10);
const COVER_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_MAX_READS: usize = 32;
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const NO_STORE: &str = "no-store";

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Route {
    PageThumb {
        id: EditionId,
        index: u32,
        rev: String,
        width: u32,
    },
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
        ("thumb", Some(index), Some(width @ ("128" | "192" | "256" | "384" | "512")))
            if digits(index) && segments.next().is_none() =>
        {
            Ok(Route::PageThumb {
                id,
                index: index.parse().map_err(|_| NotFound)?,
                rev: rev.into(),
                width: width.parse().map_err(|_| NotFound)?,
            })
        }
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
    /// 按主库修订生成或复用缩略图，返回编码字节和实际修订号。
    fn page_thumb(
        &self,
        _source: &EditionSource,
        _location: &EditionLocation,
        _id: EditionId,
        _index: u32,
        _width: u32,
        _deadline: Instant,
    ) -> Result<(Arc<[u8]>, String), ErrorCode> {
        Err(ErrorCode::UnsupportedFormat)
    }

    /// 为后台工作线程克隆上下文。
    fn clone_for_request(&self) -> Box<dyn ProtocolContext>;
    /// 根据版本 ID 查主库中的来源。
    fn edition(&self, id: EditionId, deadline: Instant)
        -> Result<Option<EditionSource>, ErrorCode>;
    /// 获取当前挂载点，离线卷返回 None。
    fn volume_mount(&self, id: VolumeId, deadline: Instant) -> Result<Option<PathBuf>, ErrorCode>;
    /// 获取根目录可访问时的挂载点。卷在线但根目录不存在时返回 RootMissing。
    fn root_mount(
        &self,
        source: &EditionSource,
        deadline: Instant,
    ) -> Result<Option<PathBuf>, ErrorCode> {
        self.volume_mount(source.volume_id, deadline)
    }
    /// 查缩略图库当前保存的封面。
    fn cover(&self, id: EditionId, deadline: Instant) -> Result<Option<Cover>, ErrorCode>;
    /// 查询版本当前封面 rev 是否有生成失败记录，可使用 `thumbs::has_current_cover_failure`。
    fn current_cover_failed(&self, id: EditionId, deadline: Instant) -> Result<bool, ErrorCode>;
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
    Waiting {
        until: Instant,
        stale: Option<Cover>,
    },
    WaitFinished,
    Complete(Result<Response, ErrorCode>),
}

fn check_time(deadline: Instant) -> Result<(), ErrorCode> {
    if Instant::now() >= deadline {
        return Err(ErrorCode::Timeout);
    }
    Ok(())
}

fn locate(
    ctx: &dyn ProtocolContext,
    id: EditionId,
    deadline: Instant,
) -> Result<(EditionSource, Result<EditionLocation, ErrorCode>), ErrorCode> {
    check_time(deadline)?;
    let source = ctx.edition(id, deadline)?.ok_or(ErrorCode::NotFound)?;
    if source.validate().is_err() {
        log::warn!("拒绝无效的版本相对路径 id={}", id.0);
        return Err(ErrorCode::PathNotAllowed);
    }
    check_time(deadline)?;
    let mount = match ctx.root_mount(&source, deadline) {
        Ok(Some(mount)) => mount,
        Ok(None) | Err(ErrorCode::LibraryOffline) => {
            return Ok((source, Err(ErrorCode::LibraryOffline)))
        }
        Err(ErrorCode::RootMissing) => return Ok((source, Err(ErrorCode::RootMissing))),
        Err(code) => return Err(code),
    };
    check_time(deadline)?;
    let location = source.resolve(&mount).map_err(|e| {
        if e.code() == ErrorCode::PathNotAllowed {
            log::warn!("拒绝访问根目录之外的版本 id={}", id.0);
        }
        e.code()
    })?;
    check_time(deadline)?;
    Ok((source, Ok(location)))
}

fn read_page(
    ctx: &dyn ProtocolContext,
    location: Result<EditionLocation, ErrorCode>,
    index: u32,
    deadline: Instant,
) -> Result<PageBytes, ErrorCode> {
    ctx.page(&location?, index, deadline)
}

fn serve(
    route: Route,
    ctx: &dyn ProtocolContext,
    deadline: Instant,
    cover_timeout: Duration,
    events: &Sender<Event>,
) -> Result<Response, ErrorCode> {
    let (Route::Cover { id, .. } | Route::Page { id, .. } | Route::PageThumb { id, .. }) = route;
    let (source, location) = locate(ctx, id, deadline).map_err(|code| match code {
        ErrorCode::PathNotAllowed => ErrorCode::NotFound,
        other => other,
    })?;
    match route {
        Route::PageThumb {
            id,
            index,
            width,
            rev,
        } => match ctx.page_thumb(&source, &location?, id, index, width, deadline) {
            Ok((bytes, current)) => Ok(image_response(
                bytes.to_vec(),
                if current == rev { IMMUTABLE } else { NO_STORE },
            )),
            Err(ErrorCode::UnsupportedFormat) => {
                Ok(error_response(415, ErrorCode::UnsupportedFormat))
            }
            Err(ErrorCode::InvalidArgument) => Err(ErrorCode::NotFound),
            Err(e) => Err(e),
        },
        Route::Page { index, .. } => match read_page(ctx, location, index, deadline) {
            Ok(page) => Ok(image_response(page.bytes, NO_STORE)),
            Err(ErrorCode::UnsupportedFormat) => {
                Ok(error_response(415, ErrorCode::UnsupportedFormat))
            }
            Err(ErrorCode::InvalidArgument) => Err(ErrorCode::NotFound),
            Err(error) => Err(error),
        },
        Route::Cover { rev, .. } => {
            let cached = match ctx.cover(id, deadline)? {
                Some(cover) if cover.rev == rev || location.is_err() => {
                    return Ok(cover_response(cover, &rev));
                }
                cached => cached,
            };
            location?;
            check_time(deadline)?;
            let wait_until = deadline.min(Instant::now() + cover_timeout);
            events
                .send(Event::Waiting {
                    until: wait_until,
                    stale: cached,
                })
                .map_err(|_| ErrorCode::Timeout)?;
            check_time(wait_until)?;
            let wait = ctx.enqueue_and_wait(
                cover_job(id, source.volume_id, 1),
                wait_until.saturating_duration_since(Instant::now()),
            )?;
            check_time(wait_until)?;
            if wait == WaitResult::Timeout {
                return Err(ErrorCode::Timeout);
            }
            events
                .send(Event::WaitFinished)
                .map_err(|_| ErrorCode::Timeout)?;
            if wait != WaitResult::Done {
                return Err(ErrorCode::NotFound);
            }
            check_time(deadline)?;
            let cover = ctx.cover(id, deadline)?.ok_or(ErrorCode::NotFound)?;
            if cover.rev != rev {
                check_time(deadline)?;
                if ctx.current_cover_failed(id, deadline)? {
                    return Err(ErrorCode::NotFound);
                }
            }
            Ok(cover_response(cover, &rev))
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

// 等到有槽位才提交给线程池，排队超时的请求无需留在后台队列。
struct ReadSlots {
    available: Mutex<usize>,
    released: Condvar,
}

impl ReadSlots {
    fn new(limit: usize) -> Arc<Self> {
        Arc::new(Self {
            available: Mutex::new(limit),
            released: Condvar::new(),
        })
    }

    fn take(self: &Arc<Self>, deadline: Instant) -> Result<ReadSlot, ErrorCode> {
        let available = self.available.lock().map_err(|_| ErrorCode::Internal)?;
        let (mut available, _) = self
            .released
            .wait_timeout_while(
                available,
                deadline.saturating_duration_since(Instant::now()),
                |available| *available == 0,
            )
            .map_err(|_| ErrorCode::Internal)?;
        if *available == 0 {
            return Err(ErrorCode::Timeout);
        }
        if let Err(error) = check_time(deadline) {
            // 已超时的等待者把这个槽位让给下一个等待者。
            self.released.notify_one();
            return Err(error);
        }
        *available -= 1;
        Ok(ReadSlot(Arc::clone(self)))
    }
}

struct ReadSlot(Arc<ReadSlots>);

impl Drop for ReadSlot {
    fn drop(&mut self) {
        if let Ok(mut available) = self.0.available.lock() {
            *available += 1;
            self.0.released.notify_one();
        }
    }
}

/// 共享的协议读取线程池。适配层可复用一个实例来配置并发上限。
pub struct ProtocolHandler {
    workers: ThreadPool,
    slots: Arc<ReadSlots>,
    thumb_slots: Arc<ReadSlots>,
    cover_slots: Arc<ReadSlots>,
}

impl ProtocolHandler {
    /// 创建至少两个槽位的读取线程池，封面最多占其中一半（向下取整）。
    pub fn new(max_reads: usize) -> Result<Self, ErrorCode> {
        Self::with_limits(max_reads, max_reads / 2)
    }

    /// 配置总并发和封面并发；封面额度至少为 1，且最多为总额度的一半。
    pub fn with_limits(max_reads: usize, max_covers: usize) -> Result<Self, ErrorCode> {
        if max_covers == 0 || max_covers > max_reads / 2 || max_reads > rayon::max_num_threads() {
            return Err(ErrorCode::InvalidArgument);
        }
        let workers = ThreadPoolBuilder::new()
            .num_threads(max_reads)
            .thread_name(|index| format!("benzi-protocol-{index}"))
            .panic_handler(|_| log::error!("协议后台请求异常退出"))
            .build()
            .map_err(|_| {
                log::error!("创建协议线程池失败 code=internal");
                ErrorCode::Internal
            })?;
        Ok(Self {
            workers,
            slots: ReadSlots::new(max_reads),
            thumb_slots: ReadSlots::new(
                std::thread::available_parallelism()
                    .map_or(2, usize::from)
                    .clamp(2, 4),
            ),
            cover_slots: ReadSlots::new(max_covers),
        })
    }

    /// 处理合法路由；排队时间计入总时限。
    pub fn handle(&self, route: Route, ctx: &dyn ProtocolContext) -> Response {
        self.handle_until(route, ctx, Instant::now() + TOTAL_TIMEOUT, COVER_TIMEOUT)
    }

    fn submit<T: Send + 'static>(
        &self,
        ctx: &dyn ProtocolContext,
        deadline: Instant,
        is_cover: bool,
        run: impl FnOnce(&dyn ProtocolContext, Sender<T>) + Send + 'static,
    ) -> Result<Receiver<T>, ErrorCode> {
        // 封面在进入共享队列前先取得自己的额度，给读页保留槽位。
        let cover_slot = if is_cover {
            Some(self.cover_slots.take(deadline)?)
        } else {
            None
        };
        let slot = self.slots.take(deadline)?;
        let ctx = ctx.clone_for_request();
        let (send, receive) = mpsc::channel();
        self.workers.spawn(move || {
            // 已开始的系统调用可能越过截止时间，完成前仍占用槽位。
            let _slots = (slot, cover_slot);
            run(&*ctx, send);
        });
        Ok(receive)
    }

    fn probe_until(
        &self,
        ctx: &dyn ProtocolContext,
        id: EditionId,
        index: u32,
        deadline: Instant,
    ) -> Result<(), ErrorCode> {
        let receive = self.submit(ctx, deadline, false, move |ctx, send| {
            let result = locate(ctx, id, deadline)
                .and_then(|(_, location)| read_page(ctx, location, index, deadline))
                .and_then(|page| {
                    check_time(deadline)?;
                    page.validate_header()
                });
            let _ = send.send(result);
        })?;
        let result = receive.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        check_time(deadline)?;
        match result {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(ErrorCode::Timeout),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ErrorCode::Internal),
        }
    }

    fn handle_until(
        &self,
        route: Route,
        ctx: &dyn ProtocolContext,
        deadline: Instant,
        cover: Duration,
    ) -> Response {
        // 缩略图与封面共享非阅读额度，额外限制解码并发，排队计入总超时。
        let thumb_slot = if matches!(route, Route::PageThumb { .. }) {
            match self.thumb_slots.take(deadline) {
                Ok(slot) => Some(slot),
                Err(e) => return failed(e),
            }
        } else {
            None
        };
        let is_cover = matches!(&route, Route::Cover { .. }) || thumb_slot.is_some();
        let receive = match self.submit(ctx, deadline, is_cover, move |ctx, send| {
            let _thumb_slot = thumb_slot;
            let result = serve(route, ctx, deadline, cover, &send);
            let _ = send.send(Event::Complete(result));
        }) {
            Ok(receive) => receive,
            Err(error) => return failed(error),
        };
        let mut next = deadline;
        let mut fallback = None;
        loop {
            if check_time(deadline).is_err() {
                return failed(ErrorCode::Timeout);
            }
            match receive.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Event::Waiting { until, stale }) => {
                    next = until;
                    fallback = stale;
                }
                Ok(Event::WaitFinished) => {
                    next = deadline;
                    fallback = None;
                }
                Ok(Event::Complete(result)) => {
                    if check_time(next).is_err() || matches!(result, Err(ErrorCode::Timeout)) {
                        return wait_timeout(deadline, fallback);
                    }
                    return result.unwrap_or_else(failed);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return wait_timeout(deadline, fallback),
                Err(mpsc::RecvTimeoutError::Disconnected) => return failed(ErrorCode::Internal),
            }
        }
    }
}

fn wait_timeout(deadline: Instant, stale: Option<Cover>) -> Response {
    if check_time(deadline).is_ok() {
        if let Some(cover) = stale {
            return image_response(cover.bytes, NO_STORE);
        }
    }
    failed(ErrorCode::Timeout)
}

static DEFAULT_HANDLER: LazyLock<Result<ProtocolHandler, ErrorCode>> =
    LazyLock::new(|| ProtocolHandler::new(DEFAULT_MAX_READS));

/// 使用共享的默认线程池处理合法路由，总并发为 32，封面最多占 16。
pub fn handle(route: Route, ctx: &dyn ProtocolContext) -> Response {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    match &*DEFAULT_HANDLER {
        Ok(handler) => handler.handle_until(route, ctx, deadline, COVER_TIMEOUT),
        Err(error) => failed(*error),
    }
}

/// 在协议线程池中读取一页并检查图像头部，排队和读页共用协议的总时限。
/// 此函数等待后台结果，适配层应在阻塞线程中调用。
pub fn page_probe(ctx: &dyn ProtocolContext, id: EditionId, index: u32) -> Result<(), ErrorCode> {
    let deadline = Instant::now() + TOTAL_TIMEOUT;
    DEFAULT_HANDLER
        .as_ref()
        .map_err(|code| *code)?
        .probe_until(ctx, id, index, deadline)
}
