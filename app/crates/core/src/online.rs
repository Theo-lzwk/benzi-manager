//! 在线标签的本地词表、偏好及归类。网络只在应用层访问。
use crate::{
    db::repo::{
        normalize, tag_aliases,
        tags::{self, TagNamespace as Ns},
        TagId,
    },
    error::DbError,
    naming::{self, groups::Groups},
};
use rusqlite::{params, Connection, Transaction};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

#[derive(Clone, Debug)]
pub struct Settings {
    pub enabled: bool,
    pub new_tag_name: String,
    pub content_limit: u8,
}
/// 独立读取三个设置键，异常值按键回退。
pub fn settings(conn: &Connection) -> Result<Settings, DbError> {
    let mut s = Settings {
        enabled: false,
        new_tag_name: "zh".into(),
        content_limit: 10,
    };
    let mut stmt = conn.prepare(
        "SELECT key,value FROM settings
         WHERE key IN ('online.enabled','online.newTagName','online.contentLimit')",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let value: String = row.get(1)?;
        match row.get::<_, String>(0)?.as_str() {
            "online.enabled" => s.enabled = value == "true",
            "online.newTagName" if value == "\"raw\"" => s.new_tag_name = "raw".into(),
            "online.contentLimit" => {
                if let Ok(n @ (0 | 5 | 10 | 15)) = serde_json::from_str(&value) {
                    s.content_limit = n
                }
            }
            _ => {}
        }
    }
    Ok(s)
}
/// 原子保存在线设置。
pub fn save_settings(tx: &Transaction<'_>, s: &Settings, now: i64) -> Result<(), DbError> {
    if !matches!(s.new_tag_name.as_str(), "zh" | "raw")
        || !matches!(s.content_limit, 0 | 5 | 10 | 15)
    {
        return Err(DbError::InvalidArgument("在线标签设置无效"));
    }
    for (k, v) in [
        ("online.enabled", serde_json::json!(s.enabled)),
        ("online.newTagName", serde_json::json!(s.new_tag_name)),
        ("online.contentLimit", serde_json::json!(s.content_limit)),
    ] {
        tx.execute(
            "INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
            params![k, v.to_string(), now],
        )?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Exclusions {
    version: u32,
    terms: Vec<String>,
    variants: Vec<String>,
}
static EXCLUDED: LazyLock<Option<Exclusions>> = LazyLock::new(|| {
    serde_json::from_str::<Exclusions>(include_str!("../../../dictionaries/online_exclusions.json"))
        .ok()
        .filter(|x| x.version == 1)
});
/// 过滤不导入的写法并转换命名空间。
pub fn namespace(ns: &str, raw: &str) -> Option<Ns> {
    let ns = ns.trim();
    let key = normalize(raw.trim());
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
    let excluded = EXCLUDED.as_ref()?;
    let compact: String = key.chars().filter(|c| c.is_alphanumeric()).collect();
    if key
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| excluded.terms.iter().any(|s| s == w))
        || excluded.variants.iter().any(|s| compact.contains(s))
    {
        return None;
    }
    supported_namespace(ns, key)
}

fn unsupported(ns: &str, raw: &str) -> bool {
    let key = normalize(raw);
    key.trim().is_empty() || supported_namespace(ns, key.trim()).is_none()
}

fn supported_namespace(ns: &str, key: &str) -> Option<Ns> {
    // 用户 12-13：除未成年标签外都导入（S003 D6.3 §10.2.3）。
    match (ns, key) {
        ("parody", "original") => Some(Ns::Attribute),
        ("parody", _) => Some(Ns::Ip),
        ("character", _) => Some(Ns::Character),
        ("artist" | "cosplayer", _) => Some(Ns::Author),
        ("group", _) => Some(Ns::Circle),
        ("language", "translated" | "rewrite" | "speechless" | "text cleaned") => {
            Some(Ns::Attribute)
        }
        ("language", _) => Some(Ns::Language),
        ("female" | "male" | "mixed" | "other" | "location" | "temp", _) => Some(Ns::Content),
        ("reclass", _) => Some(Ns::Attribute),
        _ => None,
    }
}

#[derive(Deserialize)]
struct File {
    version: u32,
    data: Vec<Section>,
}
#[derive(Deserialize)]
struct Section {
    namespace: String,
    data: BTreeMap<String, Translation>,
}
#[derive(Deserialize)]
struct Translation {
    name: String,
}
#[derive(Default)]
pub struct Dictionary {
    pub version: u32,
    entries: BTreeMap<String, BTreeMap<String, String>>,
}
impl Dictionary {
    /// 只保留受支持的标签和译名。
    pub fn parse(bytes: &[u8]) -> Result<Self, DbError> {
        let bad = DbError::InvalidArgument("词表格式或版本无效");
        let file: File =
            serde_json::from_slice(bytes).map_err(|_| DbError::InvalidArgument("词表无法解析"))?;
        if !matches!(file.version, 5..=7) {
            return Err(bad);
        }
        let mut dict = Self {
            version: file.version,
            ..Self::default()
        };
        for section in file.data {
            let ns = section.namespace.trim();
            for (raw, item) in section.data {
                let raw = raw.trim();
                if namespace(ns, raw).is_some() {
                    dict.entries
                        .entry(ns.into())
                        .or_default()
                        .insert(raw.into(), item.name.trim().into());
                }
            }
        }
        if dict.entries.is_empty() {
            return Err(bad);
        }
        Ok(dict)
    }
    /// 查找非空中文名。
    pub fn zh(&self, ns: &str, raw: &str) -> Option<&str> {
        self.entries
            .get(ns.trim())?
            .get(raw.trim())
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }
    /// 按原文、译名或带命名空间的原文搜索。
    pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
        let q = normalize(query.trim());
        self.entries
            .iter()
            .flat_map(|(ns, items)| {
                items
                    .iter()
                    .map(move |(raw, zh)| (ns.as_str(), raw.as_str(), zh))
            })
            .filter(move |(ns, raw, zh)| {
                !q.is_empty()
                    && (normalize(&format!("{ns}:{raw}")).contains(&q)
                        || normalize(zh).contains(&q))
            })
            .map(|(ns, raw, _)| (ns, raw))
    }
}

#[derive(Debug, PartialEq)]
pub enum Target {
    Existing(TagId),
    New {
        namespace: Ns,
        name: String,
        alias: String,
    },
    Skip(&'static str),
}
#[derive(Debug)]
pub struct Classified {
    pub target: Target,
}
#[derive(Default)]
pub struct Entry {
    pub encounters: u32,
    pub pref: Option<String>,
    manual: Option<TagId>,
}
pub struct Classifier<'a> {
    dict: &'a Dictionary,
    groups: Groups,
    existing: HashMap<(Ns, String), TagId>,
    use_zh: bool,
    pub entries: BTreeMap<(String, String), Entry>,
}
impl<'a> Classifier<'a> {
    /// 一批标签共用同一份名字组及用户偏好快照。
    pub fn load(conn: &Connection, dict: &'a Dictionary) -> Result<Self, DbError> {
        let mut stmt = conn.prepare("SELECT namespace,name_norm,id FROM tags")?;
        let existing = stmt
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
            .collect::<Result<HashMap<_, _>, _>>()?;
        let mut entries = BTreeMap::new();
        let mut stmt = conn.prepare(
            "SELECT o.namespace,o.raw,o.encounters,p.pref,a.namespace,a.name,a.pattern_norm
             FROM online_tags o LEFT JOIN online_tag_prefs p USING(namespace,raw)
             LEFT JOIN tag_aliases a ON a.id=o.alias_id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let ns: String = r.get(0)?;
            let raw: String = r.get(1)?;
            if namespace(&ns, &raw).is_none() {
                continue;
            }
            let pattern: Option<String> = r.get(6)?;
            let manual = match (r.get(4)?, r.get::<_, Option<String>>(5)?, pattern) {
                (Some(n), Some(name), Some(pattern)) if pattern == normalize(raw.trim()).trim() => {
                    existing.get(&(n, normalize(&name).trim().into())).copied()
                }
                _ => None,
            };
            entries.insert(
                (ns.trim().into(), raw.trim().into()),
                Entry {
                    encounters: r.get(2)?,
                    pref: r.get(3)?,
                    manual,
                },
            );
        }
        Ok(Self {
            dict,
            existing,
            groups: Groups::load(conn)?,
            entries,
            use_zh: settings(conn)?.new_tag_name == "zh",
        })
    }
    fn find(&self, ns: Ns, name: &str) -> Option<TagId> {
        self.existing
            .get(&(ns, normalize(name).trim().into()))
            .copied()
            .or_else(|| self.groups.get(ns, name)?.tags.first().map(|t| t.0))
    }
    /// 依次检查手动对照、已有名字组、内置词典和新建规则。
    pub fn classify(&self, ns: &str, raw: &str) -> Classified {
        Classified {
            target: self.resolve(ns, raw),
        }
    }
    fn resolve(&self, ns: &str, raw: &str) -> Target {
        let (ns, raw) = (ns.trim(), raw.trim());
        let Some(n) = namespace(ns, raw) else {
            return Target::Skip(if unsupported(ns, raw) {
                "不支持该标签"
            } else {
                "不支持或已排除"
            });
        };
        if let Some(entry) = self.entries.get(&(ns.into(), raw.into())) {
            if entry.pref.as_deref() == Some("skip") {
                return Target::Skip("不导入");
            }
            if let Some(id) = entry.manual {
                return Target::Existing(id);
            }
        }
        let zh = self.dict.zh(ns, raw);
        let mut names = std::iter::once(raw).chain(zh);
        if let Some(id) = names.clone().find_map(|s| self.find(n, s)) {
            return Target::Existing(id);
        }
        // parody:original 固定归属性「原创」，不随词表和显示名设置变化。
        let canonical = if ns == "parody" && normalize(raw).trim() == "original" {
            Some("原创")
        } else {
            names.find_map(|s| match n {
                Ns::Ip => naming::canonical_ip(s),
                Ns::Content => naming::dictionary::canonical_content(s),
                _ => None,
            })
        };
        if let Some(id) = canonical.and_then(|s| self.find(n, s)) {
            return Target::Existing(id);
        }
        let name = canonical.or(zh.filter(|_| self.use_zh)).unwrap_or(raw);
        Target::New {
            namespace: n,
            name: name.into(),
            alias: raw.into(),
        }
    }
}

/// 预先添加用零次，在线查找遇到时递增。
pub fn record(tx: &Transaction<'_>, ns: &str, raw: &str, seen: bool) -> Result<(), DbError> {
    let (ns, raw) = (ns.trim(), raw.trim());
    if namespace(ns, raw).is_some() {
        tx.execute(
            "INSERT INTO online_tags(namespace,raw,encounters) VALUES(?1,?2,?3)
             ON CONFLICT(namespace,raw) DO UPDATE SET encounters=encounters+excluded.encounters",
            params![ns, raw, seen],
        )?;
    }
    Ok(())
}
/// 保存对照或偏好，别名和重建任务在同一事务生效。
pub fn set(
    tx: &Transaction<'_>,
    ns: &str,
    raw: &str,
    action: &str,
    target: Option<(Ns, &str)>,
    now: i64,
) -> Result<(), DbError> {
    let (ns, raw) = (ns.trim(), raw.trim());
    if namespace(ns, raw).is_none() {
        return Err(DbError::InvalidArgument(if unsupported(ns, raw) {
            "不支持该标签"
        } else {
            "标签已排除"
        }));
    }
    record(tx, ns, raw, false)?;
    match action {
        "add" => {}
        "map" => {
            let (n, name) = target.ok_or(DbError::InvalidArgument("缺少对应标签"))?;
            let id = tags::get_or_create(tx, n, name.trim(), now)?;
            let tag = tags::get(tx, id)?;
            let old = tx.query_row(
                "SELECT COALESCE(a.id, (SELECT id FROM tag_aliases WHERE pattern_norm=?3))
                 FROM online_tags o LEFT JOIN tag_aliases a
                 ON a.id=o.alias_id AND a.pattern_norm=?3 WHERE o.namespace=?1 AND o.raw=?2",
                params![ns, raw, normalize(raw).trim()],
                |r| r.get(0),
            )?;
            let alias = tag_aliases::upsert(tx, old, raw, Some((n, &tag.name)), now)?;
            tx.execute(
                "UPDATE online_tags SET alias_id=?3 WHERE namespace=?1 AND raw=?2",
                params![ns, raw, alias.id],
            )?;
            tx.execute(
                "DELETE FROM online_tag_prefs WHERE namespace=?1 AND raw=?2 AND pref='skip'",
                params![ns, raw],
            )?;
        }
        "skip" | "favorite" | "clear" => {
            tx.execute(
                "DELETE FROM online_tag_prefs WHERE namespace=?1 AND raw=?2",
                params![ns, raw],
            )?;
            if action != "clear" {
                tx.execute(
                    "INSERT INTO online_tag_prefs(namespace,raw,pref) VALUES(?1,?2,?3)",
                    params![ns, raw, action],
                )?;
            }
        }
        _ => return Err(DbError::InvalidArgument("未知对照操作")),
    }
    Ok(())
}

use crate::db::repo::{suggestions, WorkId};
use rusqlite::OptionalExtension;

/// 只接受完整的画廊链接，绝不将输入地址用于 HTTP 请求。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gallery {
    pub gid: u32,
    pub token: String,
}
impl Gallery {
    /// 解析两站共用的编号和令牌。
    pub fn parse(link: &str) -> Option<Self> {
        let path = link.trim().strip_prefix("https://")?;
        let mut parts = path.strip_suffix('/').unwrap_or(path).split('/');
        if !matches!(parts.next()?, "e-hentai.org" | "exhentai.org") || parts.next()? != "g" {
            return None;
        }
        let id = parts.next()?;
        let token = parts.next()?;
        if parts.next().is_some()
            || !id.bytes().all(|b| b.is_ascii_digit())
            || token.len() != 10
            || !token.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        Some(Self {
            gid: id.parse().ok().filter(|n| *n > 0)?,
            token: token.into(),
        })
    }
}

/// 读取用户上次成功使用的画廊。
pub fn remembered(conn: &Connection, work: WorkId) -> Result<Option<Gallery>, DbError> {
    Ok(conn
        .query_row(
            "SELECT gid,token FROM work_online_refs WHERE work_id=?1 AND site='eh'",
            [work],
            |r| {
                Ok(Gallery {
                    gid: r.get(0)?,
                    token: r.get(1)?,
                })
            },
        )
        .optional()?)
}

/// 在同一事务内记录对照次数、画廊和建议。排序稳定，截断前合并同一目标。
pub fn import(
    tx: &Transaction<'_>,
    work: WorkId,
    gallery: &Gallery,
    raw_tags: &[String],
    dict: &Dictionary,
    now: i64,
) -> Result<suggestions::Accepted, DbError> {
    let opts = settings(tx)?;
    if !opts.enabled {
        return Err(DbError::InvalidArgument("在线标签已关闭"));
    }
    let classifier = Classifier::load(tx, dict)?;
    let mut ranked = Vec::new();
    for tag in raw_tags {
        let (ns, raw) = tag.split_once(':').unwrap_or(("temp", tag));
        let (ns, raw) = (ns.trim(), raw.trim());
        if raw.is_empty() {
            continue;
        }
        record(tx, ns, raw, true)?;
        let (target, name, count, alias) = match classifier.classify(ns, raw).target {
            Target::Skip(_) => continue,
            Target::Existing(id) => {
                let t = tags::get(tx, id)?;
                (t.namespace, t.name, t.work_count, None)
            }
            Target::New {
                namespace,
                name,
                alias,
            } => (namespace, name, 0, Some(alias)),
        };
        let favorite = classifier
            .entries
            .get(&(ns.into(), raw.into()))
            .and_then(|e| e.pref.as_deref())
            == Some("favorite");
        let rank = if target != Ns::Content || favorite {
            (0, 0)
        } else if count > 0 {
            (1, -count)
        } else if [Some(raw), dict.zh(ns, raw), Some(&name)]
            .into_iter()
            .flatten()
            .any(|s| naming::dictionary::canonical_content(s).is_some())
        {
            (2, 0)
        } else {
            (3, 0)
        };
        ranked.push((rank, (target, name, alias)));
    }
    ranked.sort_by_key(|x| x.0);
    let mut seen = std::collections::HashSet::new();
    let (mut chars, mut content) = (0, 0usize);
    let items = ranked
        .into_iter()
        .map(|x| x.1)
        .filter(|(ns, name, _)| {
            if !seen.insert((ns.as_str(), normalize(name).trim().to_owned())) {
                return false;
            }
            match ns {
                Ns::Character => {
                    chars += 1;
                    chars <= 10
                }
                Ns::Content => {
                    content += 1;
                    opts.content_limit == 0 || content <= usize::from(opts.content_limit)
                }
                _ => true,
            }
        })
        .collect();
    tx.execute("INSERT INTO work_online_refs(work_id,site,gid,token,fetched_at) VALUES(?1,'eh',?2,?3,?4)
    ON CONFLICT(work_id) DO UPDATE SET gid=excluded.gid,token=excluded.token,fetched_at=excluded.fetched_at",params![work,gallery.gid,gallery.token,now])?;
    suggestions::add_online(tx, work, items, now)
}
