//! 只把命中的作品编号交给筛选 SQL，不保存笔记、搜索历史或新的标签关系。
use super::{
    budget::{Budget, Prepared},
    sources::{Parsed, Plan},
};
use crate::{
    db::repo::{tag_aliases::Aliases, tags::TagNamespace as Ns, WorkId},
    error::DbError,
    local_metadata::{self, mapping, Mode, Rules},
    online::{self, local::Resolver, Classifier, Dictionary, Target},
    query::search_fold,
    reading_tags::policy::{self, PendingProtection},
};
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet};

// 按批解析对照，限制临时字串和 SQL 参数大小，不以全库容量截断可搜索结果。
const TERM_BATCH: usize = 2048;

pub(crate) fn note_hits(
    c: &Connection,
    words: &[(String, &str, bool)],
) -> Result<Vec<Vec<i64>>, DbError> {
    let mut hits = vec![Vec::new(); words.len()];
    let mut stmt =
        c.prepare_cached("SELECT id, notes FROM works WHERE notes IS NOT NULL AND notes<>''")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let folded = search_fold(&row.get::<_, String>(1)?);
        for ((word, scope, _), list) in words.iter().zip(&mut hits) {
            if *scope == "any" && folded.contains(word) {
                list.push(row.get(0)?);
            }
        }
    }
    Ok(hits)
}

#[derive(PartialEq, Eq)]
struct Term {
    raw: String,
    label: String,
    tag: Option<i64>,
    // 只有明确分类、目标且尚无 ID 时才保存未折叠的组查找键。
    uncreated: Option<(Ns, String)>,
    works: Vec<i64>,
}

#[derive(Default, PartialEq, Eq)]
pub(crate) struct Fields(Vec<Term>);

impl Fields {
    pub(super) fn heap_bytes(&self) -> usize {
        self.0.iter().fold(
            self.0
                .capacity()
                .saturating_mul(std::mem::size_of::<Term>()),
            |n, t| {
                n.saturating_add(t.raw.capacity())
                    .saturating_add(t.label.capacity())
                    .saturating_add(
                        t.uncreated
                            .as_ref()
                            .map_or(0, |(_, s)| s.capacity().saturating_add(16)),
                    )
                    .saturating_add(
                        t.works
                            .capacity()
                            .saturating_mul(std::mem::size_of::<i64>()),
                    )
                    .saturating_add(48)
            },
        )
    }

    pub(in crate::query) fn extend(
        &self,
        needle: &str,
        expand: bool,
        ids: &[i64],
        hits: &mut Vec<i64>,
        matches_group: impl Fn(Ns, &str) -> bool,
    ) {
        let mut next_compaction = 65536;
        for term in &self.0 {
            let literal = term
                .raw
                .split_once(':')
                .map_or(term.raw.as_str(), |(_, v)| v);
            if literal.contains(needle)
                || term.raw == needle
                || expand
                    && (term.label.contains(needle)
                        || term.tag.is_some_and(|id| ids.binary_search(&id).is_ok())
                        || term
                            .uncreated
                            .as_ref()
                            .is_some_and(|(ns, name)| matches_group(*ns, name)))
            {
                hits.extend(&term.works);
                if hits.len() >= next_compaction {
                    hits.sort_unstable();
                    hits.dedup();
                    next_compaction = (hits.len() * 2).max(65536);
                }
            }
        }
        hits.sort_unstable();
        hits.dedup();
    }

    pub(super) fn build(
        c: &Connection,
        plan: &Plan,
        files: &[Option<Parsed>],
        dict: &Dictionary,
        mut budget: Budget,
        stopping: &impl Fn() -> bool,
    ) -> Result<Self, DbError> {
        let Some(rules) = &plan.rules else {
            return Ok(Self::default());
        };
        let mut raw_works: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
        let mut check=c.prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM work_online_refs WHERE work_id=?1 AND provider='eh' AND external_id<>?2)")?;
        let mut offset = 0;
        // 同作多版本只取一份相符证据。编号、页数、内容冲突的整作都不加入检索。
        for group in plan.files.chunk_by(|a, b| a.work == b.work) {
            if stopping() {
                return Err(DbError::Closed);
            }
            let work = group[0].work;
            let mut evidence = files[offset..offset + group.len()].iter().flatten();
            offset += group.len();
            if local_metadata::conflict(
                evidence
                    .clone()
                    .map(|p| (p.status, p.gallery, p.raw.as_ref())),
            ) {
                continue;
            }
            if let Some(id) = evidence.clone().find_map(|e| e.gallery) {
                if check.query_row((work, id.to_string()), |r| r.get::<_, bool>(0))? {
                    continue;
                }
            }
            if let Some(e) = evidence.find(|e| e.status == "ok") {
                for raw in &e.raw {
                    // 原词借用文件证据，另算树节点、初始向量及每条作品关联可能的扩容空间。
                    use std::collections::btree_map::Entry;
                    budget.charge(2 * std::mem::size_of::<i64>())?;
                    match raw_works.entry(raw) {
                        Entry::Vacant(entry) => {
                            budget.charge(128)?;
                            entry.insert(vec![work]);
                        }
                        Entry::Occupied(mut entry) => entry.get_mut().push(work),
                    }
                }
            }
        }
        if raw_works.is_empty() {
            return Ok(Self::default());
        }
        let (aliases, prepared) = budget.reserve_mappings(c, stopping)?;
        let classifier = Classifier::load(c, dict)?;
        let history = mapping::HistoryIndex::load(c)?;
        let protection = Protection::load(c, &aliases, prepared, &mut budget, stopping)?;
        let mut target = c.prepare_cached("SELECT namespace,name FROM tags WHERE id=?1")?;
        let mut fields = Vec::new();
        let mut remaining = raw_works.into_iter();
        while remaining.len() > 0 {
            let batch = remaining.by_ref().take(TERM_BATCH).collect::<Vec<_>>();
            let terms = batch
                .iter()
                .map(|(s, _)| (*s).to_owned())
                .collect::<Vec<_>>();
            let resolver = Resolver::load(c, &classifier, &aliases, &terms)?;
            for (raw, mut works) in batch {
                if stopping() {
                    return Err(DbError::Closed);
                }
                let key = mapping::key(raw);
                let source = online::namespace(&key.0, &key.1);
                if source.is_some_and(|n| rules.mode(n) == Mode::Skip) {
                    continue;
                }
                let (ns, label, tag) = match resolver.resolve(raw, &history)? {
                    Ok(Target::Existing(id)) => {
                        let (ns, name) = target.query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                        (Some(ns), name, Some(id.0))
                    }
                    Ok(Target::New {
                        namespace, name, ..
                    }) => (Some(namespace), name, None),
                    Ok(Target::Skip(_)) | Err((_, _, "blocked")) => continue,
                    // 原词未确定时不替用户决定分类或显示名，更不能借此绕过已关闭分类。
                    Err((n, _, _)) => (n.or(source), String::new(), None),
                };
                if !allowed(ns, rules) {
                    continue;
                }
                let mut keys = vec![key.clone()];
                if let Some(n) = source.filter(|n| Some(*n) != ns) {
                    keys.extend(policy::name_keys(&aliases, n, &key.1));
                }
                if let Some(n) = ns {
                    if !label.is_empty() {
                        keys.extend(policy::name_keys(&aliases, n, &label));
                    }
                    keys.extend(policy::name_keys(&aliases, n, &key.1));
                }
                works.retain(|&work| {
                    !protection.hides(work, &keys, ns, &label, &key.1)
                        && !source.filter(|n| Some(*n) != ns).is_some_and(|n| {
                            protection.pending.hides(&aliases, work, n, &key.1, None)
                        })
                });
                if !works.is_empty() {
                    // works 已在构造关联时计入，移动到结果无需复制。折叠后长度可能增大。
                    let raw = search_fold(raw);
                    let folded = search_fold(&label);
                    let uncreated = ns
                        .filter(|_| tag.is_none() && !label.is_empty())
                        .map(|n| (n, label));
                    budget.charge(2 * std::mem::size_of::<Term>() + 48)?;
                    budget.charge(raw.capacity())?;
                    budget.charge(folded.capacity())?;
                    if let Some((_, name)) = &uncreated {
                        budget.charge(name.capacity().saturating_add(16))?;
                    }
                    fields.push(Term {
                        raw,
                        label: folded,
                        tag,
                        uncreated,
                        works,
                    });
                }
            }
        }
        Ok(Self(fields))
    }
}

fn allowed(ns: Option<Ns>, rules: &Rules) -> bool {
    ns.map_or_else(
        || {
            [
                rules.author,
                rules.circle,
                rules.ip,
                rules.character,
                rules.language,
                rules.content,
                rules.attribute,
            ]
            .iter()
            .all(|mode| *mode != Mode::Skip)
        },
        |ns| rules.mode(ns) != Mode::Skip,
    )
}

// 旧拒绝、按来源原词的保护和现行目标的屏蔽都要核对，不能因对照改变而恢复。
struct Protection<'a> {
    aliases: &'a Aliases,
    pending: PendingProtection,
    blocked: BTreeSet<mapping::Key>,
    denied: BTreeSet<(i64, mapping::Key)>,
}

impl<'a> Protection<'a> {
    fn load(
        c: &Connection,
        aliases: &'a Aliases,
        prepared: Prepared,
        budget: &mut Budget,
        stopping: &impl Fn() -> bool,
    ) -> Result<Self, DbError> {
        let Prepared { blocked, denied } = prepared;
        let pending = PendingProtection::load(c, aliases, None, false)?;
        let mut state = Self {
            aliases,
            pending,
            blocked,
            denied,
        };
        // 新旧译名可能已分离。旧库仅有标签否决或拒绝建议时，沿用本作品真实历史，
        // 不把同一个原词在另一部作品上的结果也屏蔽掉；没有保护记录的作品免查。
        let global = !state.blocked.is_empty()
            || c.query_row("SELECT EXISTS(SELECT 1 FROM reading_blocks)", [], |r| {
                r.get::<_, bool>(0)
            })?
            || mapping::load(c, None)?
                .values()
                .any(|r| r.action == mapping::Action::Block && r.name.is_some());
        let mut works = c.prepare_cached(
            "SELECT DISTINCT work FROM local_evidence WHERE ?1 OR work IN (
                SELECT work_id FROM reading_denials UNION SELECT work_id FROM tag_vetoes
                UNION SELECT work_id FROM tag_suggestions WHERE state='rejected')",
        )?;
        for work in works.query_map([global], |r| r.get::<_, WorkId>(0))? {
            let work = work?;
            if stopping() {
                return Err(DbError::Closed);
            }
            let mut peak = *budget;
            peak.reserve_prior(c, work)?;
            for (raw, targets) in local_metadata::previous_keys(c, work)? {
                if targets.iter().any(|key| {
                    state.hides(
                        work.0,
                        std::slice::from_ref(key),
                        Ns::parse(&key.0),
                        &key.1,
                        &key.1,
                    )
                }) {
                    let bytes = 192usize
                        .saturating_add(raw.0.capacity())
                        .saturating_add(raw.1.capacity());
                    let entry = (work.0, raw);
                    // 旧目标和原词集合按单作释放，派生保护则跨作品、跨解析批次存活。
                    if !state.denied.contains(&entry) {
                        peak.charge(bytes)?;
                        budget.charge(bytes)?;
                        state.denied.insert(entry);
                    }
                }
            }
        }
        Ok(state)
    }

    fn hides(
        &self,
        work: i64,
        keys: &[mapping::Key],
        ns: Option<Ns>,
        label: &str,
        raw: &str,
    ) -> bool {
        keys.iter().any(|key| {
            self.blocked.contains(key)
                || !self.denied.is_empty() && self.denied.contains(&(work, key.clone()))
        }) || ns.is_some_and(|n| self.pending.hides(self.aliases, work, n, label, Some(raw)))
    }
}
