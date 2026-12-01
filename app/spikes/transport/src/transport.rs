use crate::dataset::Dataset;
use axum::{
    extract::State,
    http::{header, Method, Response, StatusCode, Uri},
    Router,
};
use std::{
    fs,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
        * 1000.0
}

#[derive(Default)]
pub(crate) struct ReadLog {
    active: usize,
    last: Option<Instant>,
    pub finished: Vec<f64>,
}

impl ReadLog {
    pub(crate) fn drained(&self) -> bool {
        self.active == 0
            && self
                .last
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
    }
}

pub(crate) struct Service {
    pub data: Dataset,
    pub token: String,
    // 每个取消场景单独记录实际完成读取的时间，客户端断开也计数。
    pub reads: Vec<Option<Mutex<ReadLog>>>,
}

fn empty(code: StatusCode) -> Response<Vec<u8>> {
    Response::builder().status(code).body(Vec::new()).unwrap()
}

impl Service {
    pub(crate) async fn serve(
        self: Arc<Self>,
        method: &Method,
        uri: &Uri,
        http: bool,
    ) -> Response<Vec<u8>> {
        if http && uri.query().and_then(|q| q.strip_prefix("t=")) != Some(self.token.as_str()) {
            return empty(StatusCode::FORBIDDEN);
        }
        if method != Method::GET {
            return empty(StatusCode::METHOD_NOT_ALLOWED);
        }
        let Some(id) = uri.path().strip_prefix("/p/").and_then(|s| {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse::<usize>().ok()
        }) else {
            return empty(StatusCode::NOT_FOUND);
        };
        let n = self.data.samples.len();
        if n == 0 || id / n >= self.reads.len() || (!http && uri.query().is_some()) {
            return empty(StatusCode::NOT_FOUND);
        }
        let arm = id / n;
        if let Some(log) = &self.reads[arm] {
            log.lock().unwrap().active += 1;
        }
        let result = tauri::async_runtime::spawn_blocking(move || {
            let sample = &self.data.samples[id % n];
            let bytes = fs::read(&sample.path);
            if let Some(log) = &self.reads[arm] {
                let completed = epoch_ms();
                let mut log = log.lock().unwrap();
                log.active -= 1;
                log.last = Some(Instant::now());
                if bytes.is_ok() {
                    log.finished.push(completed);
                }
            }
            let bytes = bytes.ok()?;
            let mime = match sample.format {
                "jpg" => "image/jpeg",
                "png" => "image/png",
                _ => "image/webp",
            };
            let mut response = Response::builder().header(header::CONTENT_TYPE, mime);
            if http {
                response = response.header(header::CACHE_CONTROL, "max-age=31536000, immutable");
            }
            response.body(bytes).ok()
        })
        .await;
        result
            .ok()
            .flatten()
            .unwrap_or_else(|| empty(StatusCode::INTERNAL_SERVER_ERROR))
    }
}

pub(crate) fn router(service: Arc<Service>) -> Router {
    async fn http(
        State(service): State<Arc<Service>>,
        method: Method,
        uri: Uri,
    ) -> Response<axum::body::Body> {
        service
            .serve(&method, &uri, true)
            .await
            .map(axum::body::Body::from)
    }
    Router::new().fallback(http).with_state(service)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[tokio::test]
    async fn http_rejects_paths_and_checks_token_before_lookup() {
        let service = Arc::new(Service {
            data: Dataset {
                source: "synthetic",
                before: Default::default(),
                population: [0; 3],
                samples: vec![crate::dataset::Sample {
                    id: 0,
                    format: "png",
                    width: 1,
                    height: 1,
                    bytes: include_bytes!("../tests/pixel.png").len() as u64,
                    path: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/pixel.png"),
                }],
                pages: vec![],
                covers: vec![],
                large: vec![],
            },
            token: "test-token".into(),
            reads: vec![None],
        });
        for (uri, status) in [
            ("/p/0?t=test-token", 200),
            ("/p/0", 403),
            ("/p/1?t=incorrect", 403),
            ("/p/999?t=test-token", 404),
            ("/p/../private?t=test-token", 404),
            ("/p/C:/private?t=test-token", 404),
            ("/p//absolute?t=test-token", 404),
            ("/p/%2e%2e%2fprivate?t=test-token", 404),
            ("/p/%43%3a%5cprivate?t=test-token", 404),
        ] {
            let request = Request::get(uri).body(Body::empty()).unwrap();
            let response = router(service.clone()).oneshot(request).await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            if status == 200 {
                assert_eq!(
                    response.headers()[header::CACHE_CONTROL],
                    "max-age=31536000, immutable"
                );
                let bytes = axum::body::to_bytes(response.into_body(), 1024)
                    .await
                    .unwrap();
                let p = service
                    .clone()
                    .serve(&Method::GET, &"/p/0".parse().unwrap(), false)
                    .await;
                assert_eq!(p.headers()[header::CONTENT_TYPE], "image/png");
                assert_eq!(p.body().as_slice(), bytes.as_ref());
                assert_eq!(bytes.as_ref(), include_bytes!("../tests/pixel.png"));
                assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 1);
            }
        }
    }
}
