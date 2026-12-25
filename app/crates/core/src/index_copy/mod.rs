//! 每个根目录的可选便携索引。副本中的路径只用于数据库匹配。
mod files;
pub use files::modified_at;
mod restore;
pub mod tracking;
pub use restore::{
    finish_registration, hold_registration, pending, protect, restore, undecided_copies,
};

use crate::{
    db::{repo::RootId, LibraryDb},
    error::DbError,
    jobs::now_ms,
};
use serde::Deserialize;
use std::{
    io,
    path::Path,
    sync::{RwLock, RwLockReadGuard},
};

const MAX_JSON_BYTES: u64 = 256 * 1024 * 1024;

/// 可随待决标记保存的副本摘要。
#[derive(Clone, Copy, Deserialize)]
pub struct CopySummary {
    pub written_at: i64,
    pub works: u32,
    pub editions: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
/// 已校验的副本，评分已统一为整数。
pub struct IndexCopy {
    format: u32,
    #[serde(skip)]
    legacy_id: Option<String>,
    #[serde(rename = "appVersion")]
    _app_version: String,
    pub written_at: i64,
    editions: Vec<Edition>,
    works: Vec<Work>,
    folder_rules: Vec<Rule>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Edition {
    rel_path: String,
    format: String,
    size_bytes: i64,
    mtime_ns: i64,
    page_count: i64,
    #[serde(deserialize_with = "decode_fingerprint")]
    fp: Option<[u8; 16]>,
    fp_algo: Option<i64>,
    work: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Work {
    key: i64,
    title: String,
    rating: Option<i64>,
    rating_source: Option<String>,
    acquired_at: Option<i64>,
    tags: Vec<Tag>,
    vetoes: Vec<TagName>,
    series: Vec<Series>,
    progress: Vec<Progress>,
    #[serde(default)]
    favorites: Vec<Favorite>,
    sessions: Vec<Session>,
}
#[derive(Deserialize)]
struct TagName {
    namespace: crate::db::repo::tags::TagNamespace,
    name: String,
}
#[derive(Deserialize)]
struct Tag {
    #[serde(flatten)]
    tag: TagName,
    source: String,
    confirmed: bool,
}
#[derive(Deserialize)]
struct Series {
    name: String,
    index: Option<f64>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Favorite {
    rel_path: String,
    page_name: String,
    page_index: u32,
    created_at: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    rel_path: String,
    page: i64,
    page_count: i64,
    updated_at: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    rel_path: String,
    started_at: i64,
    ended_at: i64,
    pages_turned: i64,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rule {
    rel_path: String,
    meaning: String,
    value: Option<String>,
    source: String,
    updated_at: i64,
}

fn decode_fingerprint<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<[u8; 16]>, D::Error> {
    Option::<String>::deserialize(d)?
        .map(|hex| {
            if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(serde::de::Error::custom("指纹须为 32 位十六进制数"));
            }
            u128::from_str_radix(&hex, 16)
                .map(u128::to_be_bytes)
                .map_err(serde::de::Error::custom)
        })
        .transpose()
}

impl IndexCopy {
    fn valid(&self) -> bool {
        use crate::db::repo::{
            editions::EditionFormat,
            folders::{FolderMeaning, RuleSource},
            tags::TagSource,
        };
        use std::collections::{HashMap, HashSet};
        let keys: HashSet<_> = self.works.iter().map(|w| w.key).collect();
        let mut rule_paths = HashSet::new();
        let paths: HashMap<_, _> = self
            .editions
            .iter()
            .map(|e| (e.rel_path.as_str(), e.work))
            .collect();
        matches!(self.format, 1 | 2)
            && keys.len() == self.works.len()
            && paths.len() == self.editions.len()
            && self.editions.iter().all(|e| {
                keys.contains(&e.work)
                    && crate::scan::valid_relative(&e.rel_path)
                    && EditionFormat::parse(&e.format).is_some()
                    && e.fp.is_some() == e.fp_algo.is_some()
                    && e.size_bytes >= 0
                    && e.page_count >= 0
            })
            && self.works.iter().all(|w| {
                w.rating.is_none_or(|rating| (1..=10).contains(&rating))
                    && matches!(w.rating_source.as_deref(), None | Some("manual" | "folder"))
                    && w.tags.iter().all(|tag| {
                        TagSource::parse(&tag.source).is_some() && !tag.tag.name.trim().is_empty()
                    })
                    && w.vetoes.iter().all(|tag| !tag.name.trim().is_empty())
                    && w.series.iter().all(|s| !s.name.trim().is_empty())
                    && w.progress.iter().all(|p| {
                        paths.get(p.rel_path.as_str()) == Some(&w.key)
                            && (0..p.page_count).contains(&p.page)
                    })
                    && w.favorites.iter().all(|f| {
                        paths.get(f.rel_path.as_str()) == Some(&w.key) && !f.page_name.is_empty()
                    })
                    && w.sessions.iter().all(|s| {
                        paths.get(s.rel_path.as_str()) == Some(&w.key) && s.pages_turned >= 0
                    })
            })
            && self.folder_rules.iter().all(|r| {
                crate::scan::valid_relative(&r.rel_path)
                    && rule_paths.insert(&r.rel_path)
                    && FolderMeaning::parse(&r.meaning).is_some()
                    && (r.meaning != "rating"
                        || crate::folders::validate_value(
                            FolderMeaning::Rating,
                            r.value.as_deref(),
                        )
                        .is_ok())
                    && RuleSource::parse(&r.source).is_some()
            })
    }

    /// 返回副本里的作品数和版本数。
    pub fn counts(&self) -> (usize, usize) {
        (self.works.len(), self.editions.len())
    }
}

/// 读取完整 gzip（包括校验和）并检查版本；没有副本返回 None。
pub fn load(root: &Path) -> io::Result<Option<IndexCopy>> {
    use std::io::Read;
    let Some(file) = files::open(root)? else {
        return Ok(None);
    };
    let mut data = Vec::new();
    flate2::read::MultiGzDecoder::new(file)
        .take(MAX_JSON_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_JSON_BYTES {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let mut copy: IndexCopy =
        serde_json::from_slice(&data).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    if copy.format == 1 {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        copy.legacy_id = Some(format!("{:032x}", twox_hash::XxHash3_128::oneshot(&data)));
        for work in &mut copy.works {
            work.rating = match work.rating {
                None | Some(0) => {
                    work.rating_source = None;
                    None
                }
                Some(n @ 1..=20) => Some((n + 1) / 2),
                _ => return Err(invalid()),
            };
        }
        for rule in &mut copy.folder_rules {
            if rule.meaning == "rating" {
                let n = rule
                    .value
                    .as_deref()
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|&n| n <= 20)
                    .ok_or_else(invalid)?;
                if n == 0 {
                    rule.meaning = "none".into();
                    rule.value = None;
                } else {
                    rule.value = Some(n.div_ceil(2).to_string());
                }
            }
        }
    }
    if !copy.valid() {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    Ok(Some(copy))
}

/// 只在设置开启且无待决恢复时，从同一个 SQLite 快照导出并发布。
pub fn save(db: &LibraryDb, id: RootId, root: &Path) -> Result<(), DbError> {
    let gate = RwLock::new(());
    save_guarded(db, id, root, || gate.read().ok())
}

/// 建目录及发布时分别取得读锁；开关关闭或退出超时时放弃发布。
pub fn save_guarded<'a>(
    db: &LibraryDb,
    id: RootId,
    root: &Path,
    enter: impl Fn() -> Option<RwLockReadGuard<'a, ()>>,
) -> Result<(), DbError> {
    let json = db.read(|c| {
        let view = c.unchecked_transaction()?;
        let allowed: bool = view.query_row(
            "SELECT EXISTS(SELECT 1 FROM settings WHERE key='library.index_copy' AND value='true')
                AND EXISTS(SELECT 1 FROM roots WHERE id=?1)",
            [id],
            |r| r.get(0),
        )?;
        if !allowed || pending(&view, id)? {
            return Ok(None);
        }
        let state: Option<String> = view.query_row(
            "SELECT (SELECT value FROM settings WHERE key='index.restore.'||?1)",
            [id],
            |r| r.get(0),
        )?;
        if state.as_deref() == Some("blocked") {
            return Ok(None);
        }
        let json: String = view.query_row(
            include_str!("snapshot.sql"),
            rusqlite::params![id, env!("CARGO_PKG_VERSION"), now_ms()],
            |r| r.get(0),
        )?;
        Ok(Some((state, json)))
    })?;
    if let Some((state, json)) = json {
        // 保留上一份可读取的副本，避免发布超过读取上限的自生成副本。
        if json.len() as u64 > MAX_JSON_BYTES {
            return Err(io::Error::from(io::ErrorKind::InvalidData).into());
        }
        files::replace(root, enter, |file| {
            // 持有独占临时文件时复核原件，只有完整恢复过的同一份旧副本可升级。
            if let Some(previous) = load(root)? {
                if previous.format == 1 && previous.legacy_id != state {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            use std::io::Write;
            let mut gzip = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
            gzip.write_all(json.as_bytes())?;
            gzip.finish()?;
            Ok(())
        })?;
    }
    Ok(())
}
