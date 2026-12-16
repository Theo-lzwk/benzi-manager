use super::*;
use crate::online::Gallery;
pub(super) struct Eh;
fn gallery(input: &str) -> ResultOf<Gallery> {
    Gallery::parse(input).ok_or(InvalidInput)
}
impl Plugin for Eh {
    fn info(&self) -> &'static PluginInfo {
        &PluginInfo {
            id: "eh",
            name: "E-Hentai",
            description: "标题搜索或画廊链接",
            supported_kinds: &[WorkKind::Comic],
            allowed_hosts: &["e-hentai.org", "api.e-hentai.org"],
            supports_search: true,
            supports_direct_lookup: true,
            offline: false,
            default_enabled: true,
        }
    }
    fn search(&self, q: &str) -> ResultOf<PluginRequest> {
        query_url("https://e-hentai.org/?f_search=", q)
    }
    fn candidates(&self, body: &str) -> ResultOf<Vec<PluginCandidate>> {
        parse_search(body)
    }
    fn lookup(&self, input: &str) -> ResultOf<PluginRequest> {
        let g = gallery(input)?;
        Ok(PluginRequest {
            url: "https://api.e-hentai.org/api.php".into(),
            method: Method::Post,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: Some(
                serde_json::json!({"method":"gdata","gidlist":[[g.gid,g.token]],"namespace":1}),
            ),
        })
    }
    fn check_response(&self, status: u16, body: &str) -> ResultOf<()> {
        if status == 451 {
            return Err(RegionBlocked);
        }
        let lower = body.to_ascii_lowercase();
        if [
            "too many requests",
            "temporarily banned",
            "exceeded your image viewing limits",
        ]
        .iter()
        .any(|s| lower.contains(s))
            && (status != 200
                || !(serde_json::from_str::<Value>(body).is_ok_and(|v| v["gmetadata"].is_array())
                    || parse_search(body).is_ok()))
        {
            return Err(RateLimited);
        }
        // 保留旧画廊 IPC 的状态映射，gdata 的逐条错误仍由详情解析处理。
        if status == 404 {
            return Err(Network);
        }
        check_status(status)
    }
    fn metadata(&self, input: &str, body: &str) -> ResultOf<PluginMetadata> {
        let g = gallery(input)?;
        let json: Value = serde_json::from_str(body).map_err(|_| ParseFailed)?;
        let row = json["gmetadata"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["gid"] == g.gid))
            .ok_or(ParseFailed)?;
        if row.get("error").is_some() {
            return Err(NotFound);
        }
        let info: Metadata = serde_json::from_value(row.clone()).map_err(|_| ParseFailed)?;
        Ok(PluginMetadata {
            provider: "eh".into(),
            external_id: info.gid.to_string(),
            extra_json: Some(serde_json::json!({"token":g.token}).to_string()),
            title: info.title,
            title_jpn: Some(info.title_jpn),
            category: Some(info.category),
            page_count: numeric(&info.filecount).and_then(|n| n.try_into().ok()),
            raw_tags: info.tags,
        })
    }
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
fn candidate(row: &str) -> Option<PluginCandidate> {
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
    Some(PluginCandidate {
        provider: "eh".into(),
        external_id: g.gid.to_string(),
        extra_json: Some(serde_json::json!({"token":g.token,"uploaded":uploaded}).to_string()),
        title: title?,
        page_count: Some(pages?),
        language: Some(language),
        ..Default::default()
    })
}
fn parse_search(body: &str) -> Result<Vec<PluginCandidate>, PluginError> {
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
        Err(PluginError::ParseFailed)
    } else {
        Ok(results)
    }
}

#[test]
fn decode_entities() {
    assert_eq!(decode("&&&&&#x7532;&amp;"), "&&&&甲&");
}
