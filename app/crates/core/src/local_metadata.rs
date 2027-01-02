//! 作品附带元数据的只读检查及建议差异。

pub mod mapping;
mod parse;
mod read;
pub(crate) use read::{root_available, FileStamp};

use crate::{
    db::repo::{editions::EditionFormat, normalize, suggestions, tags::TagNamespace as Ns, WorkId},
    error::DbError,
    online::{self, Dictionary},
    pages::EditionSource,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use twox_hash::XxHash3_128;

const MAX_TAGS: usize = 512;
type Check<T> = Result<T, Issue>;

#[derive(Clone, Copy)]
enum Issue {
    Skipped(&'static str),
    Failed(&'static str),
    Conflict(&'static str),
}

/// 各分类在用户授权后的采纳方式。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Skip,
    #[default]
    Pending,
    Auto,
}

/// 附带文件独立于在线源，默认不扫描压缩包且不自动确认。
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rules {
    pub archives: bool,
    pub author: Mode,
    pub circle: Mode,
    pub ip: Mode,
    pub character: Mode,
    pub language: Mode,
    pub content: Mode,
    pub attribute: Mode,
}

/// 单个版本的最小必要信息。不保留路径、链接或原始文件。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub edition_id: i64,
    pub revision: String,
    pub source: String,
    pub gallery_id: Option<i64>,
    pub status: String,
    pub reason: String,
    pub raw_tags: Vec<String>,
}

/// 文件读取阶段的结果。仅在当前库内使用，不接受客户端提供的值。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub schema_version: u32,
    pub root_id: Option<i64>,
    pub identity: String,
    pub work_id: i64,
    pub editions: Vec<Evidence>,
}

/// 作品上的规范化条目和提供证据的版本。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub namespace: String,
    pub name: String,
    pub key: String,
    pub raw_tag: String,
    pub action: String,
    pub reason: String,
    pub edition_ids: Vec<i64>,
}

/// 与当前本地状态比对后的只读预览。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub work_id: i64,
    pub editions: Vec<Evidence>,
    pub tags: Vec<Diff>,
}

#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Version {
    pub(crate) id: i64,
    pub(crate) root_id: i64,
    pub(crate) serial: u32,
    pub(crate) source: EditionSource,
    pub(crate) pages: i64,
    pub(crate) active: bool,
}

impl Version {
    pub(crate) fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            root_id: row.get(1)?,
            serial: row.get(2)?,
            source: EditionSource {
                volume_id: row.get(3)?,
                root_rel_path: row.get(4)?,
                edition_rel_path: row.get(5)?,
                format: row.get(6)?,
            },
            pages: row.get(7)?,
            active: row.get(8)?,
        })
    }
}

fn snapshot(conn: &Connection, work: WorkId) -> Result<(Vec<Version>, String), DbError> {
    let mut query = conn.prepare_cached(
        "SELECT e.id,e.root_id,v.serial,r.volume_id,r.rel_path,e.rel_path,e.format,e.page_count,
            r.enabled AND e.status='ok',e.size_bytes,e.mtime_ns
         FROM editions e JOIN roots r ON r.id=e.root_id JOIN volumes v ON v.id=r.volume_id
         WHERE e.work_id=? ORDER BY e.id",
    )?;
    let mut rows = query.query([work])?;
    let mut hash = XxHash3_128::new();
    let mut versions = Vec::new();
    while let Some(row) = rows.next()? {
        // 比对所有归属字段，不向预览和日志传递路径。
        for i in 0..11 {
            match row.get_ref(i)? {
                rusqlite::types::ValueRef::Integer(n) => hash.write(&n.to_le_bytes()),
                rusqlite::types::ValueRef::Text(s) => {
                    hash.write(&(s.len() as u64).to_le_bytes());
                    hash.write(s);
                }
                _ => return Err(DbError::InvalidArgument("版本字段无效")),
            }
        }
        versions.push(Version::from_row(row)?);
    }
    Ok((versions, format!("{:032x}", hash.finish_128())))
}

/// 只读检查作品的所有已启用版本，路径按当前卷挂载点重新解析。
pub fn inspect(conn: &Connection, work: WorkId, rules: &Rules) -> Result<Inspection, DbError> {
    inspect_scope(conn, work, rules, None)
}

/// 指定根时不读取其他根，出现跨根归属时保留冲突供复核。
pub fn inspect_scope(
    conn: &Connection,
    work: WorkId,
    rules: &Rules,
    root: Option<i64>,
) -> Result<Inspection, DbError> {
    inspect_selected(
        conn,
        work,
        rules,
        root,
        |_| true,
        |serial| benzi_platform::find_mount_by_serial(serial).ok().flatten(),
    )
}

/// 使用调用方提供的在线卷映射，便于复用卷监视器或隔离测试。
pub fn inspect_with_mount(
    conn: &Connection,
    work: WorkId,
    rules: &Rules,
    mount_for: impl Fn(u32) -> Option<PathBuf>,
) -> Result<Inspection, DbError> {
    inspect_selected(conn, work, rules, None, |_| true, mount_for)
}

/// 仅打开范围内版本。范围外的有效版本仍使作品归属存疑。
pub(crate) fn inspect_selected(
    conn: &Connection,
    work: WorkId,
    rules: &Rules,
    root: Option<i64>,
    contains: impl Fn(&str) -> bool,
    mount_for: impl FnMut(u32) -> Option<PathBuf>,
) -> Result<Inspection, DbError> {
    inspect_files(conn, work, rules, root, contains, mount_for, None)
}

// 读取原文件的即时状态仅用于阅读面板，旧批次的附带文件修订保持不变。
pub(crate) fn inspect_files(
    conn: &Connection,
    work: WorkId,
    rules: &Rules,
    root: Option<i64>,
    contains: impl Fn(&str) -> bool,
    mut mount_for: impl FnMut(u32) -> Option<PathBuf>,
    mut originals: Option<&mut BTreeMap<i64, String>>,
) -> Result<Inspection, DbError> {
    let (versions, identity) = snapshot(conn, work)?;
    let mut editions = Vec::new();
    let mut mounts = BTreeMap::new();
    let mut total = 0;
    let excluded = |version: &Version| {
        root.is_some_and(|id| id != version.root_id) || !contains(&version.source.edition_rel_path)
    };
    let cross_root = versions.iter().any(|v| v.active && excluded(v));
    for version in versions.iter().filter(|v| !excluded(v)) {
        let mut evidence = inspect_version(
            version,
            rules,
            || {
                mounts
                    .entry(version.serial)
                    .or_insert_with(|| mount_for(version.serial))
                    .clone()
            },
            originals.as_deref_mut(),
            None,
        );
        total += evidence.raw_tags.len();
        if total > 4096 {
            evidence.raw_tags.clear();
            evidence.status = "conflict".into();
            evidence.reason = "work_limit".into();
        }
        editions.push(evidence);
    }
    if cross_root
        || conflict(
            editions
                .iter()
                .map(|e| (e.status.as_str(), e.gallery_id, e.raw_tags.as_slice())),
        )
    {
        mark_conflict(
            &mut editions,
            if cross_root {
                "outside_scope"
            } else {
                "edition_conflict"
            },
        );
    }
    Ok(Inspection {
        schema_version: 1,
        root_id: root,
        identity,
        work_id: work.0,
        editions,
    })
}

// 索引与预览共用受限读取、文件归属和多版本冲突判断。检索调用者在读事务之外执行文件 I/O。
pub(crate) fn inspect_version(
    version: &Version,
    rules: &Rules,
    mount: impl FnOnce() -> Option<PathBuf>,
    originals: Option<&mut BTreeMap<i64, String>>,
    observed: Option<&mut FileStamp>,
) -> Evidence {
    let mut evidence = Evidence {
        edition_id: version.id,
        revision: String::new(),
        source: String::new(),
        gallery_id: None,
        status: "ok".into(),
        reason: String::new(),
        raw_tags: Vec::new(),
    };
    let result = if !version.active {
        Err(Issue::Skipped("inactive"))
    } else if !rules.archives && version.source.format != EditionFormat::Folder {
        Err(Issue::Skipped("archives_disabled"))
    } else {
        read::check(version, mount(), &mut evidence, originals, observed)
    };
    if let Err(issue) = result {
        let (status, reason) = match issue {
            Issue::Failed(reason) => ("failed", reason),
            Issue::Skipped(reason) => ("skipped", reason),
            Issue::Conflict(reason) => ("conflict", reason),
        };
        evidence.status = status.into();
        evidence.reason = reason.into();
    }
    evidence
}

pub(crate) fn conflict<'a, T: PartialEq + 'a>(
    editions: impl IntoIterator<Item = (&'a str, Option<i64>, &'a [T])>,
) -> bool {
    let mut first = None;
    let mut gallery = None;
    let mut total = 0;
    for (status, id, words) in editions {
        total += words.len();
        if total > 4096 || status == "conflict" {
            return true;
        }
        if status != "ok" {
            continue;
        }
        if id.is_some_and(|id| gallery.replace(id).is_some_and(|old| old != id))
            || first.replace(words).is_some_and(|old| old != words)
        {
            return true;
        }
    }
    false
}

fn mark_conflict(editions: &mut [Evidence], reason: &str) {
    for item in editions.iter_mut().filter(|e| e.status == "ok") {
        item.status = "conflict".into();
        item.reason = reason.into();
    }
}

impl Rules {
    pub(crate) fn mode(&self, namespace: Ns) -> Mode {
        match namespace {
            Ns::Author => self.author,
            Ns::Circle => self.circle,
            Ns::Ip => self.ip,
            Ns::Character => self.character,
            Ns::Language => self.language,
            Ns::Content => self.content,
            Ns::Attribute => self.attribute,
            _ => Mode::Skip,
        }
    }
}

/// 不做文件 I/O。按当前归属、别名、屏蔽、否决及上限重算差异，供预览与提交前复核。
pub fn preview(
    conn: &Connection,
    inspection: &Inspection,
    rules: &Rules,
    dict: &Dictionary,
) -> Result<Preview, DbError> {
    preview_with_history(
        conn,
        inspection,
        rules,
        dict,
        &mapping::HistoryIndex::load(conn)?,
        false,
    )
}

pub(crate) fn preview_with_history(
    conn: &Connection,
    inspection: &Inspection,
    rules: &Rules,
    dict: &Dictionary,
    history: &mapping::HistoryIndex,
    scan: bool,
) -> Result<Preview, DbError> {
    let work = WorkId(inspection.work_id);
    if inspection.schema_version != 1 || snapshot(conn, work)?.1 != inspection.identity {
        return Err(DbError::Conflict("版本归属已变化"));
    }
    let mut editions = inspection.editions.clone();
    if let Some(id) = editions.iter().find_map(|e| e.gallery_id) {
        let other:bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM work_online_refs WHERE work_id=? AND provider='eh' AND external_id<>?)",
            rusqlite::params![work,id.to_string()],|row| row.get(0))?;
        if other {
            mark_conflict(&mut editions, "gallery_conflict");
        }
    }
    let mut sources = BTreeMap::<String, Vec<i64>>::new();
    let mut conflict = false;
    for e in &editions {
        conflict |= e.status == "conflict";
        if matches!(e.status.as_str(), "ok" | "conflict") {
            for raw in &e.raw_tags {
                sources.entry(raw.clone()).or_default().push(e.edition_id);
            }
        }
    }
    let mut tags = Vec::new();
    let known = sources.keys().cloned().collect::<Vec<_>>();
    if !known.is_empty() {
        // 已采纳项也占用限额，避免多次扫描把超限条目分批写进去。
        for item in online::preview_with_limits(
            conn,
            work,
            "local",
            &known,
            dict,
            online::Policy::Local(history),
        )? {
            if item.status == "skipped" {
                tags.push(Diff {
                    namespace: item.namespace.map_or("", Ns::as_str).into(),
                    key: item
                        .namespace
                        .map_or_else(String::new, |n| suggestions::comparison_key(n, &item.name)),
                    name: item.name,
                    edition_ids: sources.remove(&item.raw_tag).unwrap_or_default(),
                    raw_tag: item.raw_tag,
                    action: if item.reason == "blocked" {
                        "blocked"
                    } else {
                        "skipped"
                    }
                    .into(),
                    reason: item.reason.into(),
                });
                continue;
            }
            let Some(ns) = item.namespace else { continue };
            let (action, reason) = match item.status {
                "existing" => ("existing", "already_present"),
                "rejected" => ("blocked", "rejected"),
                "pending" => ("suggested", "already_pending"),
                _ if conflict => ("conflict", "check_evidence"),
                _ if !item.default_selected => ("skipped", "tag_limit"),
                _ => match rules.mode(ns) {
                    Mode::Auto => ("auto", ""),
                    Mode::Pending => ("pending", ""),
                    Mode::Skip => ("skipped", "category_disabled"),
                },
            };
            tags.push(Diff {
                namespace: ns.as_str().into(),
                key: suggestions::comparison_key(ns, &item.name),
                name: item.name,
                edition_ids: sources.remove(&item.raw_tag).unwrap_or_default(),
                raw_tag: item.raw_tag,
                action: action.into(),
                reason: reason.into(),
            });
        }
    }
    preserve_previous_keys(conn, work, &mut tags, scan)?;
    let previous = previous_keys(conn, work)?;
    for d in &mut tags {
        if matches!(d.action.as_str(), "existing" | "blocked") {
            continue;
        }
        let raw = mapping::key(&d.raw_tag);
        let mut keys = previous.get(&raw).cloned().unwrap_or_default();
        keys.push(raw);
        keys.push((d.namespace.clone(), d.key.clone()));
        if crate::reading_tags::policy::protected(conn, work.0, &keys, None)? {
            d.action = "blocked".into();
            d.reason = "blocked".into();
        }
    }
    Ok(Preview {
        work_id: work.0,
        editions,
        tags,
    })
}

// 译名只参与显示和首次映射。已建关系、待选与否决继续使用旧的规范键，
// 原词大小写或词表变化不能绕过人工决定。改名、合并后不能证明的项留待复核。
fn preserve_previous_keys(
    conn: &Connection,
    work: WorkId,
    tags: &mut [Diff],
    scan: bool,
) -> Result<(), DbError> {
    if !tags
        .iter()
        .any(|t| matches!(t.action.as_str(), "auto" | "pending"))
    {
        return Ok(());
    }
    let prior = load_prior(conn, work)?;
    let has_archive = prior.values().flatten().any(|old| old.archived);
    if prior.is_empty() {
        return Ok(());
    }
    let mut states = BTreeMap::new();
    let mut query=conn.prepare_cached(
        "SELECT namespace,name,'existing' FROM work_tags JOIN tags ON tags.id=tag_id WHERE work_id=?1
         UNION ALL SELECT namespace,name,CASE WHEN state='pending' THEN 'suggested' ELSE 'blocked' END
         FROM tag_suggestions WHERE work_id=?1
         UNION ALL SELECT namespace,name,'blocked' FROM tag_vetoes JOIN tags ON tags.id=tag_id WHERE work_id=?1")?;
    let mut rows = query.query([work])?;
    while let Some(row) = rows.next()? {
        let ns: Ns = row.get(0)?;
        let name: String = row.get(1)?;
        states.insert(
            (ns.as_str(), suggestions::comparison_key(ns, &name)),
            (name, row.get::<_, String>(2)?),
        );
    }
    // 拆分后证据跟随版本，作品标签可能只留在另一侧。仅主动导入可按本库
    // 明确指定的原词对照重新建立关联，普通扫描和译名变化仍需复核。
    let overrides = if scan || !has_archive {
        BTreeMap::new()
    } else {
        let terms = tags.iter().map(|d| d.raw_tag.clone()).collect::<Vec<_>>();
        mapping::load(conn, Some(&terms))?
    };
    for d in tags
        .iter_mut()
        .filter(|t| matches!(t.action.as_str(), "auto" | "pending"))
    {
        let raw = mapping::key(&d.raw_tag);
        let Some(keys) = prior.get(&raw) else {
            continue;
        };
        let current = keys.iter().rfind(|old| !old.archived);
        let previous = current
            .or_else(|| keys.last())
            .ok_or(DbError::MigrationHistory)?;
        // 撤销批次不撤销人工结果。改名由迁移和改名事务逐作核实，不拿全库旧名推断。
        let mut held = keys
            .iter()
            .map(|old| &old.key)
            .filter(|key| states.contains_key(*key));
        let found = held.next();
        // 旧版本可能只留下同作的变更编号。编号存在而原名已失配时，
        // 不凭可能复用的 ID 补造来源关系，也不允许自动再加一份。
        if found.is_some_and(|key| held.any(|other| other != key))
            || (found.is_none() && keys.iter().any(|old| old.live_change))
        {
            d.action = "conflict".into();
            d.reason = "mapping_changed".into();
            continue;
        }
        if found.is_none()
            && current.is_none()
            && overrides
                .get(&raw)
                .is_some_and(|r| r.action == mapping::Action::Map)
        {
            continue;
        }
        let target = found.unwrap_or(&previous.key);
        if target.0 == d.namespace && target.1 == d.key {
            continue;
        }
        if let Some((name, action)) = states.get(target) {
            d.name.clone_from(name);
            d.key.clone_from(&target.1);
            d.namespace = target.0.into();
            d.action.clone_from(action);
            d.reason = "previous_mapping".into();
        } else if previous.active != -1 {
            // 撤销后允许显式重新导入。普通扫描另按原词及文件修订阻止重放。
            d.action = "conflict".into();
            d.reason = "mapping_changed".into();
        }
    }
    Ok(())
}

struct Previous {
    key: (&'static str, String),
    active: i64,
    archived: bool,
    live_change: bool,
}

type Prior = BTreeMap<mapping::Key, Vec<Previous>>;
fn load_prior(conn: &Connection, work: WorkId) -> Result<Prior, DbError> {
    let mut prior = BTreeMap::new();
    let mut history = conn.prepare_cached(
        "SELECT e.raw,e.ns,e.norm,e.active,h.batch IS NOT NULL,t.target_ns,t.target_norm,
           CASE x.kind WHEN 'auto' THEN
             EXISTS(SELECT 1 FROM work_tags WHERE work_id=e.work AND tag_id=x.target)
             OR EXISTS(SELECT 1 FROM tag_vetoes WHERE work_id=e.work AND tag_id=x.target)
           WHEN 'pending' THEN EXISTS(
             SELECT 1 FROM tag_suggestions WHERE work_id=e.work AND id=x.target)
           ELSE 0 END
         FROM local_evidence e LEFT JOIN local_history h ON h.batch=e.batch
         LEFT JOIN local_history_targets t ON t.batch=e.batch AND t.work=e.work
           AND t.edition=e.edition AND t.ns=e.ns AND t.norm=e.norm
         LEFT JOIN local_changes x ON t.batch IS NULL AND x.batch=e.batch
           AND x.work=e.work AND x.ns=e.ns AND x.norm=e.norm
         WHERE e.work=?1 ORDER BY e.batch",
    )?;
    let mut rows = history.query([work])?;
    while let Some(row) = rows.next()? {
        let raw = mapping::key(&row.get::<_, String>(0)?);
        let mut ns: String = row.get(1)?;
        let mut norm: String = row.get(2)?;
        if ns.is_empty() {
            // 同义词保留实际目标，单纯观察的未知词没有旧关联。
            let (_, target): (String, Option<mapping::Key>) =
                serde_json::from_str(&norm).map_err(|_| DbError::MigrationHistory)?;
            let Some(label) = target else {
                continue;
            };
            (ns, norm) = label;
        }
        let original = Ns::parse(&ns).ok_or(DbError::MigrationHistory)?;
        // 已按作品和版本核实的目标优先。之后别作可以再次使用同分类旧名。
        let target = row.get::<_, Option<Ns>>(5)?;
        let old = Previous {
            key: match target {
                Some(ns) => (ns.as_str(), row.get(6)?),
                None => (original.as_str(), norm),
            },
            active: row.get(3)?,
            archived: row.get(4)?,
            live_change: row.get(7)?,
        };
        prior.entry(raw).or_insert_with(Vec::new).push(old);
    }
    Ok(prior)
}

/// 包括已归档和改名后的原词目标，供阅读检查逐条复核否决。
pub(crate) fn previous_keys(
    conn: &Connection,
    work: WorkId,
) -> Result<BTreeMap<mapping::Key, Vec<mapping::Key>>, DbError> {
    Ok(load_prior(conn, work)?
        .into_iter()
        .map(|(raw, entries)| {
            (
                raw,
                entries
                    .into_iter()
                    .map(|old| (old.key.0.into(), old.key.1))
                    .collect(),
            )
        })
        .collect())
}
