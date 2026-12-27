//! 作品附带元数据的只读检查及建议差异。

pub mod mapping;
mod parse;
mod read;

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

struct Version {
    id: i64,
    root_id: i64,
    serial: u32,
    source: EditionSource,
    pages: i64,
    active: bool,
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
        versions.push(Version {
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
        });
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
    mut mount_for: impl FnMut(u32) -> Option<PathBuf>,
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
            let mount = mounts
                .entry(version.serial)
                .or_insert_with(|| mount_for(version.serial));
            read::check(version, mount.clone(), &mut evidence)
        };
        total += evidence.raw_tags.len();
        if total > 4096 {
            evidence.raw_tags.clear();
            evidence.status = "conflict".into();
            evidence.reason = "work_limit".into();
        } else if let Err(issue) = result {
            let (status, reason) = match issue {
                Issue::Failed(reason) => ("failed", reason),
                Issue::Skipped(reason) => ("skipped", reason),
                Issue::Conflict(reason) => ("conflict", reason),
            };
            evidence.status = status.into();
            evidence.reason = reason.into();
        }
        editions.push(evidence);
    }
    let mut first = None;
    let mut ids = BTreeSet::new();
    let mut conflict = cross_root;
    for evidence in &editions {
        conflict |= evidence.status == "conflict";
        if evidence.status != "ok" {
            continue;
        }
        ids.extend(evidence.gallery_id);
        conflict |= first
            .replace(&evidence.raw_tags)
            .is_some_and(|old| old != &evidence.raw_tags);
    }
    if ids.len() > 1 || conflict {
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
    )
}

pub(crate) fn preview_with_history(
    conn: &Connection,
    inspection: &Inspection,
    rules: &Rules,
    dict: &Dictionary,
    history: &mapping::HistoryIndex,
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
    preserve_previous_keys(conn, work, &mut tags)?;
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
) -> Result<(), DbError> {
    if !tags
        .iter()
        .any(|t| matches!(t.action.as_str(), "auto" | "pending"))
    {
        return Ok(());
    }
    let mut prior = BTreeMap::new();
    let mut history = conn.prepare_cached(
        "SELECT raw,ns,norm,active FROM local_evidence WHERE work=?1 ORDER BY batch",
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
        prior.insert(
            raw,
            (
                Ns::parse(&ns).ok_or(DbError::MigrationHistory)?,
                norm,
                row.get::<_, i64>(3)?,
            ),
        );
    }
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
    for d in tags
        .iter_mut()
        .filter(|t| matches!(t.action.as_str(), "auto" | "pending"))
    {
        let Some((ns, key, active)) = prior.get(&mapping::key(&d.raw_tag)) else {
            continue;
        };
        if ns.as_str() == d.namespace && key == &d.key {
            continue;
        }
        if let Some((name, action)) = states.get(&(ns.as_str(), key.clone())) {
            d.name.clone_from(name);
            d.key.clone_from(key);
            d.namespace = ns.as_str().into();
            d.action.clone_from(action);
            d.reason = "previous_mapping".into();
        } else if *active != -1 {
            // 撤销后允许显式重新导入。普通扫描另按原词及文件修订阻止重放。
            d.action = "conflict".into();
            d.reason = "mapping_changed".into();
        }
    }
    Ok(())
}
