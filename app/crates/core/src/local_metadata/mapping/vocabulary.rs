//! 以来源和原词为键读取库内对照。词表只提供候选，不凭译名相同推导关联。
use super::*;
use crate::db::repo::{
    tag_aliases,
    tags::{self, Tag},
    TagId,
};
use online::{local::Resolver, Classifier, Target};
use rusqlite::{OptionalExtension, Transaction};
use std::sync::Arc;

#[derive(Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum State {
    Mapped,
    Blocked,
    Ambiguous,
    Known,
    Pending,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Term {
    raw_tag: String,
    namespace: Option<Ns>,
    name: String,
    status: State,
    work_count: i64,
    target: Option<Tag>,
    candidates: Vec<Tag>,
    translation: Option<String>,
    can_reset: bool,
    #[serde(skip)]
    history: Vec<History>,
    #[serde(skip)]
    rule: Option<Rule>,
    #[serde(skip)]
    reliable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Vocabulary {
    rows: Vec<Term>,
    revision: i64,
    cancellable_batch_ids: Vec<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    library_uid: String,
    tag_id: i64,
    old_name: String,
    old_namespace: Ns,
    namespace: Ns,
    name: String,
    token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    tag: Tag,
    conflict: Option<Tag>,
    raw_tags: Vec<String>,
    uncertain: Vec<String>,
    history_works: i64,
    cancellable_batch_ids: Vec<i64>,
    token: String,
}

// 历史条目必须同时满足版本仍属本作品、可用且证据有效。只凭旧批次不能推断当前关系。
#[derive(Clone, Serialize)]
struct History {
    raw: String,
    batch: i64,
    work: i64,
    edition: i64,
    ns: String,
    norm: String,
    observed: bool,
    valid: bool,
}

#[derive(Default)]
struct Entry {
    raw: String,
    history: Vec<History>,
    manual: bool,
    rule: Option<Rule>,
}

fn index(c: &Connection, classifier: &Classifier<'_>) -> Result<BTreeMap<Key, Entry>, DbError> {
    let mut entries = BTreeMap::<Key, Entry>::new();
    for ((ns, word), record) in &classifier.entries {
        let raw = format!("{ns}:{word}");
        let item = entries.entry(key(&raw)).or_default();
        item.raw = raw;
        item.manual |= record.manual.is_some();
    }
    load_history(c, &mut entries)?;
    for (k, rule) in load(c, None)? {
        let item = entries.entry(k).or_default();
        item.raw.clone_from(&rule.raw_tag);
        item.rule = Some(rule);
    }
    Ok(entries)
}

fn load_history(c: &Connection, entries: &mut BTreeMap<Key, Entry>) -> Result<(), DbError> {
    let mut stmt=c.prepare("SELECT e.raw,e.batch,e.work,e.edition,e.ns,e.norm,
      e.active=1 AND e.parser=1 AND e.revision<>'' AND d.status='ok' AND d.work_id=e.work AND r.enabled=1
      AND b.state NOT IN ('undone','partial_undo') AND NOT EXISTS(
        SELECT 1 FROM work_online_refs f WHERE f.work_id=e.work AND f.provider='eh'
        AND e.gallery IS NOT NULL AND f.external_id<>CAST(e.gallery AS TEXT))
      FROM local_evidence e JOIN local_batches b ON b.id=e.batch
      LEFT JOIN editions d ON d.id=e.edition LEFT JOIN roots r ON r.id=d.root_id
      WHERE b.uid=(SELECT uid FROM local_options WHERE singleton=1) AND e.active=1
        AND NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
      ORDER BY e.batch,e.work,e.edition,e.ns,e.norm")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        let item = entries.entry(key(&raw)).or_default();
        item.raw = raw;
        let mut ns: String = row.get(4)?;
        let mut norm: String = row.get(5)?;
        let observed = ns.is_empty();
        if observed {
            let (_, target): (String, Option<Key>) =
                serde_json::from_str(&norm).map_err(|_| DbError::MigrationHistory)?;
            (ns, norm) = target.unwrap_or_default();
        }
        item.history.push(History {
            raw: item.raw.clone(),
            batch: row.get(1)?,
            work: row.get(2)?,
            edition: row.get(3)?,
            ns,
            norm,
            observed,
            valid: row.get::<_, Option<bool>>(6)?.unwrap_or(false),
        });
    }
    Ok(())
}

// 每次检查或执行只读一次历史。只索引可验证的既有身份；使用时再核对证据和关系。
// 同一原词可有多条历史，不能按出现顺序或频率猜测目标。
#[derive(Default)]
pub(crate) struct HistoryIndex {
    entries: BTreeMap<Key, BTreeMap<TagId, Vec<History>>>,
    reading: Option<BTreeSet<Key>>,
}

#[path = "reading_history.rs"]
mod reading_history;

impl HistoryIndex {
    pub(crate) fn scoped(&self) -> bool {
        self.reading.is_some()
    }

    pub(crate) fn load(c: &Connection) -> Result<Self, DbError> {
        let mut entries = BTreeMap::new();
        load_history(c, &mut entries)?;
        let mut stmt = c.prepare_cached("SELECT id, namespace, name FROM tags")?;
        let rows = stmt.query([])?;
        Self::build(entries, rows)
    }

    fn build(entries: BTreeMap<Key, Entry>, mut rows: rusqlite::Rows<'_>) -> Result<Self, DbError> {
        let mut index = Self::default();
        let mut tags = BTreeMap::<Key, Vec<TagId>>::new();
        while let Some(row) = rows.next()? {
            tags.entry(label(row.get(1)?, &row.get::<_, String>(2)?))
                .or_default()
                .push(row.get(0)?);
        }
        for (k, e) in entries {
            for h in e
                .history
                .into_iter()
                .filter(|h| h.valid && !h.ns.is_empty())
            {
                if let Some(ids) = tags.get(&(h.ns.clone(), h.norm.clone())) {
                    for &id in ids {
                        index
                            .entries
                            .entry(k.clone())
                            .or_default()
                            .entry(id)
                            .or_default()
                            .push(h.clone());
                    }
                }
            }
        }
        Ok(index)
    }

    pub(crate) fn targets(&self, c: &Connection, k: &Key) -> Result<Vec<TagId>, DbError> {
        if let Some(terms) = &self.reading {
            return if terms.contains(k) {
                reading_history::lookup(c, k)
            } else {
                Ok(vec![])
            };
        }
        let Some(candidates) = self.entries.get(k) else {
            return Ok(Vec::new());
        };
        let mut ids = Vec::new();
        let mut stmt = c.prepare_cached(
            "SELECT t.namespace,t.name FROM local_evidence e
             JOIN local_batches b ON b.id=e.batch
             JOIN editions d ON d.id=e.edition JOIN roots r ON r.id=d.root_id
             JOIN tags t ON t.id=?6
             WHERE e.batch=?1 AND e.work=?2 AND e.edition=?3 AND e.ns=?4 AND e.norm=?5
              AND e.active=1 AND e.parser=1 AND e.revision<>'' AND d.status='ok' AND d.work_id=e.work AND r.enabled=1
              AND b.state NOT IN ('undone','partial_undo') AND e.raw=?7
              AND NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
              AND NOT EXISTS(SELECT 1 FROM work_online_refs f WHERE f.work_id=e.work
               AND f.provider='eh' AND e.gallery IS NOT NULL AND f.external_id<>CAST(e.gallery AS TEXT))
              AND (EXISTS(SELECT 1 FROM work_tags WHERE work_id=e.work AND tag_id=t.id)
                OR EXISTS(SELECT 1 FROM tag_suggestions WHERE work_id=e.work AND origin='local'
                 AND namespace=t.namespace AND name_norm=t.name_norm AND state='pending'))")?;
        for (&id, histories) in candidates {
            for h in histories {
                let (ns, norm) = h.stored_label();
                let current = stmt
                    .query_row(
                        params![h.batch, h.work, h.edition, ns, norm, id, h.raw],
                        |r| Ok(label(r.get(0)?, &r.get::<_, String>(1)?)),
                    )
                    .optional()?;
                if current.is_some_and(|(n, name)| n == h.ns && name == h.norm) {
                    ids.push(id);
                    break;
                }
            }
        }
        Ok(ids)
    }
}

impl History {
    fn stored_label(&self) -> Key {
        if self.observed {
            (
                String::new(),
                serde_json::json!([self.raw, [self.ns, self.norm]]).to_string(),
            )
        } else {
            (self.ns.clone(), self.norm.clone())
        }
    }
}

fn label(ns: Ns, name: &str) -> Key {
    (ns.as_str().into(), suggestions::comparison_key(ns, name))
}

fn catalog(
    c: &Connection,
    uid: &str,
    dict: &Dictionary,
    search: bool,
) -> Result<Vocabulary, DbError> {
    catalog_with(c, uid, dict, search, None)
}

impl Vocabulary {
    // 删除不能套用 search_names 的可靠性和可检索性过滤。屏蔽词仍可有目标，
    // 歧义词还可能保留多个真实候选。离开当前管理列表的旧原词也要按本库规则判定。
    pub(crate) fn references_tag(
        c: &Connection,
        dict: &Dictionary,
        id: TagId,
        extra: &BTreeSet<String>,
    ) -> Result<bool, DbError> {
        let uid: String =
            c.query_row("SELECT uid FROM local_options WHERE singleton=1", [], |r| {
                r.get(0)
            })?;
        let catalog = catalog_with(c, &uid, dict, false, Some(extra))?;
        Ok(catalog.rows.iter().any(|row| {
            row.target
                .iter()
                .chain(&row.candidates)
                .any(|tag| tag.id == id)
        }))
    }
}

fn catalog_with(
    c: &Connection,
    uid: &str,
    dict: &Dictionary,
    search: bool,
    extra: Option<&BTreeSet<String>>,
) -> Result<Vocabulary, DbError> {
    checked(c, uid)?;
    let aliases = tag_aliases::Aliases::load(c)?;
    let classifier = Classifier::load(c, dict)?;
    let mut entries = index(c, &classifier)?;
    if let Some(extra) = extra {
        for raw in extra {
            entries.entry(key(raw)).or_insert_with(|| Entry {
                raw: raw.clone(),
                ..Entry::default()
            });
        }
    }
    let terms = entries.values().map(|e| e.raw.clone()).collect::<Vec<_>>();
    let resolver = Resolver::load(c, &classifier, &aliases, &terms)?;
    let mut by_id = BTreeMap::new();
    let mut by_label = BTreeMap::<Key, Vec<TagId>>::new();
    let mut stmt=c.prepare_cached(if search || extra.is_some() {
        "SELECT id,namespace,name,0 FROM tags ORDER BY id"
    } else {
        "SELECT id,namespace,name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id) FROM tags t ORDER BY id"
    })?;
    for row in stmt.query_map([], tags::tag_from_row)? {
        let tag = row?;
        by_label
            .entry(label(tag.namespace, &tag.name))
            .or_default()
            .push(tag.id);
        by_id.insert(tag.id, tag);
    }
    let candidate = |n: Ns, name: String| {
        by_label
            .get(&label(n, &name))
            .and_then(|ids| {
                ids.iter()
                    .filter_map(|id| by_id.get(id))
                    .find(|t| normalize(&t.name).trim() == normalize(&name).trim())
            })
            .cloned()
            .unwrap_or(Tag {
                id: TagId(0),
                namespace: n,
                name,
                work_count: 0,
            })
    };
    let mut rows = Vec::with_capacity(entries.len());
    let mut relation = c.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM work_tags WHERE work_id=?1 AND tag_id=?2
          UNION ALL SELECT 1 FROM tag_suggestions WHERE work_id=?1 AND origin='local'
           AND namespace=?3 AND name_norm=?4 AND state='pending')",
    )?;
    for ((source, word), e) in entries {
        let raw = e.raw;
        let plain = raw.split_once(':').map_or(raw.as_str(), |(_, s)| s).trim();
        let mapped = e.manual || e.rule.as_ref().is_some_and(|r| r.name.is_some());
        let blocked = e.rule.as_ref().is_some_and(|r| r.action == Action::Block);
        let mut choices = BTreeMap::new();
        for (n, name) in resolver.alternatives(&raw) {
            choices.insert((n.as_str(), normalize(&name)), candidate(n, name));
        }
        let translation = dict
            .local_translation(&source, plain)
            .map(str::to_owned)
            .or_else(|| {
                let mut names = choices.values().filter(|t| normalize(&t.name) != word);
                let first = names.next()?;
                names.next().is_none().then(|| first.name.clone())
            });
        let mut linked = Vec::new();
        for h in e.history.iter().filter(|h| h.valid) {
            if let Some(ids) = by_label.get(&(h.ns.clone(), h.norm.clone())) {
                for id in ids {
                    let tag = &by_id[id];
                    choices.insert((tag.namespace.as_str(), normalize(&tag.name)), tag.clone());
                    if !linked.contains(id)
                        && relation.query_row(
                            params![h.work, id, tag.namespace, normalize(&tag.name).trim()],
                            |r| r.get::<_, bool>(0),
                        )?
                    {
                        linked.push(*id);
                    }
                }
            }
        }
        let (mut ns, mut name, mut target, mut status) = match resolver.unblocked(&raw, &linked)? {
            Ok(Target::Existing(id)) => {
                let t = by_id.get(&id).ok_or(DbError::NotFound)?;
                (
                    Some(t.namespace),
                    t.name.clone(),
                    Some(t.clone()),
                    State::Known,
                )
            }
            Ok(Target::New {
                namespace, name, ..
            }) => (Some(namespace), name, None, State::Known),
            Err((ns, name, reason)) => (
                ns,
                name,
                None,
                if reason == "ambiguous" {
                    State::Ambiguous
                } else {
                    State::Pending
                },
            ),
            Ok(Target::Skip(_)) => (None, plain.into(), None, State::Pending),
        };
        if let Some(t) = &target {
            choices.insert((t.namespace.as_str(), normalize(&t.name)), t.clone());
        }
        let mut reliable = mapped;
        if mapped {
            status = State::Mapped;
        } else if linked.len() > 1 || !linked.is_empty() && status == State::Ambiguous {
            target = None;
            status = State::Ambiguous;
            ns = online::namespace(&source, &word);
            name = plain.into();
        } else if let Some(id) = linked.first() {
            let t = &by_id[id];
            ns = Some(t.namespace);
            name = t.name.clone();
            target = Some(t.clone());
            status = State::Known;
            reliable = true;
        } else if target.is_some() && !e.history.is_empty() {
            target = None;
            status = State::Pending;
        }
        if blocked {
            status = State::Blocked;
        }
        let work_count = if search {
            0
        } else {
            e.history
                .iter()
                .filter(|h| h.valid)
                .map(|h| h.work)
                .collect::<BTreeSet<_>>()
                .len() as i64
        };
        rows.push(Term {
            raw_tag: raw,
            namespace: ns,
            name,
            status,
            work_count,
            target,
            candidates: if search {
                vec![]
            } else {
                choices.into_values().collect()
            },
            translation,
            can_reset: e.rule.as_ref().is_some_and(|r| r.action == Action::Map),
            history: if search { vec![] } else { e.history },
            rule: e.rule,
            reliable,
        });
    }
    Ok(Vocabulary {
        rows,
        revision: local_import::options_revision(c)?,
        cancellable_batch_ids: local_import::cancellable(c, uid)?,
    })
}

/// 搜索与对照表使用相同的有效历史、来源、目标和歧义判定，不写入全局别名。
pub(crate) fn search_names(
    c: &Connection,
    dict: &Dictionary,
) -> Result<Vec<(Tag, String, Option<String>)>, DbError> {
    let uid: String = c.query_row("SELECT uid FROM local_options WHERE singleton=1", [], |r| {
        r.get(0)
    })?;
    if !c.query_row(
        "SELECT EXISTS(SELECT 1 FROM local_evidence e
         WHERE NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
         UNION ALL SELECT 1 FROM online_tags
        UNION ALL SELECT 1 FROM settings WHERE key GLOB 'local.mapping.*')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(vec![]);
    }
    let rows = catalog(c, &uid, dict, true)?.rows;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            if !matches!(row.status, State::Known | State::Mapped)
                && !(row.status == State::Blocked && row.reliable)
            {
                return None;
            }
            Some((row.target?, row.raw_tag, row.translation))
        })
        .collect())
}

/// 只读返回当前库的对照表、规则修订及可能中止的批次。
pub fn vocabulary(db: &LibraryDb, uid: &str, dict: &Dictionary) -> Result<Vocabulary, DbError> {
    db.read(|c| catalog(&*c.unchecked_transaction()?, uid, dict, false))
}

const STALE: DbError = DbError::Conflict("标签、对应或任务已变化，请重新确认");

#[derive(Serialize)]
struct Repair {
    batch: i64,
    work: i64,
    kind: String,
    target: i64,
    ns: String,
    norm: String,
}

fn repairable(
    c: &Connection,
    h: &History,
    from: &Tag,
    to: &Tag,
) -> Result<Option<Repair>, DbError> {
    let keys = [
        (h.ns.clone(), h.norm.clone()),
        label(from.namespace, &from.name),
        label(to.namespace, &to.name),
    ];
    if crate::reading_tags::policy::protected(c, h.work, &keys, Some(to.id.0))? {
        return Ok(None);
    }
    let row = c
        .prepare_cached(
            "SELECT x.kind,x.target FROM local_changes x
      WHERE x.batch=?1 AND x.work=?2 AND x.ns=?3 AND x.norm=?4 AND x.protected=0
      AND NOT EXISTS (SELECT 1 FROM tag_vetoes WHERE work_id=x.work AND tag_id IN (?5,?6))
      AND NOT EXISTS (SELECT 1 FROM tag_suggestions WHERE work_id=x.work AND
        ((namespace=?7 AND name_norm=?8) OR (namespace=?9 AND name_norm=?10)))
      AND ((x.kind='pending' AND EXISTS (SELECT 1 FROM tag_suggestions s WHERE s.id=x.target AND
        s.work_id=x.work AND s.state='pending' AND s.origin='local' AND s.updated_at=x.stamp))
        OR (x.kind='auto' AND x.target NOT IN (?5,?6)
        AND NOT EXISTS(SELECT 1 FROM reading_choices WHERE work_id=x.work AND tag_id=x.target)
        AND EXISTS(SELECT 1 FROM work_tags w WHERE w.work_id=x.work AND
        w.tag_id=x.target AND w.source='rule' AND w.created_at=x.stamp)))",
        )?
        .query_row(
            params![
                h.batch,
                h.work,
                h.ns,
                h.norm,
                from.id,
                to.id,
                from.namespace,
                normalize(&from.name).trim(),
                to.namespace,
                normalize(&to.name).trim()
            ],
            |r| {
                Ok(Repair {
                    batch: h.batch,
                    work: h.work,
                    ns: h.ns.clone(),
                    norm: h.norm.clone(),
                    kind: r.get(0)?,
                    target: r.get(1)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn prepare(
    c: &Connection,
    args: &Change,
    dict: &Dictionary,
) -> Result<(Plan, Vec<Term>, Vec<Repair>), DbError> {
    checked(c, &args.library_uid)?;
    let tag = tags::get(c, TagId(args.tag_id))?;
    if tag.name != args.old_name || tag.namespace != args.old_namespace {
        return Err(STALE);
    }
    let name = &args.name;
    if name.len() > 256
        || normalize(name).trim().is_empty()
        || name.contains(char::is_control)
        || name.contains("://")
    {
        return Err(BAD);
    }
    let conflict = c
        .query_row(
            "SELECT id FROM tags WHERE namespace=?1 AND name_norm=?2 AND id<>?3",
            params![args.namespace, normalize(name).trim(), tag.id],
            |r| r.get(0),
        )
        .optional()?
        .map(|id| tags::get(c, id))
        .transpose()?;
    let dest = conflict.clone().unwrap_or_else(|| Tag {
        id: tag.id,
        namespace: args.namespace,
        name: name.clone(),
        work_count: 0,
    });
    tags::check_destination(c, &tag, &dest)?;
    // 全局别名只有一个所有者。不能因为旧名相同而覆盖另一个来源已保存的别名或忽略规则。
    let aliases = tag_aliases::Aliases::load(c)?;
    if let Some(existing) = aliases.get(&dest.name, false) {
        let Some((n, t)) = existing else {
            return Err(DbError::Conflict("这个名称已设为忽略，请先检查别名规则。"));
        };
        if n == dest.namespace
            && ![&tag, &dest]
                .iter()
                .any(|x| x.namespace == n && normalize(&x.name).trim() == normalize(t).trim())
        {
            return Err(DbError::Conflict(
                "这个名称已作为其他标签的别名，请先检查别名规则。",
            ));
        }
    }
    let catalog = catalog(c, &args.library_uid, dict, false)?;
    let mut plan = Plan {
        tag: tag.clone(),
        conflict,
        raw_tags: vec![],
        uncertain: vec![],
        cancellable_batch_ids: catalog.cancellable_batch_ids,
        history_works: 0,
        token: String::new(),
    };
    let mut terms = vec![];
    let mut repairs = BTreeMap::new();
    let mut owners = BTreeMap::<(i64, &str, &str), BTreeSet<Key>>::new();
    for row in &catalog.rows {
        for h in row.history.iter().filter(|h| h.valid) {
            owners
                .entry((h.work, &h.ns, &h.norm))
                .or_default()
                .insert(key(&row.raw_tag));
        }
    }
    let unique = owners
        .into_iter()
        .filter(|(_, v)| v.len() == 1)
        .map(|((w, n, k), _)| (w, n.to_owned(), k.to_owned()))
        .collect::<BTreeSet<_>>();
    let old = label(tag.namespace, &tag.name);
    for row in catalog.rows {
        let is_target = row.target.as_ref().is_some_and(|t| t.id == tag.id);
        let relevant = row.history.iter().any(|h| h.ns == old.0 && h.norm == old.1);
        if !is_target || !row.reliable {
            if relevant
                || is_target
                || row.candidates.iter().any(|t| t.id == tag.id) && row.status == State::Ambiguous
            {
                plan.uncertain.push(row.raw_tag);
            }
            continue;
        }
        let mut uncertain = false;
        for h in &row.history {
            if h.ns.is_empty() {
                continue;
            }
            if !h.valid {
                uncertain = true;
                continue;
            }
            if h.ns == old.0 && h.norm == old.1 {
                continue;
            }
            if !h.observed
                && row.status == State::Mapped
                && unique.contains(&(h.work, h.ns.clone(), h.norm.clone()))
            {
                if let Some(fix) = repairable(c, h, &tag, &dest)? {
                    repairs.insert((fix.work, fix.kind.clone(), fix.target), fix);
                    continue;
                }
            }
            uncertain = true;
        }
        if uncertain {
            plan.uncertain.push(row.raw_tag.clone());
        }
        plan.raw_tags.push(row.raw_tag.clone());
        terms.push(row);
    }
    // 同一作品先迁移已有自动关联，再判断是否还需要保留一条待选。
    let mut repairs = repairs.into_values().collect::<Vec<_>>();
    repairs.sort_by_key(|r| (r.work, r.kind == "pending", r.target));
    plan.history_works = repairs
        .iter()
        .map(|x| x.work)
        .collect::<BTreeSet<_>>()
        .len() as i64;
    let mut changes=c.prepare("SELECT work_id,tag_id,source,created_at FROM work_tags WHERE tag_id IN (?1,?2)
       UNION ALL SELECT work_id,tag_id,'veto',created_at FROM tag_vetoes WHERE tag_id IN (?1,?2)
       UNION ALL SELECT work_id,id,state,updated_at FROM tag_suggestions WHERE (namespace=?3 AND name_norm=?4) OR (namespace=?5 AND name_norm=?6)
       ORDER BY 1,2,3,4")?;
    let fingerprint = changes
        .query_map(
            params![
                tag.id,
                dest.id,
                tag.namespace,
                normalize(&tag.name).trim(),
                dest.namespace,
                normalize(&dest.name).trim()
            ],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let evidence = terms
        .iter()
        .map(|r| (&r.rule, &r.history))
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&(
        &args.library_uid,
        args.namespace,
        name,
        &plan,
        catalog.revision,
        tag_aliases::revision(c)?,
        crate::reading_tags::policy::revision(c)?,
        fingerprint,
        &repairs,
        evidence,
    ))
    .map_err(|_| BAD)?;
    plan.token = format!("{:032x}", twox_hash::xxhash3_128::Hasher::oneshot(&bytes));
    Ok((plan, terms, repairs))
}

// 同批同版本的规范键只能占用一次。其他原词沿用同义词证据，不将旧键遗留为独立目标。
fn migrate_evidence(tx: &Transaction<'_>, h: &History, new: &Key) -> Result<(), DbError> {
    // 同一事务内 rename_in 已把本次改名涉及的本作目标更新为 new。
    // 如果另一个同名标签复用了旧键，不能把已有手改证据转给它。
    let (old_ns, old_key) = h.stored_label();
    if tx
        .prepare_cached(
            "SELECT 1 FROM local_history_targets WHERE batch=?1 AND work=?2
         AND edition=?3 AND ns=?4 AND norm=?5 AND (target_ns<>?6 OR target_norm<>?7)",
        )?
        .exists(params![
            h.batch, h.work, h.edition, old_ns, old_key, new.0, new.1
        ])?
    {
        return Err(DbError::Conflict(
            "本作原词已对应另一个手改标签，请核对后再修改",
        ));
    }
    if h.ns == new.0 && h.norm == new.1 {
        return Ok(());
    }
    let duplicate: bool = tx
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM local_evidence
        WHERE batch=?1 AND work=?2 AND edition=?3 AND ns=?4 AND norm=?5)",
        )?
        .query_row(params![h.batch, h.work, h.edition, new.0, new.1], |r| {
            r.get(0)
        })?;
    let observed = h.observed || duplicate;
    let (new_ns, new_key) = if observed {
        (String::new(), serde_json::json!([h.raw, new]).to_string())
    } else {
        new.clone()
    };
    if old_ns == new_ns && old_key == new_key {
        return Ok(());
    }
    let changed = tx
        .prepare_cached(
            "UPDATE local_evidence SET ns=?1,norm=?2 WHERE batch=?3 AND work=?4
        AND edition=?5 AND ns=?6 AND norm=?7 AND active=1 AND raw=?8",
        )?
        .execute(params![
            new_ns, new_key, h.batch, h.work, h.edition, old_ns, old_key, h.raw
        ])?;
    if changed != 1 {
        return Err(STALE);
    }
    Ok(())
}

fn apply(
    tx: &Transaction<'_>,
    args: Change,
    dict: &Dictionary,
) -> Result<(Plan, Vec<WorkId>), DbError> {
    let (mut plan, terms, repairs) = prepare(tx, &args, dict)?;
    if args.token.as_ref() != Some(&plan.token) {
        return Err(STALE);
    }
    let old = label(plan.tag.namespace, &plan.tag.name);
    let (tag, mut works) = tags::rename_in(tx, plan.tag.id, args.namespace, &args.name)?;
    let new = label(tag.namespace, &tag.name);
    let now = now_ms();
    let mut moved = BTreeSet::new();
    for repair in repairs {
        let affected = if repair.kind == "pending" {
            // 只清理已经逐条验证且仍为本地待选的重复行，不覆盖人工拒绝、其他来源或先到的稳定 ID。
            let redundant: bool = tx
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM work_tags WHERE work_id=?1 AND tag_id=?2
                  UNION ALL SELECT 1 FROM tag_suggestions WHERE work_id=?1 AND namespace=?3
                  AND name_norm=?4 AND id<>?5 AND state='pending')",
                )?
                .query_row(
                    params![
                        repair.work,
                        tag.id,
                        tag.namespace,
                        normalize(&tag.name).trim(),
                        repair.target
                    ],
                    |r| r.get(0),
                )?;
            if redundant {
                tx.prepare_cached("DELETE FROM tag_suggestions WHERE id=?1 AND work_id=?2 AND origin='local' AND state='pending'")?
                    .execute(params![repair.target,repair.work])?
            } else {
                tx.prepare_cached(
                    "UPDATE tag_suggestions SET namespace=?2,name=?3,name_norm=?4,updated_at=?5
                  WHERE id=?1 AND work_id=?6 AND origin='local' AND state='pending'",
                )?
                .execute(params![
                    repair.target,
                    tag.namespace,
                    tag.name,
                    normalize(&tag.name).trim(),
                    now,
                    repair.work
                ])?
            }
        } else {
            tx.prepare_cached("INSERT INTO work_tags(work_id,tag_id,source,confidence,confirmed,created_at)
              SELECT work_id,?3,source,confidence,confirmed,created_at FROM work_tags WHERE work_id=?1 AND tag_id=?2
              ON CONFLICT(work_id,tag_id) DO NOTHING")?.execute(params![repair.work,repair.target,tag.id])?;
            tx.prepare_cached(
                "DELETE FROM work_tags WHERE work_id=?1 AND tag_id=?2 AND source='rule'",
            )?
            .execute(params![repair.work, repair.target])?
        };
        if affected != 1 {
            return Err(STALE);
        }
        works.push(WorkId(repair.work));
        moved.insert((repair.batch, repair.work, repair.ns, repair.norm));
    }
    works.sort_unstable();
    works.dedup();
    for term in terms {
        let k = key(&term.raw_tag);
        let hidden = term.status == State::Blocked && online::namespace(&k.0, &k.1).is_none();
        let rule = Rule {
            raw_tag: term.raw_tag,
            namespace: Some(tag.namespace),
            name: Some(tag.name.clone()),
            action: if hidden { Action::Block } else { Action::Map },
        };
        store(tx, k, rule, now)?;
        for h in term.history {
            if !h.valid
                || h.ns.is_empty()
                || ((h.ns != old.0 || h.norm != old.1)
                    && !moved.contains(&(h.batch, h.work, h.ns.clone(), h.norm.clone())))
            {
                continue;
            }
            migrate_evidence(tx, &h, &new)?;
        }
    }
    invalidate(tx, &args.library_uid)?;
    plan.tag = tags::get(tx, tag.id)?;
    Ok((plan, works))
}

/// 空凭据只读预检。持凭据写入前在同一写事务重新计算所有影响。
pub fn change(
    db: &LibraryDb,
    mut args: Change,
    dict: Arc<Dictionary>,
) -> Result<(Plan, Vec<WorkId>), DbError> {
    args.name = args.name.trim().to_owned();
    if args.token.is_none() {
        return db.read(|c| {
            Ok((
                prepare(&*c.unchecked_transaction()?, &args, &dict)?.0,
                vec![],
            ))
        });
    }
    db.write(move |tx| apply(tx, args, &dict))
}

impl Rule {
    // 安全删除须逐条检查持久记录，不能使用去重、覆盖过的展示结果。
    pub(crate) fn check_stored(storage: &str, value: &str) -> Result<Self, DbError> {
        let rule: Rule = serde_json::from_str(value).map_err(|_| BAD)?;
        let (source, word) = key(&rule.raw_tag);
        if storage_key(&source, &word) != storage
            || rule.action == Action::Clear
            || serde_json::to_value(&rule).map_err(|_| BAD)?
                != serde_json::from_str::<serde_json::Value>(value).map_err(|_| BAD)?
        {
            return Err(BAD);
        }
        // 屏蔽保留原先的人工对应，解除时仍然需要这个目标。
        let mut target = rule.clone();
        if target.action == Action::Block && target.name.is_some() {
            target.action = Action::Map;
        }
        validate(target)?;
        Ok(rule)
    }
}
