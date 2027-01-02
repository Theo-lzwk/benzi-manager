//! 在线标签的本地词表、偏好及归类。网络只在应用层访问。
pub(crate) mod local;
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
use std::collections::{BTreeMap, HashMap};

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

/// 根据来源命名空间和非空标签名确定本地命名空间。
pub fn namespace(ns: &str, raw: &str) -> Option<Ns> {
    let ns = ns.trim();
    let key = normalize(raw.trim());
    let key = key.trim();
    if key.is_empty() {
        return None;
    }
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
    // 解析词表时建立一次，不能为每个普通原词扫描整张词表。
    local_names: HashMap<String, Vec<(String, Ns, String)>>,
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
        for (source, terms) in &dict.entries {
            for (raw, zh) in terms {
                let Some(category) = namespace(source, raw) else {
                    continue;
                };
                if !zh.is_empty() && !zh.contains(char::is_control) {
                    let key = normalize(raw).trim().to_owned();
                    dict.local_names.entry(key.clone()).or_default().push((
                        source.clone(),
                        category,
                        zh.clone(),
                    ));
                    let translated = normalize(zh).trim().to_owned();
                    if translated != key {
                        dict.local_names.entry(translated).or_default().push((
                            source.clone(),
                            category,
                            zh.clone(),
                        ));
                    }
                }
            }
        }
        Ok(dict)
    }
    /// 供桌面单标签删除核对同一份已发布词表。空译名、来源和派生的歧义也属于内容。
    pub fn same_contents(&self, other: &Self) -> bool {
        self.version == other.version
            && self.entries == other.entries
            && self.local_names == other.local_names
    }

    /// 查找非空中文名。
    pub fn zh(&self, ns: &str, raw: &str) -> Option<&str> {
        self.entries
            .get(ns.trim())?
            .get(raw.trim())
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }
    // 文件中常见首字母大写或全角。没有精确译名时，仅接受同来源的唯一译名。
    pub(crate) fn local_translation(&self, ns: &str, raw: &str) -> Option<&str> {
        self.zh(ns, raw).or_else(|| {
            let mut matches = self
                .local_names
                .get(normalize(raw).trim())?
                .iter()
                .filter(|(source, _, _)| ns.is_empty() || source == ns)
                .map(|(_, _, name)| name.as_str());
            let first = matches.next()?;
            matches.all(|name| name == first).then_some(first)
        })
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
    pub(crate) manual: Option<TagId>,
}
pub struct Classifier<'a> {
    skipped: std::collections::HashSet<(String, String)>,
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
            let key = (ns.trim().to_owned(), raw.trim().to_owned());
            let encounters: u32 = r.get(2)?;
            let pref: Option<String> = r.get(3)?;
            let exact = ns == key.0 && raw == key.1;
            entries
                .entry(key)
                .and_modify(|e: &mut Entry| {
                    e.encounters = e.encounters.saturating_add(encounters);
                    if e.pref.as_deref() != Some("skip")
                        && (pref.as_deref() == Some("skip")
                            || (exact && pref.is_some())
                            || e.pref.is_none())
                    {
                        e.pref = pref.clone();
                    }
                    if (exact && manual.is_some()) || e.manual.is_none() {
                        e.manual = manual;
                    }
                })
                .or_insert(Entry {
                    encounters,
                    pref,
                    manual,
                });
        }
        // 旧库的偏好可能先于 online_tags 记录，且词形可能只差大小写或宽度。
        let skipped = crate::local_metadata::mapping::skips(conn)?
            .into_iter()
            .map(|(ns, word)| crate::local_metadata::mapping::key(&format!("{ns}:{word}")))
            .collect();
        for ((ns, word), entry) in &mut entries {
            if std::collections::HashSet::contains(
                &skipped,
                &crate::local_metadata::mapping::key(&format!("{ns}:{word}")),
            ) {
                entry.pref = Some("skip".into());
            }
        }
        Ok(Self {
            skipped,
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
            return Target::Skip("不支持该标签");
        };
        if self
            .skipped
            .contains(&crate::local_metadata::mapping::key(&format!("{ns}:{raw}")))
        {
            return Target::Skip("不导入");
        }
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
    use crate::{local_import, local_metadata::mapping};
    // 在线管理没有终止批次的确认流程。影响本地归类的更改必须等待旧批次结束。
    let variants = if matches!(action, "skip" | "map" | "favorite" | "clear") {
        let k = mapping::key(&format!("{ns}:{raw}"));
        mapping::skips(tx)?
            .into_iter()
            .filter(|(prefix, word)| mapping::key(&format!("{prefix}:{word}")) == k)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let was_blocked = !variants.is_empty();
    let shared = action == "map" || (action == "skip") != was_blocked;
    if shared {
        let uid: String =
            tx.query_row("SELECT uid FROM local_options WHERE singleton=1", [], |r| {
                r.get(0)
            })?;
        if !local_import::cancellable(tx, &uid)?.is_empty() {
            return Err(DbError::Conflict(
                "请先完成或取消未结束的本地导入任务，再修改在线对照。",
            ));
        }
    }
    for (prefix, word) in variants {
        tx.execute(
            "DELETE FROM online_tag_prefs WHERE namespace=?1 AND raw=?2 AND pref='skip'",
            params![prefix, word],
        )?;
    }
    set_in_transaction(tx, ns, raw, action, target, now)?;
    if shared {
        tx.execute(
            "UPDATE local_options SET revision=revision+1 WHERE singleton=1",
            [],
        )?;
    }
    Ok(())
}

// 本地保存逻辑已复核取消范围，并统一递增修订。
pub(crate) fn block_for_mapping(
    tx: &Transaction<'_>,
    ns: &str,
    raw: &str,
    now: i64,
) -> Result<(), DbError> {
    set_in_transaction(tx, ns, raw, "skip", None, now)
}

fn set_in_transaction(
    tx: &Transaction<'_>,
    ns: &str,
    raw: &str,
    action: &str,
    target: Option<(Ns, &str)>,
    now: i64,
) -> Result<(), DbError> {
    let (ns, raw) = (ns.trim(), raw.trim());
    namespace(ns, raw).ok_or(DbError::InvalidArgument("不支持该标签"))?;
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
                "DELETE FROM online_tag_prefs
                 WHERE trim(namespace, char(9,10,13,32))=?1
                   AND trim(raw, char(9,10,13,32))=?2
                   AND pref='skip'",
                params![ns, raw],
            )?;
        }
        "skip" | "favorite" | "clear" => {
            tx.execute(
                "DELETE FROM online_tag_prefs
                 WHERE trim(namespace, char(9,10,13,32))=?1
                   AND trim(raw, char(9,10,13,32))=?2",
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
            "SELECT CAST(external_id AS INTEGER),json_extract(extra_json,'$.token')
             FROM work_online_refs WHERE work_id=?1 AND provider='eh'
               AND CASE WHEN json_valid(extra_json) THEN json_type(extra_json,'$.token')='text'
                AND length(json_extract(extra_json,'$.token'))=10
                AND json_extract(extra_json,'$.token') NOT GLOB '*[^0-9a-fA-F]*' END
             ORDER BY fetched_at DESC,external_id LIMIT 1",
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
    let reference = WorkOnlineRef {
        provider: "eh".into(),
        external_id: gallery.gid.to_string(),
        extra_json: Some(serde_json::json!({"token":gallery.token}).to_string()),
        fetched_at: now,
    };
    Ok(apply(tx, work, &reference, raw_tags, dict, true)?.1)
}
#[derive(Debug, Clone)]
pub struct WorkOnlineRef {
    pub provider: String,
    pub external_id: String,
    pub extra_json: Option<String>,
    pub fetched_at: i64,
}
/// 列出全部关联。
pub fn list_work_refs(conn: &Connection, work: WorkId) -> Result<Vec<WorkOnlineRef>, DbError> {
    let mut stmt=conn.prepare("SELECT provider,external_id,extra_json,fetched_at FROM work_online_refs WHERE work_id=?1 ORDER BY fetched_at DESC,provider,external_id")?;
    let rows = stmt.query_map([work], |r| {
        Ok(WorkOnlineRef {
            provider: r.get(0)?,
            external_id: r.get(1)?,
            extra_json: r.get(2)?,
            fetched_at: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// 只刷新指定的来源和编号。
pub fn upsert_work_ref(
    tx: &Transaction<'_>,
    work: WorkId,
    provider: &str,
    external_id: &str,
    extra_json: Option<&str>,
    now: i64,
) -> Result<(), DbError> {
    tx.execute("INSERT INTO work_online_refs(work_id,provider,external_id,extra_json,fetched_at) VALUES(?1,?2,?3,?4,?5)
ON CONFLICT(work_id,provider,external_id) DO UPDATE SET extra_json=excluded.extra_json,fetched_at=excluded.fetched_at",params![work,provider,external_id,extra_json,now])?;
    Ok(())
}

#[derive(Debug)]
pub struct TagDiff {
    pub provider: String,
    pub raw_tag: String,
    pub namespace: Option<Ns>,
    pub name: String,
    pub status: &'static str,
    pub reason: &'static str,
    pub default_selected: bool,
    pub online_alias: Option<String>,
}
/// 只读计算差异，按本地标签和别名归一后应用默认上限。
pub fn preview(
    conn: &Connection,
    work: WorkId,
    provider: &str,
    raw_tags: &[String],
    dict: &Dictionary,
) -> Result<Vec<TagDiff>, DbError> {
    preview_with_limits(conn, work, provider, raw_tags, dict, Policy::Online(false))
}

pub(crate) enum Policy<'a> {
    Local(&'a crate::local_metadata::mapping::HistoryIndex),
    Online(bool),
}

/// 按预览排序后的唯一位置计数，已有、拒绝和待选也占用本地导入额度。
#[derive(Default)]
pub(crate) struct TagPositions {
    characters: usize,
    content: usize,
}

impl TagPositions {
    pub(crate) fn advance(&mut self, n: Ns, opts: &Settings) -> &'static str {
        self.characters += usize::from(n == Ns::Character);
        self.content += usize::from(n == Ns::Content);
        if n == Ns::Character && self.characters > 10 {
            "超出角色标签上限"
        } else if n == Ns::Content
            && opts.content_limit > 0
            && self.content > usize::from(opts.content_limit)
        {
            "超出内容标签上限"
        } else {
            ""
        }
    }
}

pub(crate) fn preview_with_limits(
    conn: &Connection,
    work: WorkId,
    provider: &str,
    raw_tags: &[String],
    dict: &Dictionary,
    policy: Policy<'_>,
) -> Result<Vec<TagDiff>, DbError> {
    let count_blocked = !matches!(policy, Policy::Online(false));
    let opts = settings(conn)?;
    let (classifier, aliases) = if matches!(&policy,Policy::Local(history) if history.scoped()) {
        let rows = tag_aliases::list(conn)?;
        let aliases = tag_aliases::Aliases::from_list(&rows);
        (
            Classifier::for_reading(conn, dict, raw_tags, &rows, &aliases)?,
            aliases,
        )
    } else {
        (
            Classifier::load(conn, dict)?,
            tag_aliases::Aliases::load(conn)?,
        )
    };
    let local = match policy {
        Policy::Local(history) => Some((
            local::Resolver::load(conn, &classifier, &aliases, raw_tags)?,
            history,
        )),
        Policy::Online(_) => None,
    };
    let key_for = if local.is_some() {
        local::preview_key
    } else {
        suggestions::comparison_key
    };
    let mut states = HashMap::new();
    let mut stmt=conn.prepare("SELECT namespace,name,'existing' FROM work_tags JOIN tags ON tags.id=tag_id WHERE work_id=?1
UNION ALL SELECT namespace,name,'rejected' FROM tag_vetoes JOIN tags ON tags.id=tag_id WHERE work_id=?1
UNION ALL SELECT namespace,name,state FROM tag_suggestions WHERE work_id=?1")?;
    let mut rows = stmt.query([work])?;
    while let Some(r) = rows.next()? {
        let (ns, name, state): (Ns, String, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
        let mut put = |n: Ns, s: &str| {
            states
                .entry((n, key_for(n, s)))
                .or_insert_with(|| state.clone());
        };
        put(ns, &name);
        // 同名的其他分类不能借全局别名伪造当前目标的已有、拒绝或待选状态。
        // 统一改名已在原事务迁移作品关系和建议，旧名也不再参与状态推断。
        if let Some((n, s)) = aliases.resolve_tag(ns, &name).filter(|(n, _)| {
            *n == ns
                && !local
                    .as_ref()
                    .is_some_and(|(resolver, _)| resolver.is_old_name(&name))
        }) {
            put(n, s);
        }
    }
    let mut ranked = Vec::new();
    let mut skipped = Vec::new();
    let mut result = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for tag in raw_tags {
        let (ns, raw) = tag.split_once(':').unwrap_or(("temp", tag));
        let (ns, raw) = (ns.trim(), raw.trim());
        if raw.is_empty() {
            continue;
        }

        let choice = if let Some((resolver, history)) = &local {
            match resolver.resolve(tag, history)? {
                Ok(target) => target,
                Err((namespace, name, reason)) => {
                    result.push(TagDiff {
                        provider: provider.into(),
                        raw_tag: tag.clone(),
                        namespace,
                        name,
                        status: "skipped",
                        reason,
                        default_selected: false,
                        online_alias: None,
                    });
                    continue;
                }
            }
        } else {
            classifier.classify(ns, raw).target
        };
        let (target, name, count, alias) = match choice {
            Target::Skip(reason) => {
                skipped.push((
                    ns,
                    TagDiff {
                        provider: provider.into(),
                        raw_tag: tag.clone(),
                        namespace: namespace(ns, raw),
                        name: raw.into(),
                        status: "skipped",
                        reason,
                        default_selected: false,
                        online_alias: None,
                    },
                ));
                continue;
            }
            Target::Existing(id) => {
                let t = tags::get(conn, id)?;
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

        let (target, name) = if local.is_some() {
            (target, name)
        } else {
            aliases
                .resolve_tag(target, &name)
                .filter(|(n, _)| *n == target)
                .map(|(n, s)| (n, s.to_owned()))
                .unwrap_or((target, name))
        };
        ranked.push((rank, target, name, alias, tag));
    }
    ranked.sort_by_key(|x| x.0);
    let mut positions = TagPositions::default();
    for (_, n, name, alias, tag) in ranked {
        let key = key_for(n, &name);
        if !seen.insert((n, key.clone())) {
            // 同义词只占一次限额、写一次，但保留每个原词供本次排除及独立屏蔽。
            if local.is_some() {
                result.push(TagDiff {
                    provider: provider.into(),
                    raw_tag: tag.clone(),
                    namespace: Some(n),
                    name,
                    status: "skipped",
                    reason: "synonym",
                    default_selected: false,
                    online_alias: None,
                });
            }
            continue;
        }
        let state = states
            .get(&(n, key))
            .or_else(|| {
                let (resolver, _) = local.as_ref()?;
                let (raw_ns, raw_key) = resolver.original_key(tag, n)?;
                states.get(&(raw_ns, raw_key))
            })
            .map(String::as_str);
        // 旧批量上限按候选位置计算，避免重试时逐次导入上限之后的标签。
        let limit = if count_blocked || state.is_none() {
            positions.advance(n, &opts)
        } else {
            ""
        };
        let raw = crate::local_metadata::mapping::key(tag);
        let mut keys = crate::reading_tags::policy::name_keys(&aliases, n, &name);
        if let Some(source) = namespace(&raw.0, &raw.1) {
            keys.extend(crate::reading_tags::policy::name_keys(
                &aliases, source, &raw.1,
            ));
        }
        keys.push(raw);
        let denied = crate::reading_tags::policy::protected(conn, work.0, &keys, None)?;
        let (status, reason) = match state {
            _ if denied && state != Some("existing") => ("rejected", "曾被拒绝或手动移除"),
            Some("existing") => ("existing", "已有标签"),
            Some("pending") => ("pending", "已在待确认"),
            Some(_) => ("rejected", "曾被拒绝或手动移除"),
            None => ("new", limit),
        };
        result.push(TagDiff {
            provider: provider.into(),
            raw_tag: tag.clone(),
            namespace: Some(n),
            name,
            status,
            reason,
            default_selected: status == "new" && reason.is_empty(),
            online_alias: alias,
        });
    }
    // 单条原始标签的跳过偏好不应遮住同一目标的其他可导入标签。
    let mut unsupported = std::collections::HashSet::new();
    result.extend(
        skipped
            .into_iter()
            .filter(|(source_ns, tag)| {
                if let Some(ns) = tag.namespace {
                    seen.insert((ns, suggestions::comparison_key(ns, &tag.name)))
                } else {
                    unsupported.insert((*source_ns, normalize(&tag.name).trim().to_owned()))
                }
            })
            .map(|(_, tag)| tag),
    );
    Ok(result)
}

/// 写事务中重算差异，批量只选默认项，手动确认可选超限项。
pub fn apply(
    tx: &Transaction<'_>,
    work: WorkId,
    reference: &WorkOnlineRef,
    raw_tags: &[String],
    dict: &Dictionary,
    defaults_only: bool,
) -> Result<(u64, suggestions::Accepted), DbError> {
    let rows = preview_with_limits(
        tx,
        work,
        &reference.provider,
        raw_tags,
        dict,
        Policy::Online(defaults_only),
    )?;
    if !defaults_only {
        // metadata_apply 只传用户勾选的原词。若预览后本地批次抢先提交，
        // 登记另一来源的实际确认；默认批量过滤、屏蔽和仅预览均不计入。
        for row in &rows {
            if !matches!(row.status, "existing" | "pending") {
                continue;
            }
            let Some(ns) = row.namespace else { continue };
            let key = suggestions::comparison_key(ns, &row.name);
            suggestions::protect_local(tx, work, ns.as_str(), &key)?;
            if row.status == "pending" {
                tx.execute(
                    "UPDATE tag_suggestions SET origin='online',source_provider=?4,online_alias=?5,updated_at=?6
                    WHERE work_id=?1 AND origin='local' AND state='pending' AND id IN
                    (SELECT target FROM local_changes WHERE batch IN (SELECT batch FROM local_items WHERE work=?1)
                     AND work=?1 AND ns=?2 AND norm=?3 AND kind='pending')",
                    params![work, ns, key, reference.provider, row.online_alias, reference.fetched_at],
                )?;
            }
        }
    }
    let items = rows
        .into_iter()
        .filter(|t| t.status == "new" && (!defaults_only || t.default_selected))
        .filter_map(|t| Some((t.namespace?, t.name, t.online_alias)))
        .collect();
    for tag in raw_tags {
        let (ns, raw) = tag.split_once(':').unwrap_or(("temp", tag));
        if !raw.trim().is_empty() {
            record(tx, ns.trim(), raw.trim(), true)?;
        }
    }
    upsert_work_ref(
        tx,
        work,
        &reference.provider,
        &reference.external_id,
        reference.extra_json.as_deref(),
        reference.fetched_at,
    )?;
    suggestions::add_online(tx, work, &reference.provider, items, reference.fetched_at)
}
