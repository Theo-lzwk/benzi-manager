//! 只在附带文件路径执行。在线来源的默认命名开关不影响本地中文预览。
use super::*;
use crate::local_metadata::mapping::{self, Action, Key, Rule};

// 只在本次预览合并同义候选和否决。实际 Diff、历史与撤销仍使用最终 Tag 的持久键。
pub(crate) fn preview_key(ns: Ns, name: &str) -> String {
    if ns == Ns::Language {
        return suggestions::comparison_key(ns, naming::local_language(name).unwrap_or(name));
    }
    suggestions::comparison_key(ns, name)
}

const CATEGORIES: [Ns; 7] = [
    Ns::Author,
    Ns::Circle,
    Ns::Ip,
    Ns::Character,
    Ns::Language,
    Ns::Content,
    Ns::Attribute,
];
fn builtin(groups: &Groups, ns: Ns, raw: &str) -> Option<String> {
    match ns {
        Ns::Ip => groups
            .get(ns, raw)?
            .official
            .as_ref()
            .map(|v| v.zh.clone())
            .filter(|s| !s.is_empty()),
        Ns::Content => naming::dictionary::canonical_content(raw).map(str::to_owned),
        Ns::Language => naming::local_language(raw).map(str::to_owned),
        _ => naming::canonical_tag(ns, raw).map(str::to_owned),
    }
}

// 阅读预览只需要解析当前原词可能触及的目标。旧在线分类和批处理仍使用完整 Classifier。
impl<'a> Classifier<'a> {
    pub(super) fn for_reading(
        c: &Connection,
        dict: &'a Dictionary,
        terms: &[String],
        rows: &[tag_aliases::TagAlias],
        aliases: &tag_aliases::Aliases,
    ) -> Result<Self, DbError> {
        let ip = terms
            .iter()
            .filter_map(|tag| {
                let (s, w) = tag.split_once(':').unwrap_or(("", tag));
                (s.is_empty() || namespace(normalize(s).trim(), w) == Some(Ns::Ip))
                    .then_some(w.trim())
            })
            .collect::<Vec<_>>();
        let groups = Groups::for_reading(c, rows, &ip)?;
        let mut keys = std::collections::BTreeSet::new();
        let mut add = |n: Ns, name: &str| {
            keys.insert((n.as_str(), normalize(name).trim().to_owned()));
            if let Some(Some((ns, target))) = aliases.get(name, n == Ns::Ip) {
                keys.insert((ns.as_str(), normalize(target).trim().to_owned()));
            }
        };
        let mut upstream = std::collections::BTreeSet::new();
        let patterns = rows
            .iter()
            .map(|a| (normalize(&a.pattern).trim().to_owned(), a.pattern.as_str()))
            .collect::<HashMap<_, _>>();
        for tag in terms {
            let (s, w) = mapping::key(tag);
            let raw = tag.split_once(':').map_or(tag.as_str(), |(_, v)| v).trim();
            let category = namespace(&s, &w);
            if s == "parody" && w == "original" {
                add(Ns::Attribute, "原创");
            }
            if category.is_some() {
                for spelling in [raw, &w].into_iter().chain(patterns.get(&w).copied()) {
                    upstream.insert((s.clone(), spelling.to_owned()));
                }
            }
            for n in CATEGORIES
                .into_iter()
                .filter(|&n| s.is_empty() || category == Some(n))
            {
                add(n, raw);
                if let Some(name) = builtin(&groups, n, raw) {
                    add(n, &name);
                    for variant in naming::synonyms(n, &name) {
                        add(n, variant);
                    }
                }
            }
            if let Some(entries) = dict.local_names.get(&w) {
                for (prefix, n, zh) in entries {
                    if s.is_empty() || *prefix == s {
                        add(*n, zh);
                    }
                }
            }
        }
        for rule in mapping::load(c, Some(terms))?.into_values() {
            if let (Some(n), Some(name)) = (rule.namespace, rule.name) {
                add(n, &name);
            }
        }
        // CROSS JOIN 固定以小范围的候选键驱动唯一索引，不依赖数据库统计信息。
        let mut stmt = c.prepare_cached(
            "SELECT t.namespace,t.name_norm,t.id FROM json_each(?1) j CROSS JOIN tags t
           WHERE t.namespace=j.value->>0 AND t.name_norm=j.value->>1",
        )?;
        let existing = stmt
            .query_map([serde_json::json!(keys).to_string()], |r| {
                Ok(((r.get(0)?, r.get(1)?), r.get(2)?))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        let mut entries = BTreeMap::new();
        let mut stmt = c.prepare_cached(
            "SELECT o.namespace,o.raw,p.pref,a.namespace,a.name,a.pattern_norm
             FROM json_each(?1) j CROSS JOIN online_tags o
             LEFT JOIN online_tag_prefs p USING(namespace,raw)
             LEFT JOIN tag_aliases a ON a.id=o.alias_id
             WHERE o.namespace=j.value->>0 AND o.raw=j.value->>1",
        )?;
        let mut rows = stmt.query([serde_json::json!(upstream).to_string()])?;
        while let Some(r) = rows.next()? {
            let raw: String = r.get(1)?;
            let manual = match (
                r.get(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ) {
                (Some(n), Some(name), Some(pattern)) if pattern == normalize(&raw).trim() => {
                    existing
                        .get(&(n, normalize(&name).trim().to_owned()))
                        .copied()
                }
                _ => None,
            };
            entries.insert(
                (r.get(0)?, raw),
                Entry {
                    pref: r.get(2)?,
                    manual,
                    ..Entry::default()
                },
            );
        }
        // 此实例只交给 Resolver；屏蔽由 mapping::load 合并旧孤立偏好。
        Ok(Self {
            groups,
            existing,
            dict,
            entries,
            skipped: Default::default(),
            use_zh: true,
        })
    }
}

type Review = (Option<Ns>, String, &'static str);
type Resolution = Result<Target, Review>;

struct OldName {
    source: Ns,
    target: Ns,
    id: TagId,
    name: String,
}

pub(crate) struct Resolver<'a> {
    conn: &'a Connection,
    classifier: &'a Classifier<'a>,
    aliases: &'a tag_aliases::Aliases,
    rules: BTreeMap<Key, Rule>,
    has_ignored: bool,
    manual: HashMap<Key, TagId>,
    renamed: HashMap<String, Vec<OldName>>,
}

impl<'a> Resolver<'a> {
    pub(crate) fn load(
        c: &'a Connection,
        classifier: &'a Classifier<'a>,
        aliases: &'a tag_aliases::Aliases,
        terms: &[String],
    ) -> Result<Self, DbError> {
        let manual = classifier
            .entries
            .iter()
            .filter_map(|((source, raw), entry)| {
                Some((
                    (source.clone(), normalize(raw).trim().into()),
                    entry.manual?,
                ))
            })
            .collect();
        let mut renamed = HashMap::<String, Vec<OldName>>::new();
        let mut stmt=c.prepare_cached("SELECT substr(s.key,15),t.id,t.namespace,t.name FROM settings s JOIN tags t ON t.id=CAST(s.value AS INTEGER) WHERE s.key GLOB 'local.renamed.*'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let (n, word): (Ns, String) = serde_json::from_str(&row.get::<_, String>(0)?)
                .map_err(|_| DbError::MigrationHistory)?;
            renamed.entry(word).or_default().push(OldName {
                source: n,
                id: row.get(1)?,
                target: row.get(2)?,
                name: row.get(3)?,
            });
        }
        Ok(Self {
            renamed,
            conn: c,
            classifier,
            aliases,
            has_ignored: aliases.has_ignored(),
            rules: mapping::load(c, Some(terms))?,
            manual,
        })
    }

    // 改译名前已有的关联、否决或建议也应当参与查重。
    pub(crate) fn original_key(&self, tag: &str, fallback: Ns) -> Option<(Ns, String)> {
        let ns = match tag.split_once(':') {
            Some((source, word)) => namespace(source, word)?,
            None => fallback,
        };
        let word = tag.split_once(':').map_or(tag, |(_, word)| word);
        Some((ns, preview_key(ns, word)))
    }

    pub(crate) fn is_old_name(&self, name: &str) -> bool {
        self.renamed.contains_key(normalize(name).trim())
    }

    fn target(&self, n: Ns, name: &str, raw: &str) -> Target {
        self.classifier
            .existing
            .get(&(n, normalize(name).trim().into()))
            .or_else(|| {
                // 已经记录原分类时，以其为准，不能再取碰巧同名的全局别名。
                if let Some(old) = self.renamed.get(normalize(name).trim()) {
                    return old
                        .iter()
                        .find(|item| item.source == n)
                        .map(|item| &item.id);
                }
                // 手动改名后沿用同分类的新目标，避免在下一部作品重建旧名。
                let (ns, current) = self.aliases.get(name, n == Ns::Ip)??;
                if ns != n {
                    return None;
                }
                self.classifier
                    .existing
                    .get(&(n, normalize(current).trim().into()))
            })
            .copied()
            .map(Target::Existing)
            .unwrap_or_else(|| Target::New {
                namespace: n,
                name: name.into(),
                alias: raw.into(),
            })
    }

    fn builtin(&self, ns: Ns, raw: &str) -> Option<String> {
        builtin(&self.classifier.groups, ns, raw)
    }

    pub(crate) fn resolve(
        &self,
        tag: &str,
        history: &mapping::HistoryIndex,
    ) -> Result<Resolution, DbError> {
        let blocked = self
            .rules
            .get(&mapping::key(tag))
            .is_some_and(|r| r.action == Action::Block);
        let result = self.unblocked(tag, &history.targets(self.conn, &mapping::key(tag))?)?;
        if !blocked {
            return Ok(result);
        }
        let (ns, name) = match result {
            Ok(Target::Existing(id)) => {
                let t = tags::get(self.conn, id)?;
                (Some(t.namespace), t.name)
            }
            Ok(Target::New {
                namespace, name, ..
            }) => (Some(namespace), name),
            Err((ns, name, _)) => (ns, name),
            Ok(Target::Skip(_)) => (None, tag.into()),
        };
        Ok(Err((ns, name, "blocked")))
    }

    pub(crate) fn alternatives(&self, tag: &str) -> Vec<(Ns, String)> {
        let (source, word) = mapping::key(tag);
        let ns = namespace(&source, &word);
        let raw = tag.split_once(':').map_or(tag, |(_, r)| r).trim();
        let mut result = Vec::new();
        if let Some(old) = self.renamed.get(&word) {
            for item in old
                .iter()
                .filter(|item| source.is_empty() || ns == Some(item.source))
            {
                result.push((item.target, item.name.clone()));
            }
        }
        if let Some(Some((n, name))) = self.aliases.get(raw, ns == Some(Ns::Ip)) {
            if ns.is_none_or(|v| v == n) && !self.renamed.contains_key(&word) {
                result.push((n, name.into()));
            }
        }
        if let Some(entries) = self.classifier.dict.local_names.get(&word) {
            for (prefix, n, zh) in entries {
                if source.is_empty() || prefix == &source {
                    result.push((*n, zh.clone()));
                }
            }
        }
        if source.is_empty() || ns.is_some() {
            for n in CATEGORIES
                .into_iter()
                .filter(|&n| ns.is_none_or(|v| v == n))
            {
                if self.classifier.existing.contains_key(&(n, word.clone())) {
                    result.push((n, raw.into()));
                }
                if let Some(name) = self.builtin(n, raw) {
                    for synonym in naming::synonyms(n, &name) {
                        if self
                            .classifier
                            .existing
                            .contains_key(&(n, normalize(synonym).trim().into()))
                        {
                            result.push((n, synonym.clone()));
                        }
                    }
                    result.push((n, name));
                }
            }
        }
        result
    }

    pub(crate) fn unblocked(&self, tag: &str, linked: &[TagId]) -> Result<Resolution, DbError> {
        let k = mapping::key(tag);
        let (source, word) = (&k.0, &k.1);
        let raw = tag.split_once(':').map_or(tag, |(_, raw)| raw).trim();
        if let Some(rule) = self.rules.get(&k) {
            match (&rule.action, rule.namespace, rule.name.as_deref()) {
                (Action::Map | Action::Block, Some(n), Some(name)) => {
                    return Ok(Ok(self.target(n, name, raw)))
                }
                (Action::Block, None, None) => {}
                _ => return Err(DbError::MigrationHistory),
            }
        }
        if let Some(&id) = self.manual.get(&k) {
            return Ok(Ok(Target::Existing(id)));
        }
        let source_ns = namespace(source, word);
        if source_ns.is_none() && !source.is_empty() {
            return Ok(Err((None, tag.into(), "unknown_namespace")));
        }
        // 原词对照之外的普通别名、旧名与已证实的历史冲突时交给用户选择。
        let consistent = |result: Resolution| -> Result<Resolution, DbError> {
            if let Ok(ref target) = result {
                if linked.iter().any(|id| *target != Target::Existing(*id)) {
                    return Ok(Err((source_ns, raw.into(), "ambiguous")));
                }
                if self.has_ignored {
                    let (n, name): (Ns, String) = match target {
                        Target::Existing(id) => self
                            .conn
                            .prepare_cached("SELECT namespace,name FROM tags WHERE id=?1")?
                            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?,
                        Target::New {
                            namespace, name, ..
                        } => (*namespace, name.clone()),
                        Target::Skip(_) => return Ok(result),
                    };
                    let ignored = |s: &str| self.aliases.get(s, n == Ns::Ip) == Some(None);
                    if n != Ns::Content
                        && (ignored(&name) || self.builtin(n, raw).as_deref().is_some_and(ignored))
                    {
                        return Ok(Err((Some(n), name, "blocked")));
                    }
                }
            }
            Ok(result)
        };
        // 自动记忆的旧名称不是授权署名的依据。
        if !self.renamed.contains_key(word) {
            match self.aliases.get(raw, source_ns == Some(Ns::Ip)) {
                Some(None) if source_ns != Some(Ns::Content) => {
                    return Ok(Err((source_ns, raw.into(), "blocked")))
                }
                Some(Some((n, name)))
                    if mapping::supported(n) && source_ns.is_none_or(|ns| ns == n) =>
                {
                    return consistent(Ok(self.target(n, name, raw)));
                }
                _ => {}
            }
        }
        let result = consistent(self.infer(&k, raw, source_ns, linked)?)?;
        if source.is_empty() {
            // 词表、内置词及分类旧名可能多次跳转，最终身份必须取自当前标签。
            match &result {
                Ok(Target::Existing(id)) => {
                    let t = tags::get(self.conn, *id)?;
                    if matches!(t.namespace, Ns::Author | Ns::Circle) {
                        return Ok(Err((Some(t.namespace), t.name, "needs_mapping")));
                    }
                }
                Ok(Target::New {
                    namespace: n, name, ..
                }) if matches!(n, Ns::Author | Ns::Circle) => {
                    return Ok(Err((Some(*n), name.clone(), "needs_mapping")));
                }
                _ => {}
            }
        }
        Ok(result)
    }

    fn infer(
        &self,
        k: &Key,
        raw: &str,
        source_ns: Option<Ns>,
        linked: &[TagId],
    ) -> Result<Resolution, DbError> {
        let (source, word) = (&k.0, &k.1);
        let review = |reason| Err((source_ns, raw.into(), reason));
        if let Some(old) = self.renamed.get(word) {
            if let Some(ns) = source_ns {
                if let Some(&id) = self.classifier.existing.get(&(ns, word.clone())) {
                    return Ok(Ok(Target::Existing(id)));
                }
                if let Some(item) = old.iter().find(|item| item.source == ns) {
                    return Ok(Ok(Target::Existing(item.id)));
                }
            } else if let Some(first) = old.first() {
                // 同一 ID 可以同时保留多条旧写法。遇不同 ID 才算歧义。
                if old.iter().any(|item| item.id != first.id)
                    || CATEGORIES.iter().any(|n| {
                        self.classifier
                            .existing
                            .get(&(*n, word.clone()))
                            .is_some_and(|id| *id != first.id)
                    })
                {
                    return Ok(review("ambiguous"));
                }
                // 普通原词不能借改分类后的旧名自动生成署名。显式原词映射在上面已处理。
                if matches!(first.target, Ns::Author | Ns::Circle)
                    || old
                        .iter()
                        .any(|item| matches!(item.source, Ns::Author | Ns::Circle))
                {
                    return Ok(Err((
                        Some(first.target),
                        first.name.clone(),
                        "needs_mapping",
                    )));
                }
                return Ok(Ok(Target::Existing(first.id)));
            }
        }
        let categories = CATEGORIES
            .iter()
            .copied()
            .filter(|&n| source_ns.is_none_or(|ns| ns == n));
        let mut existing = std::collections::HashSet::new();
        for n in categories.clone() {
            if let Some(&id) = self.classifier.existing.get(&(n, word.clone())) {
                existing.insert(id);
            } else if n == Ns::Ip {
                if let Some(group) = self.classifier.groups.get(n, raw) {
                    existing.extend(group.tags.iter().map(|t| t.0));
                }
            }
        }
        existing.extend(linked.iter().copied());
        if existing.len() > 1 {
            return Ok(review("ambiguous"));
        }
        if let Some(&id) = existing.iter().next() {
            return Ok(Ok(Target::Existing(id)));
        }
        let mut found = HashMap::new();
        if source == "parody" && word == "original" {
            return Ok(Ok(self.target(Ns::Attribute, "原创", raw)));
        }
        // 先用标准同义词确认身份。现名可能是标准组的另一种写法，不能重建规范名。
        for n in categories {
            if let Some(name) = self.builtin(n, raw) {
                for variant in std::iter::once(&name).chain(naming::synonyms(n, &name)) {
                    if let Target::Existing(id) = self.target(n, variant, raw) {
                        existing.insert(id);
                    }
                }
                found.insert((n, suggestions::comparison_key(n, &name)), name);
            }
        }
        if existing.len() > 1 {
            return Ok(review("ambiguous"));
        }
        if let Some(&id) = existing.iter().next() {
            return Ok(Ok(Target::Existing(id)));
        }
        if found.is_empty() {
            if let Some(entries) = self.classifier.dict.local_names.get(word) {
                for (prefix, n, zh) in entries {
                    if !source.is_empty() && prefix != source {
                        continue;
                    }
                    found.insert((*n, suggestions::comparison_key(*n, zh)), zh.clone());
                }
            }
        }
        if found.len() > 1 {
            return Ok(review("ambiguous"));
        }
        let (n, name) = if let Some(((n, _), name)) = found.into_iter().next() {
            if source.is_empty() && matches!(n, Ns::Author | Ns::Circle) {
                return Ok(Err((Some(n), name, "needs_mapping")));
            }
            (n, name)
        } else if let Some(n) = source_ns {
            (n, raw.into())
        } else {
            return Ok(review("unknown_namespace"));
        };
        match self.aliases.get(&name, n == Ns::Ip) {
            Some(None) if n != Ns::Content => Ok(review("blocked")),
            Some(Some((ns, alias))) if ns == n && !self.is_old_name(&name) => {
                Ok(Ok(self.target(n, alias, raw)))
            }
            _ => Ok(Ok(self.target(n, &name, raw))),
        }
    }
}
