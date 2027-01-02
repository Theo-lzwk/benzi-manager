//! 插件共用的请求出口。只接受注册表内的来源，不跟随重定向。
use super::LIMIT;
use benzi_core::plugins::{self, Config, Method, Plugin, PluginError as E, PluginRequest};
use reqwest::{blocking::Client, header, Url};
use std::{
    collections::{HashMap, VecDeque},
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex,
    },
    time::{Duration, Instant},
};

pub(super) fn validate(config: &Config) -> Result<(), E> {
    if !(5..=60).contains(&config.timeout_secs) {
        return Err(E::InvalidInput);
    }
    if let Some(raw) = &config.proxy_url {
        let url = Url::parse(raw).map_err(|_| E::InvalidInput)?;
        if !matches!(url.scheme(), "http" | "https")
            || !raw
                .to_ascii_lowercase()
                .starts_with(&format!("{}://", url.scheme()))
            || raw.contains(['\\', ' ', '\t', '\n', '\r'])
            || raw
                .split_once("://")
                .is_none_or(|(_, s)| s.starts_with('/'))
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || url.port() == Some(0)
        {
            return Err(E::InvalidInput);
        }
        reqwest::Proxy::all(raw).map_err(|_| E::InvalidInput)?;
    }
    Ok(())
}

type ClientPool = HashMap<(Option<String>, String), Client>;
static CLIENTS: LazyLock<Mutex<ClientPool>> = LazyLock::new(Mutex::default);

pub(super) fn client(config: &Config, agent: &str) -> Result<Client, E> {
    validate(config)?;
    let key = (config.proxy_url.clone(), agent.to_owned());
    let mut pool = CLIENTS.lock().map_err(|_| E::Network)?;
    if let Some(client) = pool.get(&key) {
        return Ok(client.clone());
    }
    let mut builder = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .user_agent(agent);
    if let Some(url) = &config.proxy_url {
        builder = builder.proxy(reqwest::Proxy::all(url).map_err(|_| E::InvalidInput)?)
    }
    let client = builder.build().map_err(network)?;
    if pool.len() >= 8 {
        pool.clear();
    }
    pool.insert(key, client.clone());
    Ok(client)
}
fn network(e: reqwest::Error) -> E {
    if e.is_timeout() {
        E::Timeout
    } else {
        E::Network
    }
}

pub(super) trait HostTransport {
    fn send(&self, request: &PluginRequest, config: &Config) -> Result<(u16, String), E>;
    fn send_bytes(&self, request: &PluginRequest, config: &Config) -> Result<(u16, Vec<u8>), E> {
        self.send(request, config)
            .map(|(status, text)| (status, text.into_bytes()))
    }
}
pub(super) struct Web;
impl HostTransport for Web {
    fn send(&self, request: &PluginRequest, config: &Config) -> Result<(u16, String), E> {
        let (status, bytes) = self.send_bytes(request, config)?;
        Ok((
            status,
            String::from_utf8(bytes).map_err(|_| E::ParseFailed)?,
        ))
    }
    fn send_bytes(&self, request: &PluginRequest, config: &Config) -> Result<(u16, Vec<u8>), E> {
        let client = client(config, "BenziManager")?;
        let mut req = match request.method {
            Method::Get => client.get(&request.url),
            Method::Post => client.post(&request.url),
        };
        for (k, v) in &request.headers {
            req = req.header(k, v)
        }
        if let Some(json) = &request.body {
            req = req.body(json.to_string())
        }
        let response = req
            .timeout(Duration::from_secs(config.timeout_secs.into()))
            .send()
            .map_err(network)?;
        let status = response.status().as_u16();
        if matches!(status, 300..=399 | 451 | 429 | 503) {
            return Ok((status, vec![]));
        }
        let limit = response_read_limit(request, status, response.headers())?;
        let mut bytes = vec![];
        response.take(limit).read_to_end(&mut bytes).map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut
                || e.get_ref()
                    .and_then(|e| e.downcast_ref::<reqwest::Error>())
                    .is_some_and(reqwest::Error::is_timeout)
            {
                E::Timeout
            } else {
                E::Network
            }
        })?;
        if bytes.len() as u64 > LIMIT {
            return Err(E::ParseFailed);
        }
        Ok((status, bytes))
    }
}

fn response_read_limit(
    request: &PluginRequest,
    status: u16,
    headers: &header::HeaderMap,
) -> Result<u64, E> {
    let Some((_, range)) = request
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("range"))
    else {
        return Ok(LIMIT + 1);
    };
    if !(200..300).contains(&status) {
        return Ok(0);
    }
    let span = range.strip_prefix("bytes=").ok_or(E::ParseFailed)?;
    let (start, end) = span.split_once('-').ok_or(E::ParseFailed)?;
    let start: u64 = start.parse().map_err(|_| E::ParseFailed)?;
    let end: u64 = end.parse().map_err(|_| E::ParseFailed)?;
    let len = end
        .checked_sub(start)
        .and_then(|n| n.checked_add(1))
        .filter(|&n| n <= LIMIT)
        .ok_or(E::ParseFailed)?;
    // 在读取响应体前拒绝整文件或错误的偏移量，同时兼容文件末尾的合法截断分片。
    if status != 206 {
        return Err(E::ParseFailed);
    }
    let header_value = headers
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes "))
        .ok_or(E::ParseFailed)?;
    let (resp_span, total) = header_value.split_once('/').ok_or(E::ParseFailed)?;
    let (resp_start, resp_end) = resp_span.split_once('-').ok_or(E::ParseFailed)?;
    let resp_start: u64 = resp_start.parse().map_err(|_| E::ParseFailed)?;
    let resp_end: u64 = resp_end.parse().map_err(|_| E::ParseFailed)?;
    if resp_start != start || resp_end < resp_start || resp_end > end {
        return Err(E::ParseFailed);
    }
    let valid_total = if resp_end < end {
        total
            .parse::<u64>()
            .is_ok_and(|n| n == resp_end.saturating_add(1))
    } else {
        total == "*" || total.parse::<u64>().is_ok_and(|n| n > resp_end)
    };
    if !valid_total {
        return Err(E::ParseFailed);
    }
    let actual_len = resp_end
        .checked_sub(resp_start)
        .and_then(|n| n.checked_add(1))
        .filter(|&n| n <= len)
        .ok_or(E::ParseFailed)?;
    Ok(actual_len)
}

#[derive(Default)]
struct Throttle {
    sent: u8,
    last: Option<Instant>,
}
impl Throttle {
    fn delay(&self, id: &str, now: Instant) -> Duration {
        let interval = match id {
            "eh" if self.sent < 4 => Duration::ZERO,
            "eh" => Duration::from_secs(5),
            "hitomi" => Duration::ZERO,
            _ => Duration::from_millis(500),
        };
        self.last.map_or(Duration::ZERO, |last| {
            interval.saturating_sub(now.saturating_duration_since(last))
        })
    }
}
type ResponseKey = (String, u64, Option<String>, String, Option<String>);
const CACHE_BYTES: usize = 8 * 1024 * 1024;
const CACHE_ENTRIES: usize = 1024;
const CACHE_TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
struct ResponseCache {
    entries: VecDeque<(Instant, ResponseKey, Vec<u8>)>,
    bytes: usize,
}

impl ResponseCache {
    fn get(&self, key: &ResponseKey) -> Option<Vec<u8>> {
        self.entries
            .iter()
            .rev()
            .find(|(at, k, _)| k == key && at.elapsed() < CACHE_TTL)
            .map(|(_, _, body)| body.clone())
    }

    fn insert(&mut self, key: ResponseKey, body: &[u8]) {
        if body.len() > CACHE_BYTES {
            return;
        }
        // 并发请求可能同时未命中同一分片，保留最后一次成功结果。
        if let Some(pos) = self.entries.iter().position(|(_, k, _)| k == &key) {
            if let Some((_, _, old)) = self.entries.remove(pos) {
                self.bytes -= old.len();
            }
        }
        let now = Instant::now();
        while self.entries.front().is_some_and(|(at, _, _)| {
            now.duration_since(*at) >= CACHE_TTL
                || self.entries.len() >= CACHE_ENTRIES
                || self.bytes + body.len() > CACHE_BYTES
        }) {
            if let Some((_, _, old)) = self.entries.pop_front() {
                self.bytes -= old.len();
            }
        }
        self.bytes += body.len();
        self.entries.push_back((now, key, body.to_vec()));
    }
}

pub(super) struct Limits {
    throttles: HashMap<&'static str, Mutex<Throttle>>,
    cache: Mutex<ResponseCache>,
}
impl Limits {
    pub(super) fn new() -> Self {
        Self {
            cache: Mutex::default(),
            throttles: plugins::REGISTRY
                .iter()
                .map(|p| (p.info().id, Mutex::default()))
                .collect(),
        }
    }
}
pub(super) static LIMITS: LazyLock<Limits> = LazyLock::new(Limits::new);

pub(super) struct NetGuard<'a> {
    pub binding: (&'a str, u64),
    pub http: &'a dyn HostTransport,
    pub settings: &'a dyn Fn() -> Result<(bool, Config), E>,
    pub limits: &'a Limits,
}
fn check_cancel(cancel: &AtomicBool) -> Result<(), E> {
    if cancel.load(Ordering::Acquire) {
        Err(E::Cancelled)
    } else {
        Ok(())
    }
}
impl NetGuard<'_> {
    pub(super) fn execute(
        &self,
        plugin: &dyn Plugin,
        request: PluginRequest,
        cancel: &AtomicBool,
    ) -> Result<String, E> {
        String::from_utf8(self.execute_bytes(plugin, request, cancel)?).map_err(|_| E::ParseFailed)
    }
    pub(super) fn execute_bytes(
        &self,
        plugin: &dyn Plugin,
        request: PluginRequest,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, E> {
        if plugin.info().offline || plugin.info().allowed_hosts.is_empty() {
            return Err(E::HostNotAllowed);
        }
        let id = plugin.info().id;
        let registered = plugins::find(id).ok_or(E::SourceDisabled)?;
        let authorize = || {
            check_cancel(cancel)?;
            let (enabled, config) = (self.settings)()?;
            if !enabled {
                return Err(E::Disabled);
            }
            if !config.sources.iter().any(|s| s.id == id && s.enabled) {
                return Err(E::SourceDisabled);
            }
            validate(&config)?;
            Ok(config)
        };
        authorize()?;
        let url = Url::parse(&request.url).map_err(|_| E::HostNotAllowed)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
            || !url
                .host_str()
                .is_some_and(|h| registered.info().allowed_hosts.contains(&h))
        {
            return Err(E::HostNotAllowed);
        }
        let limiter = self.limits.throttles.get(id).ok_or(E::SourceDisabled)?;
        loop {
            let mut state = limiter.lock().map_err(|_| E::Network)?;
            let now = Instant::now();
            let delay = state.delay(id, now);
            if delay.is_zero() {
                check_cancel(cancel)?;
                state.sent = state.sent % 4 + 1;
                state.last = Some(now);
                break;
            }
            drop(state);
            // 等待不占锁，取消和撤权最迟在下一个时间片生效。
            std::thread::sleep(delay.min(Duration::from_millis(100)));
            authorize()?;
        }
        let config = authorize()?;
        check_cancel(cancel)?;
        let key = (id == "hitomi" && request.method == Method::Get).then(|| {
            let range = request
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("range"))
                .map(|(_, value)| value.clone());
            (
                self.binding.0.to_owned(),
                self.binding.1,
                config.proxy_url.clone(),
                request.url.clone(),
                range,
            )
        });
        if let Some(key) = &key {
            if let Some(body) = self.limits.cache.lock().map_err(|_| E::Network)?.get(key) {
                check_cancel(cancel)?;
                return Ok(body);
            }
        }
        let result = self.http.send_bytes(&request, &config);
        check_cancel(cancel)?;
        let (status, body) = result?;
        if (300..400).contains(&status) {
            return Err(E::HostNotAllowed);
        }
        if body.len() as u64 > LIMIT {
            return Err(E::ParseFailed);
        }
        registered.check_response(status, std::str::from_utf8(&body).unwrap_or_default())?;
        if let Some(key) = key {
            self.limits
                .cache
                .lock()
                .map_err(|_| E::Network)?
                .insert(key, &body);
        }
        Ok(body)
    }
}

impl super::Service {
    /// 所有内建来源共用同一套生产传输、即时授权和分源限流。
    pub(crate) fn execute_plugin(
        &self,
        plugin: &dyn Plugin,
        request: PluginRequest,
        cancel: &AtomicBool,
    ) -> Result<String, E> {
        self.with_plugin_guard(|guard| guard.execute(plugin, request, cancel))
    }
    /// 逐片执行插件请求，每次重新检查授权。
    pub(crate) fn execute_plugin_bytes(
        &self,
        plugin: &dyn Plugin,
        request: PluginRequest,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, E> {
        self.with_plugin_guard(|guard| guard.execute_bytes(plugin, request, cancel))
    }
    fn with_plugin_guard<T>(&self, run: impl FnOnce(NetGuard<'_>) -> Result<T, E>) -> Result<T, E> {
        run(NetGuard {
            binding: (&self.record.library_uid, self.record.data_generation),
            http: &Web,
            settings: &|| self.plugin_settings().map_err(|_| E::Network),
            limits: &LIMITS,
        })
        .inspect_err(|error| {
            if matches!(
                error,
                E::Network | E::Timeout | E::RateLimited | E::RegionBlocked
            ) {
                log::warn!("在线查找失败 code={error:?}");
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    type Reply<'a> = dyn Fn(&PluginRequest, &Config) -> Result<(u16, String), E> + 'a;
    struct Fake<'a>(&'a Reply<'a>);
    impl HostTransport for Fake<'_> {
        fn send(&self, r: &PluginRequest, c: &Config) -> Result<(u16, String), E> {
            (self.0)(r, c)
        }
    }
    fn plugin(id: &str) -> &'static dyn Plugin {
        plugins::find(id).unwrap()
    }
    #[test]
    fn permissions_urls_redirect_size_and_cancellation() {
        let calls = AtomicUsize::new(0);
        let http = Fake(&|_, _| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok((302, "https://outside.invalid/".into()))
        });
        let limits = Limits::new();
        let cancel = AtomicBool::new(false);
        let enabled = AtomicBool::new(false);
        let guard = NetGuard {
            binding: ("synthetic", 1),
            http: &http,
            limits: &limits,
            settings: &|| {
                let mut config = Config::default();
                config.sources.retain(|s| s.id != "hitomi");
                Ok((enabled.load(Ordering::Relaxed), config))
            },
        };
        let eh = plugin("eh");
        let req = || eh.search("test").unwrap();
        assert_eq!(guard.execute(eh, req(), &cancel), Err(E::Disabled));
        enabled.store(true, Ordering::Relaxed);
        assert_eq!(
            guard.execute(plugin("offline_eh"), req(), &cancel),
            Err(E::HostNotAllowed)
        );
        let hitomi = plugin("hitomi");
        assert_eq!(
            guard.execute(hitomi, hitomi.lookup("42").unwrap(), &cancel),
            Err(E::SourceDisabled)
        );
        for url in [
            "http://e-hentai.org/",
            "https://e-hentai.org.invalid/",
            "https://user:pass@e-hentai.org/",
            "https://exhentai.org/",
            "https://e-hentai.org:444/",
        ] {
            let mut r = req();
            r.url = url.into();
            assert_eq!(guard.execute(eh, r, &cancel), Err(E::HostNotAllowed));
        }
        cancel.store(true, Ordering::Release);
        assert_eq!(guard.execute(eh, req(), &cancel), Err(E::Cancelled));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        cancel.store(false, Ordering::Release);
        assert_eq!(guard.execute(eh, req(), &cancel), Err(E::HostNotAllowed));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let big = Fake(&|_, _| Ok((200, "x".repeat(LIMIT as usize + 1))));
        assert_eq!(
            NetGuard {
                http: &big,
                ..guard
            }
            .execute(eh, req(), &cancel),
            Err(E::ParseFailed)
        );
    }
    #[test]
    fn range_response_is_checked_before_reading() {
        let request = plugin("hitomi")
            .lookup("42")
            .unwrap()
            .with_range(100, 40103);
        let mut headers = header::HeaderMap::new();
        assert_eq!(
            response_read_limit(&request, 200, &headers),
            Err(E::ParseFailed)
        );
        assert_eq!(
            response_read_limit(&request, 206, &headers),
            Err(E::ParseFailed)
        );
        for (value, expected) in [
            ("bytes 100-40103/80000", Ok(40004)),
            ("bytes 100-40103/*", Ok(40004)),
            ("bytes 101-40104/80000", Err(E::ParseFailed)),
            ("bytes 100-40103/40103", Err(E::ParseFailed)),
        ] {
            headers.insert(header::CONTENT_RANGE, value.parse().unwrap());
            assert_eq!(response_read_limit(&request, 206, &headers), expected);
        }
        assert_eq!(response_read_limit(&request, 404, &headers), Ok(0));
    }
    #[test]
    fn hitomi_partial_content_checks_guard() {
        let p = plugin("hitomi");
        let cancel = AtomicBool::new(false);
        let req = || p.lookup("42").unwrap().with_range(0, 3);
        for status in [206, 302] {
            let http = Fake(&|r, _| {
                assert_eq!(r.headers[0].1, "bytes=0-3");
                Ok((status, "data".into()))
            });
            let guard = NetGuard {
                binding: ("synthetic", 1),
                http: &http,
                limits: &Limits::new(),
                settings: &|| Ok((true, Config::default())),
            };
            let mut bad = req();
            bad.url = "https://outside.invalid/".into();
            assert_eq!(guard.execute_bytes(p, bad, &cancel), Err(E::HostNotAllowed));
            let expected = if status == 206 {
                Ok(b"data".to_vec())
            } else {
                Err(E::HostNotAllowed)
            };
            assert_eq!(guard.execute_bytes(p, req(), &cancel), expected);
            assert_eq!(
                guard.execute_bytes(p, req(), &AtomicBool::new(true)),
                Err(E::Cancelled)
            );
        }
    }
    #[test]
    fn hitomi_cache_checks_permissions_proxy_and_range() {
        use std::cell::Cell;
        let calls = Cell::new(0);
        let enabled = Cell::new(true);
        let source = Cell::new(true);
        let proxy = Cell::new(false);
        let http = Fake(&|_, _| {
            calls.set(calls.get() + 1);
            Ok((200, "data".into()))
        });
        let guard = NetGuard {
            binding: ("synthetic", 1),
            http: &http,
            limits: &Limits::new(),
            settings: &|| {
                let mut config = Config::default();
                if !source.get() {
                    config.sources.retain(|s| s.id != "hitomi");
                }
                if proxy.get() {
                    config.proxy_url = Some("http://127.0.0.1:8080".into());
                }
                Ok((enabled.get(), config))
            },
        };
        let p = plugin("hitomi");
        let req = || p.lookup("42").unwrap();
        let cancel = AtomicBool::new(false);
        guard.execute_bytes(p, req(), &cancel).unwrap();
        guard.execute(p, req(), &cancel).unwrap();
        assert_eq!(calls.get(), 1);
        enabled.set(false);
        assert_eq!(guard.execute(p, req(), &cancel), Err(E::Disabled));
        enabled.set(true);
        source.set(false);
        assert_eq!(guard.execute(p, req(), &cancel), Err(E::SourceDisabled));
        source.set(true);
        proxy.set(true);
        guard.execute(p, req(), &cancel).unwrap();
        assert_eq!(calls.get(), 2);
        for start in [0, 0, 4] {
            guard
                .execute_bytes(p, req().with_range(start, start + 3), &cancel)
                .unwrap();
        }
        assert_eq!(calls.get(), 4);
        for binding in [
            ("other", 1),
            ("synthetic", 2),
            ("other", 1),
            ("synthetic", 1),
        ] {
            NetGuard { binding, ..guard }
                .execute(p, req(), &cancel)
                .unwrap();
        }
        assert_eq!(calls.get(), 6);
    }

    #[test]
    fn cache_expires_and_evicts_oldest_by_count_and_bytes() {
        let mut cache = ResponseCache::default();
        let key = |i: usize| ("synthetic".into(), 1, None, i.to_string(), None);
        for i in 0..=CACHE_ENTRIES {
            cache.insert(key(i), &[1]);
        }
        assert_eq!(cache.get(&key(0)), None);
        assert_eq!(cache.get(&key(1)), Some(vec![1]));
        cache.entries[0].0 -= CACHE_TTL;
        assert_eq!(cache.get(&key(1)), None);
        cache.insert(key(2), &vec![0; CACHE_BYTES]);
        assert_eq!(cache.entries.len(), 1);
        cache.insert(key(3), &[2]);
        assert_eq!(cache.bytes, 1);
        assert_eq!(cache.get(&key(2)), None);
    }

    #[test]
    fn enabled_hitomi_uses_the_guard() {
        let limits = Limits::new();
        let http = Fake(&|r, _| {
            assert_eq!(
                r.url,
                "https://ltn.gold-usergeneratedcontent.net/galleries/42.js"
            );
            Ok((
                200,
                r#"var galleryinfo = {"id":"42","title":"Test","files":[]};"#.into(),
            ))
        });
        let mut config = Config::default();
        for source in &mut config.sources {
            source.enabled = source.id == "hitomi";
        }
        let guard = NetGuard {
            binding: ("synthetic", 1),
            http: &http,
            limits: &limits,
            settings: &|| Ok((true, config.clone())),
        };
        let p = plugin("hitomi");
        let input = "https://hitomi.la/galleries/42.html";
        let body = guard
            .execute(p, p.lookup(input).unwrap(), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(p.metadata(input, &body).unwrap().title, "Test");
    }

    #[test]
    fn pause_after_four() {
        let mut state = Throttle::default();
        let now = Instant::now();
        for i in 1..=4 {
            assert!(state.delay("eh", now).is_zero());
            state.sent = i;
            state.last = Some(now);
        }
        assert_eq!(
            state.delay("eh", now + Duration::from_secs(1)),
            Duration::from_secs(4)
        );
    }
    #[test]
    fn sources_are_independent() {
        for (status, expected) in [
            (451, E::RegionBlocked),
            (429, E::RateLimited),
            (0, E::Timeout),
        ] {
            let limits = Limits::new();
            let settings = || {
                Ok((
                    true,
                    Config {
                        timeout_secs: 8,
                        proxy_url: Some("http://127.0.0.1:8080".into()),
                        ..Config::default()
                    },
                ))
            };
            let cancel = AtomicBool::new(false);
            let (entered, started) = std::sync::mpsc::channel();
            let (release, wait) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let limits = &limits;
                let cancel = &cancel;
                let t = scope.spawn(move || {
                    let eh = plugin("eh");
                    let http = Fake(&|_, _| {
                        entered.send(()).unwrap();
                        wait.recv_timeout(Duration::from_secs(3)).unwrap();
                        if status == 0 {
                            Err(E::Timeout)
                        } else {
                            Ok((status, String::new()))
                        }
                    });
                    NetGuard {
                        binding: ("synthetic", 1),
                        http: &http,
                        settings: &settings,
                        limits,
                    }
                    .execute(eh, eh.search("test").unwrap(), cancel)
                });
                started.recv_timeout(Duration::from_secs(3)).unwrap();
                let http = Fake(&|r, c| {
                    assert_eq!(c.timeout_secs, 8);
                    assert_eq!(c.proxy_url.as_deref(), Some("http://127.0.0.1:8080"));
                    assert!(r.url.starts_with("https://panda.chaika.moe/"));
                    Ok((200, "synthetic".into()))
                });
                let p = plugin("chaika");
                let body = NetGuard {
                    binding: ("synthetic", 1),
                    http: &http,
                    settings: &settings,
                    limits,
                }
                .execute(p, p.lookup("12").unwrap(), cancel)
                .unwrap();
                assert_eq!(body, "synthetic");
                release.send(()).unwrap();
                assert_eq!(t.join().unwrap(), Err(expected));
            });
        }
    }
    #[test]
    fn dispatch_rechecks_permission_without_throttle_wait() {
        let enabled = AtomicBool::new(true);
        let calls = AtomicUsize::new(0);
        let http = Fake(&|_, _| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok((200, String::new()))
        });
        let guard = NetGuard {
            binding: ("synthetic", 1),
            http: &http,
            limits: &Limits::new(),
            settings: &|| Ok((enabled.swap(false, Ordering::Relaxed), Config::default())),
        };
        let eh = plugin("eh");
        assert_eq!(
            guard.execute(eh, eh.search("synthetic").unwrap(), &AtomicBool::new(false)),
            Err(E::Disabled)
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn waiting_rechecks_permission_and_cancel() {
        let limits = Limits::new();
        let cancel = AtomicBool::new(false);
        let p = plugin("chaika");
        let http = Fake(&|_, _| Ok((200, String::new())));
        let enabled = AtomicBool::new(true);
        let guard = NetGuard {
            binding: ("synthetic", 1),
            http: &http,
            limits: &limits,
            settings: &|| Ok((enabled.swap(false, Ordering::Relaxed), Config::default())),
        };
        limits.throttles["chaika"].lock().unwrap().last = Some(Instant::now());
        assert_eq!(
            guard.execute(p, p.lookup("1").unwrap(), &cancel),
            Err(E::Disabled)
        );
        let guard = NetGuard {
            settings: &|| {
                cancel.store(true, Ordering::Release);
                Ok((true, Config::default()))
            },
            ..guard
        };
        assert_eq!(
            guard.execute(p, p.lookup("1").unwrap(), &cancel),
            Err(E::Cancelled)
        );
    }
}
