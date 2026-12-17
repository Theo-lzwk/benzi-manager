//! 注音队列。锁只保护授权、缓存与队列的一致性，网络等待期间不持锁。
use crate::{
    error::{database, error},
    events::{Event, Events},
    state::{now_ms, Service},
};
use benzi_core::{
    db::LibraryDb,
    error::ErrorCode,
    gloss::{self, cache},
};
use benzi_ipc::{GlossSettings, GlossSource, GlossUpdated, IpcError};
use reqwest::Url;
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const MAX_URL: usize = 4000;
const MAX_WORDS: usize = 25;

fn url(words: &[String]) -> Result<Url, ErrorCode> {
    if words.is_empty()
        || words.len() > MAX_WORDS
        || words.iter().any(|w| {
            w.is_empty()
                || !w.chars().all(|c| {
                    matches!(
                        c,
                        'ァ'..='ヺ' | 'ー' | 'ヽ' | 'ヾ' | '・' | '\u{3099}' | '\u{309a}'
                    )
                })
        })
    {
        return Err(ErrorCode::InvalidArgument);
    }
    let mut url = Url::parse(ENDPOINT).map_err(|_| ErrorCode::InvalidArgument)?;
    url.query_pairs_mut().extend_pairs([
        ("client", "gtx"),
        ("sl", "ja"),
        ("tl", "en"),
        ("dt", "t"),
        ("q", &words.join("\n")),
    ]);
    if url.as_str().len() > MAX_URL {
        return Err(ErrorCode::InvalidArgument);
    }
    Ok(url)
}

trait Transport {
    fn get(&self, url: Url, allowed: impl FnOnce() -> bool) -> Result<String, ErrorCode>;
}

// 插件保存时已校验代理，这里也拒绝损坏的配置。
fn proxy_url(db: &LibraryDb) -> Option<String> {
    let raw = db.read(benzi_core::plugins::config).ok()?.proxy_url?;
    let url = Url::parse(&raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && raw
            .to_ascii_lowercase()
            .starts_with(&format!("{}://", url.scheme()))
        && !raw.contains(['\\', ' ', '\t', '\n', '\r'])
        && raw
            .split_once("://")
            .is_some_and(|(_, s)| !s.starts_with('/'))
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && url.port() != Some(0))
    .then_some(raw)
}

struct Web<'a>(&'a LibraryDb);
impl Transport for Web<'_> {
    fn get(&self, url: Url, allowed: impl FnOnce() -> bool) -> Result<String, ErrorCode> {
        let mut builder = reqwest::blocking::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(15));
        if let Some(proxy) = proxy_url(self.0).and_then(|url| reqwest::Proxy::all(url).ok()) {
            builder = builder.proxy(proxy);
        }
        let client = builder.build().map_err(|_| ErrorCode::Network)?;
        let req = client.get(url).build().map_err(|_| ErrorCode::Network)?;
        if req.url().scheme() != "https" || req.url().as_str().split('?').next() != Some(ENDPOINT) {
            return Err(ErrorCode::InvalidArgument);
        }
        if !allowed() {
            return Err(ErrorCode::Cancelled);
        }
        let response = client.execute(req).map_err(|_| ErrorCode::Network)?;
        if response.status().as_u16() != 200 {
            return Err(ErrorCode::Network);
        }
        let mut body = String::new();
        response
            .take(1_048_577)
            .read_to_string(&mut body)
            .map_err(|_| ErrorCode::Network)?;
        if body.len() > 1_048_576 {
            return Err(ErrorCode::Network);
        }
        Ok(body)
    }
}

fn parse(body: &str, words: &[String]) -> Result<Vec<Option<String>>, ErrorCode> {
    // 仅行数错位可以通过拆批恢复，响应格式异常时走网络失败退避。
    let data: serde_json::Value = serde_json::from_str(body).map_err(|_| ErrorCode::Network)?;
    let parts = data[0]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or(ErrorCode::Network)?;
    let mut translated = String::new();
    for part in parts {
        translated.push_str(part[0].as_str().ok_or(ErrorCode::Network)?);
    }
    // Google 可能把同一行拆成多个片段。只按换行对齐，错位时由队列拆批重试。
    let mut lines: Vec<_> = translated.split('\n').collect();
    if lines.len() == words.len() + 1 && lines.last() == Some(&"") {
        lines.pop();
    }
    if lines.len() != words.len() {
        return Err(ErrorCode::ParseFailed);
    }
    Ok(lines
        .into_iter()
        .zip(words)
        .map(|(line, word)| {
            let value = line.trim();
            (value != word
                && value.chars().take(32).any(|c| {
                    c.is_ascii_alphabetic()
                        || (c.is_alphabetic()
                            && matches!(c, 'À'..='ɏ' | 'Ḁ'..='ỿ' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ'))
                }))
            .then(|| value.chars().take(32).collect())
        })
        .collect())
}

#[derive(Default)]
struct Queue {
    words: VecDeque<String>,
    // 直到写入缓存才移除，飞行中的请求也能合并新标题。
    titles: HashMap<String, BTreeSet<String>>,
    // 保存二分后的批次边界，避免重新合并为原批。
    retries: VecDeque<Vec<String>>,
    generation: u64,
    running: bool,
    stopped: bool,
    next: Option<Instant>,
}

impl Queue {
    fn cancel(&mut self) {
        self.generation += 1;
        self.words.clear();
        self.titles.clear();
        self.retries.clear();
    }

    fn enqueue(&mut self, word: &str, text: &str) {
        let titles = self.titles.entry(word.to_owned()).or_default();
        if titles.is_empty() {
            self.words.push_back(word.to_owned());
        }
        titles.insert(text.to_owned());
    }

    fn pending(&self) -> bool {
        !self.words.is_empty() || !self.retries.is_empty()
    }

    fn batch(&mut self) -> Vec<String> {
        if let Some(batch) = self.retries.pop_front() {
            return batch;
        }
        let mut words = Vec::new();
        // 每个允许的字符均为三字节 UTF-8，编码后每字节占三个字符。
        let mut len = ENDPOINT.len() + "?client=gtx&sl=ja&tl=en&dt=t&q=".len();
        while words.len() < MAX_WORDS {
            let Some(word) = self.words.pop_front() else {
                break;
            };
            len += word.len() * 3 + if words.is_empty() { 0 } else { 3 };
            if len > MAX_URL {
                if words.is_empty() {
                    self.titles.remove(&word);
                    len -= word.len() * 3;
                    continue;
                }
                self.words.push_front(word);
                break;
            }
            words.push(word);
        }
        words
    }

    fn wait(&self, now: Instant) -> Duration {
        self.next
            .map_or(Duration::ZERO, |next| next.saturating_duration_since(now))
    }

    fn throttle(&mut self, now: Instant, failed: bool) {
        self.next = Some(now + Duration::from_secs(if failed { 60 } else { 2 }));
    }
}

#[derive(Default, Clone)]
pub(crate) struct Translator(Arc<Mutex<Queue>>);

impl Translator {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Queue>, IpcError> {
        self.0.lock().map_err(|_| error(ErrorCode::Internal))
    }

    pub(crate) fn stop(&self) {
        if let Ok(mut q) = self.lock() {
            q.stopped = true;
            q.cancel();
        }
    }

    pub(crate) fn annotate(
        &self,
        db: &Arc<LibraryDb>,
        events: &Events,
        texts: &[String],
    ) -> Result<Vec<Vec<gloss::Segment>>, IpcError> {
        let mut q = self.lock()?;
        let result = db
            .read(|conn| {
                let s = cache::settings(conn)?;
                if !s.enabled || !s.google || q.stopped {
                    return Ok(texts.iter().map(|t| gloss::annotate(t)).collect());
                }
                Ok(texts
                    .iter()
                    .map(|text| {
                        gloss::annotate_with(text, |word| match cache::lookup(conn, word) {
                            Ok(Some(gloss)) => gloss,
                            Ok(None) => {
                                q.enqueue(word, text);
                                None
                            }
                            Err(_) => None,
                        })
                    })
                    .collect())
            })
            .map_err(database)?;
        if !q.running && q.pending() {
            let worker = self.clone();
            let db = Arc::downgrade(db);
            let events = events.clone();
            q.running = std::thread::Builder::new()
                .name("benzi-gloss".into())
                .spawn(move || {
                    while let Some(delay) = db
                        .upgrade()
                        .and_then(|db| worker.step(&Web(&db), &db, &events, Instant::now()))
                    {
                        if !delay.is_zero() {
                            std::thread::sleep(delay);
                        }
                    }
                })
                .is_ok();
        }
        Ok(result)
    }

    // 返回下次检查前的等待时间。空队列和消费者退出在同一把锁内确认。
    fn step(
        &self,
        http: &impl Transport,
        db: &LibraryDb,
        events: &Events,
        now: Instant,
    ) -> Option<Duration> {
        let mut q = self.lock().ok()?;
        if !q.pending() {
            q.running = false;
            return None;
        }
        let delay = q.wait(now);
        if delay.is_zero() {
            let generation = q.generation;
            let words = q.batch();
            drop(q);
            if !words.is_empty() {
                self.fetch(http, db, events, generation, words);
            }
        }
        Some(delay)
    }

    fn fetch(
        &self,
        http: &impl Transport,
        db: &LibraryDb,
        events: &Events,
        generation: u64,
        words: Vec<String>,
    ) {
        let result = url(&words)
            .and_then(|url| {
                http.get(url, || {
                    self.lock()
                        .is_ok_and(|q| q.generation == generation && !q.stopped)
                })
            })
            .and_then(|body| parse(&body, &words));
        let Ok(mut q) = self.lock() else { return };
        if generation != q.generation {
            if !matches!(result, Err(ErrorCode::Cancelled)) {
                q.throttle(Instant::now(), result.is_err());
            }
            return;
        }
        // 单个词也解析不出来时记为没有结果，不再反复请求；多个词时拆开重查。
        let result = match result {
            Err(ErrorCode::ParseFailed) if words.len() == 1 => Ok(vec![None]),
            Err(ErrorCode::ParseFailed) => {
                let mut left = words;
                let right = left.split_off(left.len() / 2);
                q.retries.push_front(right);
                q.retries.push_front(left);
                q.throttle(Instant::now(), false);
                return;
            }
            other => other,
        };
        let result = result.and_then(|values| {
            let rows: Vec<_> = words.iter().cloned().zip(values).collect();
            db.write(move |tx| cache::store(tx, &rows, now_ms()))
                .map_err(|_| ErrorCode::Database)
        });
        if let Err(code) = result {
            log::warn!("注音查询失败 count={} code={}", words.len(), code.as_str());
            q.retries.push_back(words);
            q.throttle(Instant::now(), true);
            return;
        }
        q.throttle(Instant::now(), false);
        let texts: BTreeSet<_> = words
            .iter()
            .filter_map(|w| q.titles.remove(w))
            .flatten()
            .collect();
        events.send(Event::Gloss(GlossUpdated {
            texts: texts.into_iter().collect(),
        }));
    }
}

impl Service {
    pub(crate) fn gloss_settings_get(&self) -> Result<GlossSettings, IpcError> {
        let s = self.db.read(cache::settings).map_err(database)?;
        Ok(GlossSettings {
            enabled: s.enabled,
            source: if s.google {
                GlossSource::Google
            } else {
                GlossSource::Dictionary
            },
        })
    }

    pub(crate) fn gloss_settings_set(
        &self,
        args: GlossSettings,
    ) -> Result<GlossSettings, IpcError> {
        let s = cache::Settings {
            enabled: args.enabled,
            google: args.source == GlossSource::Google,
        };
        let mut q = self.gloss.lock()?;
        self.db
            .write(move |tx| cache::save(tx, s, now_ms()))
            .map_err(database)?;
        if !s.enabled || !s.google {
            q.cancel();
        }
        Ok(args)
    }

    pub(crate) fn gloss_cache_clear(&self) -> Result<(), IpcError> {
        let mut q = self.gloss.lock()?;
        self.db.write(cache::clear).map_err(database)?;
        q.cancel();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
