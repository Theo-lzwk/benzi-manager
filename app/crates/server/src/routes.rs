use super::*;
mod access;
mod reading_tags;
use axum::{
    extract::{ConnectInfo, Query, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use benzi_core::{
    db::repo::{favorites, EditionId, WorkId},
    error::{DbError, ErrorCode},
};
use http::{header, uri::Authority, HeaderMap, StatusCode};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub(super) type Reply = Result<Response, ApiError>;
pub(super) type Params = HashMap<String, String>;
#[derive(Debug)]
pub(super) enum ApiError {
    Bad,
    Missing,
    Internal,
    Conflict,
    ReadingConflict,
    Stale,
    NoOnlineRoots,
    Forbidden,
    OriginForbidden,
    Unauthorized,
    Credentials,
    Limited(i64),
    Unavailable,
    RefreshUnavailable,
    RatingVersion,
    Reserved,
    RefreshNotImplemented,
    Large,
    Method,
}
impl From<DbError> for ApiError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::Conflict(_) => Self::Conflict,
            DbError::NotFound => Self::Missing,
            DbError::InvalidArgument(_) => Self::Bad,
            _ => Self::Internal,
        }
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Stale => (409, "stale_context", "资料库选择已变化，请重新获取"),
            Self::Conflict => (409, "conflict", "系列名称已存在"),
            Self::ReadingConflict => (409, "conflict", "作品或标签已变化，请重新读取"),
            Self::NoOnlineRoots => (409, "no_online_roots", "当前没有在线的资料库目录"),
            Self::Bad => (400, "invalid_argument", "请求参数无效"),
            Self::Missing => (404, "not_found", "内容不存在或不可用"),
            Self::Internal => (500, "internal", "服务暂时无法处理请求"),
            Self::Forbidden => (403, "forbidden", "只读访客无权执行此操作"),
            Self::OriginForbidden => (403, "forbidden", "拒绝跨站请求"),
            Self::Unauthorized => (401, "unauthorized", "登录已过期，请重新验证"),
            Self::Credentials => (401, "invalid_credentials", "密码或配对码无效"),
            Self::Limited(_) => (429, "rate_limited", "尝试过于频繁"),
            Self::Unavailable => (503, "unavailable", "移动端资源尚未就绪"),
            Self::RefreshUnavailable => (503, "unavailable", "跨端刷新服务暂不可用"),
            Self::RatingVersion => (400, "rating_version", "评分协议不兼容，请升级移动端"),
            Self::Reserved => (501, "not_implemented", "暂不支持此媒体类型"),
            Self::RefreshNotImplemented => (501, "not_implemented", "当前服务不支持远程增量扫描"),
            Self::Large => (413, "payload_too_large", "请求体过大"),
            Self::Method => (405, "method_not_allowed", "不支持该方法"),
        };
        let mut error = json!({"code":code,"message":message});
        let retry = match self {
            Self::Limited(n) => Some(n),
            Self::Unavailable => Some(60),
            Self::RefreshUnavailable => Some(5),
            _ => None,
        };
        if let Some(n) = retry {
            error["retryAfterSec"] = json!(n)
        }
        let mut response = (
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            Json(json!({"error":error})),
        )
            .into_response();
        if let Some(n) = retry {
            response.headers_mut().insert(header::RETRY_AFTER, n.into());
        }
        response
    }
}
fn redact(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(redact),
        Value::Object(o) => o.values_mut().for_each(redact),
        Value::String(s)
            if s.contains('\\')
                || s.split("://").any(|part| part.contains(":/"))
                || s.split_whitespace()
                    .any(|p| p.starts_with('/') && p[1..].contains('/'))
                || (!s.contains("://") && s.contains("//")) =>
        {
            *s = "[路径已隐藏]".into()
        }
        _ => (),
    }
}
pub(super) fn output(mut v: Value) -> Response {
    redact(&mut v);
    Json(v).into_response()
}
fn output_status(status: StatusCode, mut v: Value) -> Response {
    redact(&mut v);
    (status, Json(v)).into_response()
}
fn map_refresh_error(code: ErrorCode) -> ApiError {
    match code {
        ErrorCode::LibraryOffline | ErrorCode::RootOffline | ErrorCode::RootMissing => {
            ApiError::NoOnlineRoots
        }
        ErrorCode::Cancelled | ErrorCode::Busy => ApiError::RefreshUnavailable,
        ErrorCode::NotImplemented => ApiError::RefreshNotImplemented,
        ErrorCode::NotFound => ApiError::Missing,
        ErrorCode::InvalidArgument => ApiError::Bad,
        _ => ApiError::Internal,
    }
}
fn verify_same_origin(app: &App, headers: &HeaderMap) -> Result<(), ApiError> {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    let first_origin = origins.next();
    if origins.next().is_some() {
        return Err(ApiError::OriginForbidden);
    }
    let source = if first_origin.is_some() {
        first_origin
    } else {
        let mut referers = headers.get_all(header::REFERER).iter();
        let first_referer = referers.next();
        if referers.next().is_some() {
            return Err(ApiError::OriginForbidden);
        }
        first_referer
    };
    let Some(raw_source) = source else {
        return Ok(());
    };
    let source_str = raw_source
        .to_str()
        .map_err(|_| ApiError::OriginForbidden)?
        .trim();
    if source_str.is_empty() || source_str.eq_ignore_ascii_case("null") {
        return Err(ApiError::OriginForbidden);
    }
    let uri: http::Uri = source_str.parse().map_err(|_| ApiError::OriginForbidden)?;
    let scheme = uri.scheme_str().ok_or(ApiError::OriginForbidden)?;
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        443
    } else if scheme.eq_ignore_ascii_case("http") {
        80
    } else {
        return Err(ApiError::OriginForbidden);
    };
    if app.cfg.trust_proxy {
        if let Some(proto) = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| v.eq_ignore_ascii_case("http") || v.eq_ignore_ascii_case("https"))
        {
            if !scheme.eq_ignore_ascii_case(proto) {
                return Err(ApiError::OriginForbidden);
            }
        }
    }
    let source_auth = uri.authority().ok_or(ApiError::OriginForbidden)?;
    if source_auth.as_str().contains('@') {
        return Err(ApiError::OriginForbidden);
    }
    let expected_raw = if app.cfg.trust_proxy {
        headers
            .get("x-forwarded-host")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .or_else(|| {
                headers
                    .get(header::HOST)
                    .and_then(|v| v.to_str().ok())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
            })
    } else {
        headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
    }
    .ok_or(ApiError::OriginForbidden)?;
    let expected_auth: Authority = expected_raw
        .parse()
        .map_err(|_| ApiError::OriginForbidden)?;
    if expected_auth.as_str().contains('@') {
        return Err(ApiError::OriginForbidden);
    }
    if !source_auth
        .host()
        .eq_ignore_ascii_case(expected_auth.host())
    {
        return Err(ApiError::OriginForbidden);
    }
    let source_port = source_auth.port_u16().unwrap_or(default_port);
    let port_matches = match expected_auth.port_u16() {
        Some(expected_port) => source_port == expected_port,
        None => source_auth.port_u16().is_none() || source_port == default_port,
    };
    if !port_matches {
        return Err(ApiError::OriginForbidden);
    }
    Ok(())
}
fn parse_refresh_jobs(params: &Params, is_head: bool) -> Result<Vec<i64>, ApiError> {
    if params
        .keys()
        .any(|k| k != "jobs" && !(is_head && k == "preview"))
    {
        return Err(ApiError::Bad);
    }
    let raw = params.get("jobs").ok_or(ApiError::Bad)?;
    if raw.is_empty() {
        return Err(ApiError::Bad);
    }
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    let mut count = 0usize;
    for part in raw.split(',') {
        count += 1;
        if count > 64 || part.is_empty() {
            return Err(ApiError::Bad);
        }
        let id: i64 = parse(part)?;
        if id <= 0 {
            return Err(ApiError::Bad);
        }
        if seen.insert(id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(ApiError::Bad);
    }
    Ok(ids)
}

// 注册时为每个操作指定权限。注音是只读 POST，扫描状态则连 GET 也仅限管理员。
#[derive(Clone, Copy)]
enum Access {
    Public,
    SignedIn,
    Admin,
}

pub(super) fn router(app: App) -> Router {
    let public = |State(app), req| dispatch(app, req, Access::Public);
    let signed_in = |State(app), req| dispatch(app, req, Access::SignedIn);
    let admin = |State(app), req| dispatch(app, req, Access::Admin);
    let api = Router::new()
        .route("/health", get(public))
        .route("/auth/login", post(public))
        .route("/auth/pair", post(public))
        .route("/auth/me", get(signed_in))
        .route("/auth/logout", post(signed_in))
        .route("/libraries", get(signed_in))
        .route("/libraries/select", post(signed_in))
        .route("/library/series", get(signed_in))
        .route(
            "/library/series/{id}",
            axum::routing::patch(admin).delete(admin),
        )
        .route("/library/series/{id}/cover", put(admin))
        .route("/update/check", get(signed_in))
        .route("/works/series", post(admin))
        .route("/works/trash", post(admin))
        .route("/library/works", get(signed_in))
        .route("/library/refresh", post(admin).get(admin))
        .route("/library/tags", get(signed_in))
        .route("/library/history", get(signed_in))
        .route("/library/history/{id}", delete(admin))
        .route("/works/{id}/tags/{tag}", delete(admin))
        .route("/works/{id}/tags/{tag}/accept", post(admin))
        .route("/works/{id}/tags/{tag}/ignore", delete(admin))
        .route("/library/favorites", get(signed_in))
        .route("/library/facets", get(signed_in))
        .route("/library/collections", get(signed_in))
        .route("/library/gloss", post(signed_in))
        .route("/works/{id}", get(signed_in))
        .route("/works/{id}/reading-tags", get(signed_in))
        .route("/works/{id}/reading-tags/actions", post(admin))
        .route("/works/{id}/rating", put(admin))
        .route("/works/{id}/rating-v2", put(admin))
        .route("/works/{id}/notes", put(admin))
        .route("/comic/editions/{id}/pages", get(signed_in))
        .route("/comic/editions/{id}/pages/{index}", get(signed_in))
        .route("/comic/editions/{id}/cover", get(signed_in))
        .route("/comic/editions/{id}/thumb/{index}", get(signed_in))
        .route("/comic/editions/{id}/progress", put(admin))
        .route("/comic/editions/{id}/favorites", post(admin))
        .route("/comic/favorites/{id}", delete(admin))
        // S004 §4.6 的预留接口仅在认证后返回 501，不执行进度操作。
        .route("/audio/editions/{id}/tracks", get(signed_in))
        .route("/audio/editions/{id}/tracks/{index}", get(signed_in))
        .route("/audio/editions/{id}/progress", put(signed_in))
        .route("/novel/editions/{id}/chapters", get(signed_in))
        .route("/novel/editions/{id}/chapters/{index}", get(signed_in))
        .route("/novel/editions/{id}/progress", put(signed_in));
    Router::new()
        .route(
            "/",
            get(|| async { (StatusCode::FOUND, [(header::LOCATION, "/mobile/")]) }),
        )
        .route("/mobile/", get(mobile))
        .route("/mobile/{*path}", get(mobile))
        .nest("/api/v1", api)
        .fallback(|| async { ApiError::Missing })
        .method_not_allowed_fallback(|| async { ApiError::Method })
        .layer(middleware::from_fn(headers))
        .layer(
            tower_http::set_header::SetResponseHeaderLayer::if_not_present(
                header::CACHE_CONTROL,
                http::HeaderValue::from_static("no-store"),
            ),
        )
        .with_state(app)
}
async fn headers(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    for (k, v) in [
        ("x-frame-options", "DENY"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        h.insert(k, http::HeaderValue::from_static(v));
    }

    r
}
async fn mobile(State(app): State<App>, uri: http::Uri) -> Reply {
    tokio::task::spawn_blocking(move || {
        assets::serve(&app, uri.path().trim_start_matches("/mobile/"))
    })
    .await
    .map_err(|_| ApiError::Internal)?
}
async fn dispatch(app: App, req: Request, access: Access) -> Reply {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|v| v.0.ip())
        .unwrap_or(std::net::Ipv4Addr::LOCALHOST.into());
    let (parts, body) = req.into_parts();
    let path = parts.uri.path();
    // 限长接收完毕后再核验会话，避免慢上传沿用旧权限。401/403 优先于请求体错误。
    let bytes = axum::body::to_bytes(body, 131072).await;
    let login = matches!(path, "/auth/login" | "/auth/pair");
    let permit = if login {
        Some(
            app.logins
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ApiError::Internal)?,
        )
    } else if path.starts_with("/comic/editions/") {
        Some(
            app.slots
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| ApiError::Internal)?,
        )
    } else {
        None
    };
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let path = parts.uri.path();
        let mut info = json!({
            "serverId": app.uuid,
            "serverName": app.cfg.server_name,
            "appVersion": env!("CARGO_PKG_VERSION"),
            "apiVersion": 1,
            "capabilities": app.capabilities()
        });
        let body = || {
            let bytes = bytes.as_ref().map_err(|_| ApiError::Large)?;
            if bytes.is_empty() {
                return Ok((Value::Null, true));
            }
            if parts
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|s| s.to_str().ok())
                .is_none_or(|s| s.split(';').next() != Some("application/json"))
            {
                return Err(ApiError::Bad);
            }
            serde_json::from_slice(bytes)
                .map(|v| (v, false))
                .map_err(|_| ApiError::Bad)
        };
        if login {
            return auth::login(
                &app,
                &parts.headers,
                peer,
                path == "/auth/pair",
                parts.uri.scheme_str() == Some("https"),
                body()?.0,
            );
        }
        if path == "/health" {
            body()?;
            info["ok"] = json!(true);
            return Ok(output(info));
        }
        access::protected(&app, access, &parts, body, info)
    })
    .await
    .map_err(|_| ApiError::Internal)?
}
fn business(
    app: Business<'_>,
    parts: &http::request::Parts,
    params: Params,
    data: Value,
    body_empty: bool,
    admin: bool,
) -> Reply {
    let db = app.backend.db();
    let path = parts.uri.path();
    let segments: Vec<_> = path.trim_start_matches('/').split('/').collect();
    // 只有作品详情和使用评分筛选的查询需要协商评分版本。
    let rating_read = matches!(
        segments.as_slice(),
        ["library", "works" | "facets" | "collections"]
    ) || matches!(segments.as_slice(), ["works", id] if id.parse::<i64>().is_ok());
    if rating_read && params.get("ratingVersion").map(String::as_str) != Some("2") {
        return Err(ApiError::RatingVersion);
    }
    let mut value = match segments.as_slice() {
        ["audio" | "novel", ..] => return Err(ApiError::Reserved),
        ["update", "check"] => app.backend.check_update().ok_or(ApiError::Internal)?,
        ["library", "history", id] => {
            dto::delete_history(&app, parse(id)?)?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        ["works", id, "tags", tag] if parts.method == http::Method::DELETE => {
            dto::remove_tag(&app, parse(id)?, parse(tag)?)?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        ["works", id, "tags", tag, action @ ("accept" | "ignore")] => {
            dto::decide_tag(&app, parse(id)?, parse(tag)?, *action == "accept")?;
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        ["library", "series", id, "cover"] => dto::series_cover(&app, parse(id)?, data)?,
        ["library", "series", id] => {
            if parts.method == http::Method::DELETE {
                dto::delete_series(&app, parse(id)?)?;
                return Ok(StatusCode::NO_CONTENT.into_response());
            }
            dto::rename_series(&app, parse(id)?, data)?
        }
        ["library", "refresh"] => {
            if parts.method == http::Method::POST {
                verify_same_origin(app.shared, &parts.headers)?;
                if !params.is_empty()
                    || (!body_empty && !matches!(&data, Value::Object(map) if map.is_empty()))
                {
                    return Err(ApiError::Bad);
                }
                if !app.backend.supports_library_refresh() {
                    return Err(ApiError::RefreshNotImplemented);
                }
                if app.shared.closing.load(Ordering::Acquire) {
                    return Err(ApiError::RefreshUnavailable);
                }
                let status = app
                    .backend
                    .trigger_library_refresh()
                    .map_err(map_refresh_error)?;
                let value = serde_json::to_value(status).map_err(|_| ApiError::Internal)?;
                return Ok(output_status(StatusCode::ACCEPTED, value));
            }
            if parts.method == http::Method::GET || parts.method == http::Method::HEAD {
                if !app.backend.supports_library_refresh() {
                    return Err(ApiError::RefreshNotImplemented);
                }
                let job_ids = parse_refresh_jobs(&params, parts.method == http::Method::HEAD)?;
                if app.shared.closing.load(Ordering::Acquire) {
                    return Err(ApiError::RefreshUnavailable);
                }
                let status = app
                    .backend
                    .library_refresh_status(&job_ids)
                    .map_err(map_refresh_error)?;
                serde_json::to_value(status).map_err(|_| ApiError::Internal)?
            } else {
                return Err(ApiError::Method);
            }
        }
        ["library", what] => dto::library(&app, what, &params, data)?,
        ["works", op @ ("series" | "trash")] if parts.method == http::Method::POST => {
            dto::manage(&app, op, data)?
        }
        ["works", id, rest @ ..] => dto::work(&app, WorkId(parse(id)?), rest, data)?,
        ["comic", "favorites", id] => {
            let id = parse(id)?;
            if db.write(move |tx| favorites::remove(tx, id))? {
                app.backend.notify_favorites_changed()
            }
            return Ok(StatusCode::NO_CONTENT.into_response());
        }
        ["comic", "editions", id, rest @ ..] => {
            return image_cache::comic(
                &app,
                EditionId(parse(id)?),
                rest,
                params,
                data,
                &parts.headers,
                admin && parts.method == http::Method::GET,
            )
        }
        _ => return Err(ApiError::Missing),
    };
    if rating_read {
        value["ratingVersion"] = json!(2);
    }
    Ok(output(value))
}
pub(super) fn parse<T: std::str::FromStr>(s: &str) -> Result<T, ApiError> {
    s.parse().map_err(|_| ApiError::Bad)
}
