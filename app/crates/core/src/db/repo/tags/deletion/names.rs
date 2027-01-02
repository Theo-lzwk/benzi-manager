//! 依现行分类、规范名、别名与阅读保护键逐项查找无外键引用。
use super::{policy, Connection, DbError, Dictionary, Tag, UNKNOWN};
use crate::{
    db::repo::{folders::FolderMeaning, normalize, tag_aliases, tags::TagNamespace as Ns},
    local_import::Selection,
    local_metadata::{mapping, Rules},
    naming, online,
};
use rusqlite::params;
use std::collections::BTreeSet;
use unicode_normalization::UnicodeNormalization;

const MAPPING: DbError = DbError::Conflict("别名、原词对照或原词偏好仍引用这个标签");
const HISTORY: DbError = DbError::Conflict("本地导入历史或改名证据仍引用这个标签");

// 与现有批次写入、历史拆分保持两种形状。分类模式不指向单个目标，
// 显式检查中保存的 excludedRawTags 则要逐词核对，包括已结束的批次。
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
enum BatchRules {
    Scoped { rules: Rules, selection: Selection },
    Rules(Rules),
}

pub(super) struct Names<'a> {
    pub(super) tag: &'a Tag,
    aliases: tag_aliases::Aliases,
    keys: Vec<mapping::Key>,
    terms: BTreeSet<String>,
}

impl<'a> Names<'a> {
    pub(super) fn new(db: &Connection, tag: &'a Tag) -> Result<Self, DbError> {
        let aliases = tag_aliases::Aliases::load(db)?;
        let keys = policy::name_keys(&aliases, tag.namespace, &tag.name);
        Ok(Self {
            tag,
            aliases,
            keys,
            terms: BTreeSet::new(),
        })
    }

    pub(super) fn same(&self, ns: Ns, name: &str) -> bool {
        ns == self.tag.namespace
            && policy::name_keys(&self.aliases, ns, name)
                .iter()
                .any(|key| self.keys.contains(key))
    }

    pub(super) fn key(&mut self, source: &str, word: &str) -> bool {
        // 阅读保护键可能是正式分类，也可能是来源原词。未知的原词前缀仍允许手工对应。
        let normalized = normalize(source);
        if normalized.trim() != source || word.trim().is_empty() {
            return true;
        }
        let formal = Ns::parse(source);
        let origin = online::namespace(source, word);
        if formal.is_none() || origin.is_some() {
            self.remember(source, word);
        }
        formal.is_some_and(|ns| self.same(ns, word))
            || origin.is_some_and(|ns| self.same(ns, word))
            || formal.is_none() && origin.is_none() && self.same(self.tag.namespace, word)
    }

    fn remember(&mut self, source: &str, word: &str) {
        self.terms.insert(if source.is_empty() {
            word.to_owned()
        } else {
            format!("{source}:{word}")
        });
    }

    fn raw(&mut self, source: &str, word: &str, dict: &Dictionary) -> bool {
        self.remember(source, word);
        // 分类由来源和原词共同确定，不能对译名再次调用 namespace。
        // 本地旧证据也可能使用正式分类前缀，不能丢弃原来的名称保护。
        let origin = online::namespace(source, word).or_else(|| Ns::parse(source));
        let same = |name: &str| {
            origin.is_some_and(|ns| self.same(ns, name))
                || source.is_empty() && self.same(self.tag.namespace, name)
        };
        same(word) || dict.local_translation(source, word).is_some_and(same)
    }

    pub(super) fn check_originals(
        &self,
        db: &Connection,
        dict: &Dictionary,
    ) -> Result<(), DbError> {
        if !self.terms.is_empty()
            && mapping::Vocabulary::references_tag(db, dict, self.tag.id, &self.terms)
                .map_err(|_| UNKNOWN)?
        {
            return Err(MAPPING);
        }
        Ok(())
    }

    pub(super) fn check(&mut self, db: &Connection, dict: &Dictionary) -> Result<(), DbError> {
        self.decisions(db)?;
        self.settings(db, dict)?;
        self.batches(db, dict)?;
        self.history(db, dict)?;
        self.folders(db)?;
        Ok(())
    }

    fn decisions(&mut self, db: &Connection) -> Result<(), DbError> {
        let mut stmt = db.prepare_cached(
            "SELECT DISTINCT namespace,name,name_norm,online_alias FROM tag_suggestions",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let ns = row.get(0)?;
            let name: String = row.get(1)?;
            if name.trim().is_empty() || row.get::<_, String>(2)? != normalize(&name).trim() {
                return Err(UNKNOWN);
            }
            if self.same(ns, &name)
                || row
                    .get::<_, Option<String>>(3)?
                    .is_some_and(|s| self.same(ns, &s))
            {
                return Err(DbError::Conflict("待确认或已拒绝的建议仍引用这个标签"));
            }
        }
        let mut stmt = db.prepare_cached(
            "SELECT namespace,key FROM reading_denials UNION SELECT namespace,key FROM reading_keys
             UNION SELECT namespace,key FROM reading_blocks UNION SELECT namespace,key FROM reading_block_keys",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if self.key(&row.get::<_, String>(0)?, &row.get::<_, String>(1)?) {
                return Err(DbError::Conflict("阅读学习、否决或屏蔽记录仍保留这个写法"));
            }
        }
        Ok(())
    }

    fn settings(&mut self, db: &Connection, dict: &Dictionary) -> Result<(), DbError> {
        let mut stmt =
            db.prepare_cached("SELECT pattern,pattern_norm,namespace,name FROM tag_aliases")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let pattern: String = row.get(0)?;
            if pattern.trim().is_empty() || row.get::<_, String>(1)? != normalize(&pattern).trim() {
                return Err(UNKNOWN);
            }
            if self.same(self.tag.namespace, &pattern) {
                return Err(MAPPING);
            }
            match (
                row.get::<_, Option<Ns>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ) {
                (Some(_), Some(name)) if name.trim().is_empty() => return Err(UNKNOWN),
                (Some(ns), Some(name)) if self.same(ns, &name) => return Err(MAPPING),
                (None, None) | (Some(_), Some(_)) => {}
                _ => return Err(UNKNOWN),
            }
        }
        let mut stmt =
            db.prepare_cached("SELECT key,value FROM settings WHERE lower(key) GLOB 'local.*'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let value: String = row.get(1)?;
            if let Some(old) = key.strip_prefix("local.renamed.") {
                let (ns, name): (Ns, String) = serde_json::from_str(old).map_err(|_| UNKNOWN)?;
                let id = value.parse::<i64>().map_err(|_| UNKNOWN)?;
                if id <= 0
                    || id.to_string() != value
                    || name.is_empty()
                    || normalize(&name).trim() != name
                    || !db
                        .prepare_cached("SELECT 1 FROM tags WHERE id=?")?
                        .exists([id])?
                {
                    return Err(UNKNOWN);
                }
                if id == self.tag.id.0 || self.same(ns, &name) {
                    return Err(DbError::Conflict("旧名对照仍引用这个标签"));
                }
            } else if key.starts_with("local.mapping.") {
                let rule = mapping::Rule::check_stored(&key, &value).map_err(|_| UNKNOWN)?;
                let (source, word) = mapping::key(&rule.raw_tag);
                if rule
                    .namespace
                    .zip(rule.name)
                    .is_some_and(|(ns, name)| self.same(ns, &name))
                    || self.raw(&source, &word, dict)
                {
                    return Err(MAPPING);
                }
            } else {
                // 版本 24 仅在 local.* 保存上述两类标签对照，不扫描其他设置的值或编号。
                return Err(DbError::Conflict("无法核实本地标签对照，已保留原标签"));
            }
        }
        let mut stmt = db.prepare_cached(
            "SELECT namespace,raw FROM online_tag_prefs UNION SELECT namespace,raw FROM online_tags",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let source = normalize(&row.get::<_, String>(0)?);
            let word: String = row.get(1)?;
            if online::namespace(source.trim(), &word).is_none() {
                return Err(DbError::Conflict("无法核实原词来源或偏好，已保留原标签"));
            }
            if self.raw(source.trim(), &word, dict) {
                return Err(MAPPING);
            }
        }
        Ok(())
    }

    fn batches(&mut self, db: &Connection, dict: &Dictionary) -> Result<(), DbError> {
        let mut stmt = db.prepare_cached(
            "SELECT rules FROM local_batches UNION SELECT rules FROM local_options WHERE rules IS NOT NULL",
        )?;
        let mut records = stmt.query([])?;
        while let Some(row) = records.next()? {
            let raw: String = row.get(0)?;
            let rules: BatchRules = serde_json::from_str(&raw).map_err(|_| UNKNOWN)?;
            if serde_json::to_value(&rules).map_err(|_| UNKNOWN)?
                != serde_json::from_str::<serde_json::Value>(&raw).map_err(|_| UNKNOWN)?
            {
                return Err(UNKNOWN);
            }
            if let BatchRules::Scoped { selection, .. } = rules {
                for raw in selection.excluded_raw_tags {
                    let (source, word) = mapping::key(&raw);
                    if word.is_empty() {
                        return Err(UNKNOWN);
                    }
                    if self.raw(&source, &word, dict) {
                        return Err(HISTORY);
                    }
                }
            }
        }
        Ok(())
    }

    fn history(&mut self, db: &Connection, dict: &Dictionary) -> Result<(), DbError> {
        if db
            .prepare_cached("SELECT 1 FROM local_changes WHERE kind NOT IN ('pending','auto')")?
            .exists([])?
        {
            return Err(UNKNOWN);
        }
        // pending 的 target 是建议号，和 Tag 同号不代表同一对象；它的规范键仍须检查。
        let mut stmt = db.prepare_cached(
            "SELECT ns,norm FROM local_changes
             UNION SELECT target_ns,target_norm FROM local_history_targets",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let ns: Ns = row.get(0)?;
            let name: String = row.get(1)?;
            if name.is_empty() {
                return Err(UNKNOWN);
            }
            if self.same(ns, &name) {
                return Err(HISTORY);
            }
        }
        // 不按有效性、来源目录、撤销状态或归档标志过滤，保留全部历史。
        let mut stmt =
            db.prepare_cached("SELECT DISTINCT ns,norm,raw,raw_ns,raw_norm FROM local_evidence")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let ns: String = row.get(0)?;
            let norm: String = row.get(1)?;
            let raw: String = row.get(2)?;
            let (source, word) = mapping::key(&raw);
            if row.get::<_, String>(3)? != source || row.get::<_, String>(4)? != word {
                return Err(UNKNOWN);
            }
            let label = if ns.is_empty() {
                let (original, target): (String, Option<(Ns, String)>) =
                    serde_json::from_str(&norm).map_err(|_| UNKNOWN)?;
                if original != raw {
                    return Err(UNKNOWN);
                }
                target
            } else {
                Some((Ns::parse(&ns).ok_or(UNKNOWN)?, norm))
            };
            if label.as_ref().is_some_and(|(_, name)| name.is_empty()) {
                return Err(UNKNOWN);
            }
            if label.is_some_and(|(ns, name)| self.same(ns, &name))
                || self.raw(&source, &word, dict)
            {
                return Err(HISTORY);
            }
        }
        Ok(())
    }

    fn attribution(&self, ns: Ns, name: &str) -> bool {
        naming::author_pair(name).map_or_else(
            || self.same(ns, name),
            |(circle, author)| self.same(Ns::Circle, circle) || self.same(Ns::Author, author),
        )
    }

    // 文件夹规则中只有目标名称，不能把已失联根或暂时没有作品的规则当成无引用。
    fn folders(&self, db: &Connection) -> Result<(), DbError> {
        use FolderMeaning::*;
        let mut stmt = db.prepare_cached(
            "SELECT f.root_id,f.rel_path,f.meaning,f.value,r.display_name
             FROM folder_rules f JOIN roots r ON r.id=f.root_id",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let root: i64 = row.get(0)?;
            let path: String = row.get(1)?;
            let value: Option<String> = row.get(3)?;
            let display: String = row.get(4)?;
            let name = path
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&display);
            let hit = match row.get::<_, FolderMeaning>(2)? {
                PersonalTag => self.same(
                    Ns::Personal,
                    value
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(name),
                ),
                Event => self.same(Ns::Source, name),
                Single => self.same(Ns::Attribute, "单本"),
                Author => self.attribution(Ns::Author, name),
                Circle => self.attribution(Ns::Circle, name),
                Type => {
                    let label = name
                        .split_once(['.', '．', '﹒', '․'])
                        .filter(|(prefix, _)| {
                            !prefix.is_empty() && prefix.nfkc().all(|ch| ch.is_ascii_digit())
                        })
                        .map(|(_, word)| word.trim())
                        .filter(|word| !word.is_empty())
                        .unwrap_or(name);
                    self.same(Ns::Type, label)
                }
                Series if crate::folders::has_series_heading(name) => {
                    let folded: String = name.nfkc().collect();
                    let (credit, _) = folded
                        .strip_prefix('[')
                        .and_then(|s| s.split_once(']'))
                        .ok_or(UNKNOWN)?;
                    self.attribution(Ns::Author, credit.trim())
                }
                TopicContainer if self.tag.namespace == Ns::Personal => {
                    let mut children = db.prepare_cached(
                        "SELECT rel_path FROM dirs WHERE root_id=?1 AND (?2='' OR substr(rel_path,1,length(?2)+1)=?2||'/')",
                    )?;
                    let mut children = children.query(params![root, path])?;
                    let mut found = false;
                    while let Some(child) = children.next()? {
                        let child: String = child.get(0)?;
                        let suffix = child
                            .strip_prefix(&path)
                            .ok_or(UNKNOWN)?
                            .trim_start_matches('/');
                        if self.same(Ns::Personal, suffix.split('/').next().ok_or(UNKNOWN)?) {
                            found = true;
                            break;
                        }
                    }
                    found
                }
                Series | TopicContainer | AuthorContainer | None | Acquired | Rating | Ignore => {
                    false
                }
            };
            if hit {
                return Err(DbError::Conflict("文件夹规则仍引用这个标签"));
            }
        }
        Ok(())
    }
}
