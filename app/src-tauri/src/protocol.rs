use crate::{
    error::core_code,
    selection::{self, Request},
    state::{AppState, Service},
};
use benzi_core::{
    db::repo::{editions, thumbs, EditionId, VolumeId},
    error::ErrorCode,
    jobs::{JobSpec, WaitResult},
    pages::{self, EditionLocation, EditionSource, PageBytes, PageError},
    protocol::{self, ProtocolContext, Response},
    query,
};
use std::{
    ops::Deref,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tauri::{http, Builder, Manager, Runtime};

#[derive(Clone)]
pub(crate) struct Context<T = Arc<Service>>(pub(crate) T);

#[derive(Clone)]
struct Guarded(Arc<Request>);

impl Deref for Guarded {
    type Target = Service;

    fn deref(&self) -> &Self::Target {
        self.0.service()
    }
}

/// core 超时可先交还空响应，内部读取或封面排队仍在执行。所有克隆共享一次完整请求。
pub(crate) fn bound(request: Request) -> impl ProtocolContext {
    Context(Guarded(Arc::new(request)))
}

impl<T> ProtocolContext for Context<T>
where
    T: Deref<Target = Service> + Clone + Send + Sync + 'static,
{
    fn clone_for_request(&self) -> Box<dyn ProtocolContext> {
        Box::new(self.clone())
    }

    fn edition(&self, id: EditionId, _: Instant) -> Result<Option<EditionSource>, ErrorCode> {
        self.0
            .db
            .read(|conn| query::edition_source(conn, id))
            .map_err(|e| e.code())
    }

    fn volume_mount(&self, id: VolumeId, _: Instant) -> Result<Option<PathBuf>, ErrorCode> {
        self.0.fresh_mount(id)
    }

    fn root_mount(&self, source: &EditionSource, _: Instant) -> Result<Option<PathBuf>, ErrorCode> {
        self.0.root_mount(source).map(Some)
    }

    fn cover(&self, id: EditionId, _: Instant) -> Result<Option<thumbs::Cover>, ErrorCode> {
        let page = self
            .0
            .db
            .read(|conn| {
                let Some(edition) = editions::get(conn, id)? else {
                    return Ok(None);
                };
                Ok(Some(benzi_core::thumbs::cover_page(
                    conn,
                    id,
                    edition.file.page_count,
                )?))
            })
            .map_err(|e| e.code())?;
        let Some(page) = page else {
            return Ok(None);
        };
        self.0
            .thumbs
            .read(|conn| thumbs::get_for_page(conn, id, page))
            .map_err(|e| e.code())
    }

    fn current_cover_failed(&self, id: EditionId, _: Instant) -> Result<bool, ErrorCode> {
        benzi_core::thumbs::has_current_cover_failure(&self.0.db, &self.0.thumbs, id)
            .map_err(|e| e.code())
    }

    fn enqueue_and_wait(&self, job: JobSpec, timeout: Duration) -> Result<WaitResult, ErrorCode> {
        self.0
            .scheduler()
            .map_err(|e| core_code(e.code))?
            .enqueue_and_wait(job, timeout)
            .map_err(|e| e.code())
    }

    fn page_thumb(
        &self,
        source: &EditionSource,
        location: &EditionLocation,
        id: EditionId,
        index: u32,
        width: u32,
        deadline: Instant,
    ) -> Result<(Arc<[u8]>, String), ErrorCode> {
        let (edition, current) = self
            .0
            .edition_now(id)
            .map_err(|e| e.code())?
            .ok_or(ErrorCode::NotFound)?;
        if &current != source {
            return Err(ErrorCode::NotFound);
        }
        let settings = self
            .0
            .db
            .read(benzi_core::db::repo::settings::get)
            .map_err(|e| e.code())?;
        let rev = crate::dto::rev(&edition.file, edition.fingerprint, &settings);
        let key = benzi_core::thumbs::PageThumbKey {
            id,
            rev: rev.clone(),
            index,
            width,
        };
        // 请求自身的截止时间不能成为同键任务的共享结果。
        if Instant::now() >= deadline {
            return Err(ErrorCode::Timeout);
        }
        let bytes = self
            .0
            .page_thumbs
            .get(key, || read_page(location, index, &self.0.catalogs))?;
        Ok((bytes, rev))
    }

    fn page(
        &self,
        location: &EditionLocation,
        index: u32,
        _: Instant,
    ) -> Result<PageBytes, ErrorCode> {
        read_page(location, index, &self.0.catalogs)
    }
}

fn read_page(
    location: &EditionLocation,
    index: u32,
    catalogs: &pages::CatalogCache,
) -> Result<PageBytes, ErrorCode> {
    pages::read_page_cached(location, index, catalogs).map_err(|e| match e {
        PageError::OutOfRange => ErrorCode::InvalidArgument,
        other => other.code(),
    })
}

pub(crate) fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol("benzi", |ctx, request, responder| {
        let app = ctx.app_handle().clone();
        let label = ctx.webview_label().to_owned();
        tauri::async_runtime::spawn_blocking(move || {
            let state = app.try_state::<AppState>();
            dispatch(state.as_deref(), &label, &request, |response| {
                responder.respond(response)
            });
        });
    })
}

pub(crate) fn dispatch(
    state: Option<&AppState>,
    label: &str,
    request: &http::Request<Vec<u8>>,
    send: impl FnOnce(http::Response<Vec<u8>>),
) {
    respond(
        state,
        label,
        request.method().as_str(),
        &request.uri().to_string(),
        |response| {
            let mut response = http_response(response);
            // 只有应用自身可将跨源页面画到可读的画布上。
            if let Some(origin) = request.headers().get("origin") {
                if matches!(
                    origin.to_str(),
                    Ok("http://tauri.localhost" | "https://tauri.localhost" | "tauri://localhost")
                ) || (cfg!(debug_assertions) && origin == "http://localhost:1420")
                {
                    response
                        .headers_mut()
                        .insert("Access-Control-Allow-Origin", origin.clone());
                }
            }
            send(response);
        },
    );
}

fn parse(
    method: &str,
    uri: &str,
) -> Result<(protocol::Route, selection::Context), protocol::Reject> {
    use protocol::Reject::{MethodNotAllowed, NotFound};
    if method != "GET" {
        return Err(MethodNotAllowed);
    }
    // 只剥离规范的尾部参数。路由和修订仍交给 core 在未解码的原始 URI 上检查。
    let (route, tail) = uri.split_once("&libraryUid=").ok_or(NotFound)?;
    let (uid, tail) = tail.split_once("&dataGeneration=").ok_or(NotFound)?;
    let (generation, epoch) = tail.split_once("&selectionEpoch=").ok_or(NotFound)?;
    let context = benzi_ipc::LibraryContext {
        library_uid: uid.to_owned(),
        data_generation: generation.to_owned(),
        selection_epoch: epoch.to_owned(),
    }
    .try_into()
    .map_err(|_| NotFound)?;
    Ok((protocol::parse(method, route)?, context))
}

fn respond(
    state: Option<&AppState>,
    label: &str,
    method: &str,
    uri: &str,
    send: impl FnOnce(Response),
) {
    let (route, expected) = match parse(method, uri) {
        Ok(parsed) => parsed,
        Err(reject) => return send(reject.response()),
    };
    let Some(host) = state else {
        return send(unavailable(ErrorCode::Busy));
    };
    // 封面未命中可以写入任务队列。原图和页缩略图只读源文件，复用本库内存缓存。
    let write = matches!(route, protocol::Route::Cover { .. });
    let Ok(request) = host
        .desktop()
        .and_then(|w| w.request(label, &expected, write))
    else {
        return send(protocol::Reject::NotFound.response());
    };
    let context = bound(request);
    let response = protocol::handle(route, &context);
    if host
        .desktop()
        .and_then(|w| w.context(label))
        .is_ok_and(|c| c.as_ref() == Some(&expected))
    {
        send(response);
    } else {
        send(protocol::Reject::NotFound.response());
    }
}

fn unavailable(code: ErrorCode) -> Response {
    Response {
        status: 503,
        headers: vec![
            ("Retry-After".into(), "2".into()),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("X-Benzi-Error".into(), code.as_str().into()),
        ],
        body: Vec::new(),
    }
}

fn http_response(response: Response) -> http::Response<Vec<u8>> {
    let mut builder = http::Response::builder().status(response.status);
    for (name, value) in response.headers {
        if !name.eq_ignore_ascii_case("cache-control") {
            builder = builder.header(name, value);
        }
    }
    // 不沿用 core 对同修订封面和页缩略图的 immutable，禁止命中浏览器旧缓存绕过宿主核验。
    builder
        .header(http::header::CACHE_CONTROL, "no-store")
        .body(response.body)
        .unwrap_or_else(|_| http::Response::new(Vec::new()))
}
