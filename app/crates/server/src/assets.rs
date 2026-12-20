use super::*;
use crate::routes::{ApiError, Reply};
use axum::response::IntoResponse;
use bytes::Bytes;
use http::header;
include!(concat!(env!("OUT_DIR"), "/mobile_assets.rs"));

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default() {
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "svg" => "image/svg+xml",
        "html" => "text/html; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "ico" => "image/x-icon",
        "webp" => "image/webp",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}
pub(super) fn serve(app: &App, path: &str) -> Reply {
    let name = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .map_err(|_| ApiError::Bad)?;
    if name.contains(['\\', ':', '\0'])
        || name.starts_with('/')
        || name
            .split('/')
            .any(|v| v == "." || v == ".." || v.ends_with(' ') || v.ends_with('.'))
    {
        return Err(ApiError::Bad);
    }
    let root = app
        .dist
        .as_ref()
        .filter(|p| p.is_dir())
        .and_then(|p| p.canonicalize().ok());
    let read = |name: &str| -> Result<Option<Bytes>, ApiError> {
        if let Some(root) = &root {
            let Ok(file) = root.join(name).canonicalize() else {
                return Ok(None);
            };
            if !file.starts_with(root) {
                return Err(ApiError::Bad);
            }
            if !file.is_file() {
                return Ok(None);
            }
            return std::fs::read(file)
                .map(|b| Some(b.into()))
                .map_err(|_| ApiError::Missing);
        }
        Ok(ASSETS
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| Bytes::from_static(v)))
    };
    let (file, body) = if let Some(b) = read(&name)? {
        (name.as_ref(), b)
    } else if name.starts_with("assets/") {
        return Err(ApiError::Missing);
    } else {
        (
            "index.html",
            read("index.html")?.ok_or(ApiError::Unavailable)?,
        )
    };
    Ok((
        [
            (header::CONTENT_TYPE, mime(file)),
            (
                header::CACHE_CONTROL,
                if file.starts_with("assets/") {
                    "public, max-age=31536000, immutable"
                } else {
                    "no-cache"
                },
            ),
        ],
        body,
    )
        .into_response())
}
