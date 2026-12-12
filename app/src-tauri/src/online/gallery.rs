use super::*;
use benzi_core::{db::repo::WorkId, online::Gallery};
use benzi_ipc::{GalleryCandidate, GalleryFetchArgs, GallerySearchArgs};
use serde::Deserialize;
use std::sync::Mutex;

const SEARCH: &str = "https://e-hentai.org/";
const API: &str = "https://api.e-hentai.org/api.php";
enum Request<'a> {
    Search(&'a str),
    Data(&'a Gallery),
}
trait Transport {
    fn send(&self, request: Request<'_>) -> Result<(u16, String), ErrorCode>;
}
struct Web;
impl Transport for Web {
    fn send(&self, request: Request<'_>) -> Result<(u16, String), ErrorCode> {
        let client = reqwest::blocking::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent("BenziManager")
            .build()
            .map_err(|_| ErrorCode::Network)?;
        let (builder, destination) = match request {
            Request::Search(query) => {
                let mut url = reqwest::Url::parse(SEARCH).map_err(|_| ErrorCode::Network)?;
                url.query_pairs_mut().append_pair("f_search", query);
                (client.get(url), SEARCH)
            }
            Request::Data(g) => {
                let body =
                    serde_json::json!({"method":"gdata","gidlist":[[g.gid,g.token]],"namespace":1});
                (
                    client
                        .post(API)
                        .header("Content-Type", "application/json")
                        .body(body.to_string()),
                    API,
                )
            }
        };
        let req = builder
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| ErrorCode::Network)?;
        if req.url().as_str().split('?').next() != Some(destination) {
            return Err(ErrorCode::InvalidArgument);
        }
        let response = client.execute(req).map_err(|_| ErrorCode::Network)?;
        let status = response.status().as_u16();
        if matches!(status, 429 | 451 | 503) {
            return Ok((status, String::new()));
        }
        let mut body = String::new();
        response
            .take(LIMIT + 1)
            .read_to_string(&mut body)
            .map_err(|_| ErrorCode::Network)?;
        if body.len() as u64 > LIMIT {
            return Err(ErrorCode::ParseFailed);
        }
        Ok((status, body))
    }
}

#[derive(Default)]
struct Throttle {
    sent: u8,
    last: Option<Instant>,
}
impl Throttle {
    fn wait(&mut self, now: Instant, sleep: impl FnOnce(Duration)) {
        if self.sent == 4 {
            if let Some(last) = self.last {
                sleep(Duration::from_secs(5).saturating_sub(now.saturating_duration_since(last)));
            }
            self.sent = 0;
        }
    }
}
static LIMITER: Mutex<Throttle> = Mutex::new(Throttle {
    sent: 0,
    last: None,
});

fn request(
    http: &impl Transport,
    req: Request<'_>,
    enabled: impl Fn() -> Result<(), IpcError>,
    limiter: &Mutex<Throttle>,
) -> Result<String, IpcError> {
    enabled()?;
    let mut state = limiter.lock().map_err(|_| error(ErrorCode::Internal))?;
    state.wait(Instant::now(), std::thread::sleep);
    enabled()?;
    let result = http.send(req);
    state.sent += 1;
    state.last = Some(Instant::now());
    drop(state);
    result
        .and_then(|(status, body)| {
            if status == 451 {
                return Err(ErrorCode::RegionBlocked);
            }
            let lower = body.to_ascii_lowercase();
            let limit_message = lower.contains("too many requests")
                || lower.contains("temporarily banned")
                || lower.contains("exceeded your image viewing limits");
            // 成功响应中的标题也可能含有限流提示。
            if matches!(status, 429 | 503)
                || (limit_message
                    && (status != 200
                        || !(serde_json::from_str::<serde_json::Value>(&body)
                            .is_ok_and(|v| v["gmetadata"].is_array())
                            || parse_search(&body).is_ok())))
            {
                Err(ErrorCode::RateLimited)
            } else if status != 200 {
                Err(ErrorCode::Network)
            } else {
                Ok(body)
            }
        })
        .map_err(|code| {
            log::warn!("在线查找失败 code={}", code.as_str());
            error(code)
        })
}

#[derive(Deserialize)]
struct Metadata {
    gid: u32,
    tags: Vec<String>,
    title: String,
    title_jpn: String,
    category: String,
    filecount: serde_json::Value,
}
fn data(body: &str, gid: u32) -> Result<Vec<String>, ErrorCode> {
    let json: serde_json::Value = serde_json::from_str(body).map_err(|_| ErrorCode::ParseFailed)?;
    let row = json["gmetadata"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["gid"] == gid))
        .ok_or(ErrorCode::ParseFailed)?;
    if row.get("error").is_some() {
        return Err(ErrorCode::NotFound);
    }
    let info: Metadata = serde_json::from_value(row.clone()).map_err(|_| ErrorCode::ParseFailed)?;
    // 远端元数据不覆盖本地作品资料。
    let _ = (
        info.gid,
        info.title,
        info.title_jpn,
        info.category,
        info.filecount,
    );
    Ok(info.tags)
}

impl Service {
    pub(crate) fn gallery_search(
        &self,
        args: GallerySearchArgs,
    ) -> Result<Vec<GalleryCandidate>, IpcError> {
        let q = args.query.trim();
        if q.is_empty() {
            return Err(error(ErrorCode::InvalidArgument));
        }
        let body = request(&Web, Request::Search(q), || self.check_online(), &LIMITER)?;
        parse_search(&body).map_err(error)
    }
    pub(crate) fn gallery_fetch(&self, args: GalleryFetchArgs) -> Result<bool, IpcError> {
        self.check_online()?;
        let work = WorkId(args.work_id.0);
        let gallery = match args.link {
            Some(link) => Gallery::parse(&link).ok_or_else(|| error(ErrorCode::InvalidArgument))?,
            None => match self
                .db
                .read(|c| online::remembered(c, work))
                .map_err(database)?
            {
                Some(g) => g,
                None => return Ok(false),
            },
        };
        let body = request(
            &Web,
            Request::Data(&gallery),
            || self.check_online(),
            &LIMITER,
        )?;
        let tags = data(&body, gallery.gid).map_err(error)?;
        let (dict, _) = self.vocabulary()?;
        let accepted = self
            .db
            .write(move |tx| online::import(tx, work, &gallery, &tags, &dict, now_ms()))
            .map_err(database)?;
        self.events.suggestions_changed(&self.db);
        if accepted.count > 0 {
            self.events.changes(vec![], vec![args.work_id], vec![]);
            self.wake()
        }
        Ok(true)
    }
}

fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let value = tag
        .split_once(key)?
        .1
        .trim_start()
        .strip_prefix('=')?
        .trim_start();
    let quote = value.chars().next()?;
    if matches!(quote, '\'' | '"') {
        value[1..].split_once(quote).map(|p| p.0)
    } else {
        value.split_whitespace().next()
    }
}

fn decode(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        output.push_str(before);
        rest = after;
        // 限制单个实体的扫描长度，避免连续的 & 导致反复扫描剩余全文。
        if let Some(end) = after.bytes().take(16).position(|b| b == b';') {
            let (entity, tail) = (&after[..end], &after[end + 1..]);
            let ch = match entity {
                "amp" => Some('&'),
                "quot" => Some('"'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                n => n
                    .strip_prefix("#x")
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .or_else(|| n.strip_prefix('#')?.parse().ok())
                    .and_then(char::from_u32),
            };
            if let Some(c) = ch {
                output.push(c);
                rest = tail;
                continue;
            }
        }
        output.push('&');
    }
    output.push_str(rest);
    output
}

// 逐条读取列表行和缩略图卡片，忽略资源地址及脚本，不渲染远端 HTML。
fn candidate(row: &str) -> Option<GalleryCandidate> {
    let mut gallery = None;
    let mut title = None;
    let mut pages = None;
    let mut language = String::new();
    let mut uploaded = String::new();
    for part in row.split('<') {
        if part.starts_with("/tr>") {
            break;
        }
        let Some((tag, text)) = part.split_once('>') else {
            continue;
        };
        let text = text.trim();
        if tag.starts_with("a ") {
            gallery = gallery.or_else(|| Gallery::parse(attribute(tag, " href")?));
        }
        if attribute(tag, " class").is_some_and(|s| s.split_whitespace().any(|k| k == "glink"))
            && !text.is_empty()
        {
            title = Some(decode(text));
            continue;
        }
        if let Some(v) = attribute(tag, " title").and_then(|t| t.strip_prefix("language:")) {
            if !matches!(v, "translated" | "rewrite") {
                language = decode(v)
            }
        }
        if attribute(tag, " id").is_some_and(|id| id.starts_with("posted_"))
            || (text.len() >= 10
                && text.as_bytes()[4] == b'-'
                && text.as_bytes()[7] == b'-'
                && text.as_bytes()[..4].iter().all(u8::is_ascii_digit))
        {
            uploaded = text.into();
        }
        if let Some(n) = text
            .strip_suffix(" pages")
            .or_else(|| text.strip_suffix(" page"))
        {
            if let Ok(count) = n.trim().parse() {
                pages = Some(count);
            }
        }
    }
    let g = gallery?;
    Some(GalleryCandidate {
        gid: g.gid,
        token: g.token,
        title: title?,
        pages: pages?,
        language,
        uploaded,
    })
}
fn parse_search(body: &str) -> Result<Vec<GalleryCandidate>, ErrorCode> {
    let mut results = Vec::new();
    let mut start = None;
    for (pos, _) in body.match_indices('<') {
        let Some((tag, _)) = body[pos + 1..].split_once('>') else {
            break;
        };
        if tag == "tr"
            || tag.starts_with("tr ")
            || attribute(tag, " class").is_some_and(|s| s.split_whitespace().any(|k| k == "gl1t"))
        {
            if let Some(prev) = start.replace(pos) {
                if let Some(item) = candidate(&body[prev..pos]) {
                    results.push(item);
                    if results.len() == 10 {
                        return Ok(results);
                    }
                }
            }
        }
    }
    if let Some(item) = start.and_then(|pos| candidate(&body[pos..])) {
        results.push(item)
    }
    if results.is_empty() && !body.contains("No hits found") && !body.contains("No results found") {
        Err(ErrorCode::ParseFailed)
    } else {
        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    const HTML: &str = include_str!("../../../crates/core/tests/gallery.html");
    const JSON: &str = include_str!("../../../crates/core/tests/gallery.json");
    struct Fake<'a>(u16, &'a str, Cell<usize>);
    impl Transport for Fake<'_> {
        fn send(&self, _: Request<'_>) -> Result<(u16, String), ErrorCode> {
            self.2.set(self.2.get() + 1);
            if self.0 == 0 {
                return Err(ErrorCode::Network);
            }
            Ok((self.0, self.1.to_owned()))
        }
    }
    #[test]
    fn search_and_metadata() {
        let limiter = Mutex::new(Throttle::default());
        let fake = Fake(200, HTML, Cell::new(0));
        let html = request(&fake, Request::Search("合成"), || Ok(()), &limiter).unwrap();
        let rows = parse_search(&html.repeat(12)).unwrap();
        assert_eq!(rows.len(), 10);
        let r = &rows[0];
        assert_eq!(
            (
                r.gid,
                r.token.as_str(),
                r.pages,
                r.title.as_str(),
                r.language.as_str(),
                r.uploaded.as_str()
            ),
            (
                4000000001,
                "abcde00001",
                24,
                "Synthetic & 甲",
                "japanese",
                "2031-03-04 12:34"
            )
        );
        assert!(parse_search("No hits found").unwrap().is_empty());
        assert_eq!(
            parse_search("<main>changed</main>").unwrap_err(),
            ErrorCode::ParseFailed
        );
        let g = Gallery {
            gid: r.gid,
            token: r.token.clone(),
        };
        let json = request(
            &Fake(200, JSON, Cell::new(0)),
            Request::Data(&g),
            || Ok(()),
            &limiter,
        )
        .unwrap();
        assert_eq!(
            data(&json, g.gid).unwrap(),
            ["artist:synthetic blue", "other:synthetic"]
        );
        assert_eq!(data(&json, 4000000002), Err(ErrorCode::NotFound));
        assert_eq!(data("{}", g.gid), Err(ErrorCode::ParseFailed));
    }
    #[test]
    fn thumbnail_cards_keep_their_own_fields() {
        let cards = r#"<div class="gl1t">
            <a href="https://e-hentai.org/g/4000000001/abcde00001/"><div class="glink">合成甲</div></a>
            <div>1 page</div></div>
            <div class="gl1t extra">
            <a href="https://e-hentai.org/g/4000000002/abcde00002/"><div class="glink">合成乙</div></a>
            <div>12 pages</div></div>"#;
        let rows = parse_search(cards).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].title.as_str(), rows[0].pages), ("合成甲", 1));
        assert_eq!((rows[1].gid, rows[1].pages), (4000000002, 12));
    }
    #[test]
    fn titles_are_not_status_messages_or_metadata() {
        let limiter = Mutex::new(Throttle::default());
        let html = HTML.replace(
            "Synthetic &amp; &#x7532;",
            "No hits found: Too Many Requests",
        );
        let fake = Fake(200, &html, Cell::new(0));
        let body = request(&fake, Request::Search("合成"), || Ok(()), &limiter).unwrap();
        assert_eq!(parse_search(&body).unwrap().len(), 1);
        let json = JSON.replace("Synthetic", "Temporarily Banned");
        let gallery = Gallery {
            gid: 4000000001,
            token: "abcde00001".into(),
        };
        let fake = Fake(200, &json, Cell::new(0));
        let body = request(&fake, Request::Data(&gallery), || Ok(()), &limiter).unwrap();
        assert_eq!(data(&body, gallery.gid).unwrap().len(), 2);
        let html = HTML.replace("Synthetic &amp; &#x7532;", "2035-01-02") + "<div>999 pages</div>";
        let rows = parse_search(&html).unwrap();
        assert_eq!(rows[0].uploaded, "2031-03-04 12:34");
        assert_eq!(rows[0].pages, 24);
        assert_eq!(decode("&&&&&#x7532;&amp;"), "&&&&甲&");
    }
    #[test]
    fn disabled_and_failures_never_retry() {
        for (status, body, code) in [
            (451, "Too Many Requests", ErrorCode::RegionBlocked),
            (429, "", ErrorCode::RateLimited),
            (503, "", ErrorCode::RateLimited),
            (200, "Too Many Requests", ErrorCode::RateLimited),
            (0, "", ErrorCode::Network),
        ] {
            let fake = Fake(status, body, Cell::new(0));
            let limiter = Mutex::new(Throttle::default());
            assert!(request(
                &fake,
                Request::Search("x"),
                || Err(error(ErrorCode::OnlineDisabled)),
                &limiter
            )
            .is_err());
            assert_eq!(fake.2.get(), 0);
            assert_eq!(
                request(&fake, Request::Search("x"), || Ok(()), &limiter)
                    .unwrap_err()
                    .code,
                crate::error::wire_code(code)
            );
            assert_eq!(fake.2.get(), 1);
        }
    }
    #[test]
    fn pause_after_four() {
        let limiter = Mutex::new(Throttle::default());
        let fake = Fake(200, HTML, Cell::new(0));
        for _ in 0..4 {
            request(&fake, Request::Search("x"), || Ok(()), &limiter).unwrap();
        }
        let mut state = limiter.lock().unwrap();
        let last = state.last.unwrap();
        let mut delay = None;
        state.wait(last + Duration::from_secs(1), |d| delay = Some(d));
        assert_eq!(delay, Some(Duration::from_secs(4)));
        assert_eq!(state.sent, 0);
    }
}
