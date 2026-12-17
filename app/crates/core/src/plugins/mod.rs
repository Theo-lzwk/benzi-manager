//! 内建元数据来源。这里只描述请求，所有网络权限由宿主执行。
mod chaika;
mod ranking;
pub use ranking::{rank_candidates, RankedCandidate};
mod eh;
mod hitomi;
use crate::error::DbError;
#[doc(hidden)]
pub use hitomi::sha256;
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkKind {
    Comic,
    Audio,
    Video,
    Game,
}
impl WorkKind {
    /// 与序列化及 IPC 共用的媒体类型名。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Comic => "comic",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Game => "game",
        }
    }
}
#[derive(Debug)]
pub struct PluginInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub supported_kinds: &'static [WorkKind],
    pub allowed_hosts: &'static [&'static str],
    pub supports_search: bool,
    pub supports_direct_lookup: bool,
    pub offline: bool,
    pub default_enabled: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginCandidate {
    pub provider: String,
    pub external_id: String,
    pub extra_json: Option<String>,
    pub title: String,
    pub title_jpn: Option<String>,
    pub category: Option<String>,
    pub page_count: Option<u32>,
    pub language: Option<String>,
    pub posted_at: Option<i64>,
    pub tags_preview: Vec<String>,
}
#[derive(Debug, Default, PartialEq)]
pub struct PluginMetadata {
    pub provider: String,
    pub external_id: String,
    pub extra_json: Option<String>,
    pub title: String,
    pub title_jpn: Option<String>,
    pub category: Option<String>,
    pub page_count: Option<u32>,
    pub raw_tags: Vec<String>,
}
#[derive(Debug, PartialEq)]
pub enum Method {
    Get,
    Post,
}
#[derive(Debug)]
pub struct PluginRequest {
    pub method: Method,
    pub url: String,
    pub body: Option<Value>,
    pub headers: Vec<(String, String)>,
}
impl PluginRequest {
    /// 指定包含两端的字节范围。
    pub fn with_range(mut self, start: u64, end: u64) -> Self {
        self.headers
            .push(("Range".into(), format!("bytes={start}-{end}")));
        self
    }
    fn get(url: String) -> Self {
        Self {
            method: Method::Get,
            url,
            body: None,
            headers: vec![],
        }
    }
}
#[derive(Debug, thiserror::Error, PartialEq, Eq, Clone, Copy)]
pub enum PluginError {
    #[error("联网已关闭")]
    Disabled,
    #[error("来源已停用")]
    SourceDisabled,
    #[error("地区受限")]
    RegionBlocked,
    #[error("请求过于频繁")]
    RateLimited,
    #[error("请求超时")]
    Timeout,
    #[error("已取消")]
    Cancelled,
    #[error("网络错误")]
    Network,
    #[error("响应解析失败")]
    ParseFailed,
    #[error("未找到作品")]
    NotFound,
    #[error("输入无效")]
    InvalidInput,
    #[error("不允许访问该地址")]
    HostNotAllowed,
}
use PluginError::*;
type ResultOf<T> = Result<T, PluginError>;
pub trait Plugin: Sync {
    /// 声明能力和宿主白名单。
    fn info(&self) -> &'static PluginInfo;
    /// 只接受用户确认的搜索词。
    fn search(&self, _query: &str) -> ResultOf<PluginRequest> {
        Err(InvalidInput)
    }
    /// 执行搜索，默认解析单次请求的文本响应。
    fn search_candidates(
        &self,
        query: &str,
        fetch: &(dyn Fn(PluginRequest) -> ResultOf<Vec<u8>> + Sync),
    ) -> ResultOf<Vec<PluginCandidate>> {
        let bytes = fetch(self.search(query)?)?;
        self.candidates(std::str::from_utf8(&bytes).map_err(|_| ParseFailed)?)
    }
    /// 解析搜索响应。
    fn candidates(&self, _body: &str) -> ResultOf<Vec<PluginCandidate>> {
        Err(InvalidInput)
    }
    /// 从编号或链接构造固定目标的请求。
    fn lookup(&self, input: &str) -> ResultOf<PluginRequest>;
    /// 按原查询标识匹配详情。
    fn metadata(&self, input: &str, body: &str) -> ResultOf<PluginMetadata>;
    /// 将站点状态映射为统一错误。
    fn check_response(&self, status: u16, _body: &str) -> ResultOf<()> {
        check_status(status)
    }
}
fn check_status(status: u16) -> ResultOf<()> {
    match status {
        200 => Ok(()),
        451 => Err(RegionBlocked),
        429 | 503 => Err(RateLimited),
        404 => Err(NotFound),
        _ => Err(Network),
    }
}
struct OfflineEh;

impl Plugin for OfflineEh {
    fn info(&self) -> &'static PluginInfo {
        &PluginInfo {
            id: crate::offline_packs::OFFLINE_EH_ID,
            name: "离线数据包 (E-Hentai)",
            description: "仅查询本地导入的作品记录",
            supported_kinds: &[WorkKind::Comic],
            allowed_hosts: &[],
            supports_search: true,
            supports_direct_lookup: true,
            offline: true,
            default_enabled: true,
        }
    }
    fn lookup(&self, _: &str) -> ResultOf<PluginRequest> {
        Err(HostNotAllowed)
    }
    fn metadata(&self, _: &str, _: &str) -> ResultOf<PluginMetadata> {
        Err(HostNotAllowed)
    }
}

pub static REGISTRY: &[&dyn Plugin] = &[&eh::Eh, &chaika::Chaika, &hitomi::Hitomi, &OfflineEh];
/// 按稳定来源编号查找内建插件。
pub fn find(id: &str) -> Option<&'static dyn Plugin> {
    REGISTRY.iter().copied().find(|p| p.info().id == id)
}
fn number(id: &str) -> ResultOf<u64> {
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(InvalidInput);
    }
    id.parse().ok().filter(|n| *n > 0).ok_or(InvalidInput)
}
fn numeric(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
fn validate_query(query: &str) -> ResultOf<&str> {
    let q = query.trim();
    if q.is_empty()
        || q.contains('\\')
        || q.starts_with('/')
        || q.starts_with("~/")
        || q.starts_with("../")
        || q.starts_with("./")
        || (q.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && q.as_bytes().get(1) == Some(&b':')
            && !q[2..].starts_with(char::is_whitespace))
        || q.trim_end_matches('.')
            .rsplit_once('.')
            .is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "zip"
                        | "cbz"
                        | "rar"
                        | "cbr"
                        | "7z"
                        | "cb7"
                        | "pdf"
                        | "jpeg"
                        | "jpg"
                        | "png"
                        | "webp"
                        | "avif"
                        | "gif"
                        | "bmp"
                )
            })
        || (matches!(q.len(), 32 | 40 | 64 | 128) && q.bytes().all(|b| b.is_ascii_hexdigit()))
        || q.contains("://")
        || query.chars().any(char::is_control)
    {
        return Err(InvalidInput);
    }
    Ok(q)
}
fn query_url(base: &str, query: &str) -> ResultOf<PluginRequest> {
    let q = validate_query(query)?;
    let mut url = base.to_owned();
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            url.push(char::from(b))
        } else {
            url.push_str(&format!("%{b:02X}"))
        }
    }
    Ok(PluginRequest::get(url))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub sources: Vec<Source>,
    pub timeout_secs: u32,
    pub proxy_url: Option<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            sources: vec![],
            timeout_secs: 15,
            proxy_url: None,
        }
        .normalized()
    }
}
impl Config {
    /// 保留已知来源首次出现的位置和授权，补齐新增来源。
    pub fn normalized(mut self) -> Self {
        let mut seen = std::collections::HashSet::new();
        self.sources
            .retain(|s| find(&s.id).is_some() && seen.insert(s.id.clone()));
        for info in REGISTRY.iter().map(|p| p.info()) {
            if seen.insert(info.id.into()) {
                self.sources.push(Source {
                    id: info.id.into(),
                    enabled: info.default_enabled,
                })
            }
        }
        self
    }
}
/// 配置缺失时使用默认值，损坏时拒绝联网。
pub fn config(conn: &Connection) -> Result<Config, DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key='plugins.config'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        None => Ok(Config::default()),
        Some(s) => serde_json::from_str::<Config>(&s)
            .map(Config::normalized)
            .map_err(|_| DbError::InvalidArgument("来源设置损坏")),
    }
}
/// 保存已由宿主校验过的配置。
pub fn save_config(tx: &Transaction<'_>, config: &Config, now: i64) -> Result<(), DbError> {
    let json =
        serde_json::to_string(config).map_err(|_| DbError::InvalidArgument("来源设置无效"))?;
    tx.execute("INSERT INTO settings(key,value,updated_at) VALUES('plugins.config',?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",rusqlite::params![json,now])?;
    Ok(())
}
