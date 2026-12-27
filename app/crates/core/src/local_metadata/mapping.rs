//! 库内原词规则。来源前缀是身份的一部分，不能为普通词或不同来源写全局别名。
use super::*;
use crate::local_import::{self, Confirmation};
use crate::{db::LibraryDb, jobs::now_ms};
use rusqlite::params;
mod vocabulary;
pub use vocabulary::{change, vocabulary, Change, Plan, Vocabulary};
pub(crate) use vocabulary::{search_names, HistoryIndex};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Map,
    Block,
    Clear,
}

/// 仅 Map 需要非空且可导入的目标。Clear 恢复默认匹配。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub raw_tag: String,
    pub action: Action,
    pub namespace: Option<Ns>,
    pub name: Option<String>,
}

const BAD: DbError = DbError::InvalidArgument("原词规则无效");
pub(crate) type Key = (String, String);

pub(crate) fn key(tag: &str) -> Key {
    let (source, name) = tag.split_once(':').unwrap_or(("", tag));
    (
        normalize(source).trim().into(),
        normalize(name).trim().into(),
    )
}

fn checked(c: &Connection, uid: &str) -> Result<(), DbError> {
    if c.query_row("SELECT uid FROM local_options WHERE singleton=1", [], |r| {
        r.get::<_, String>(0)
    })? != uid
    {
        return Err(DbError::Conflict("资料库已变化"));
    }
    Ok(())
}

fn validate(mut change: Rule) -> Result<Rule, DbError> {
    let raw = change.raw_tag.trim();
    let (source, term) = key(raw);
    if raw.len() > 256
        || raw.contains(char::is_control)
        || raw.contains("://")
        || term.is_empty()
        || (source.is_empty() && raw.contains(':'))
        || matches!(source.as_str(), "token" | "url" | "web" | "link")
    {
        return Err(BAD);
    }
    change.raw_tag = match raw.split_once(':') {
        Some((_, word)) => format!("{source}:{}", word.trim()),
        None => raw.into(),
    };
    match (&change.action, change.namespace, change.name.as_mut()) {
        (Action::Map, Some(ns), Some(name))
            if supported(ns)
                && !normalize(name).trim().is_empty()
                && name.len() <= 256
                && !name.contains(char::is_control)
                && !name.contains("://") =>
        {
            *name = name.trim().to_owned();
        }
        (Action::Block | Action::Clear, None, None) => {}
        _ => return Err(BAD),
    }
    Ok(change)
}

pub(crate) fn supported(ns: Ns) -> bool {
    matches!(
        ns,
        Ns::Author
            | Ns::Circle
            | Ns::Character
            | Ns::Ip
            | Ns::Language
            | Ns::Attribute
            | Ns::Content
    )
}

type RulesByKey = BTreeMap<Key, Rule>;

// 词条用独立键，避免一处修改重写全库。仅本地覆盖项进 settings，
// 已有来源的屏蔽读写在线偏好，包含旧库中没有 online_tags 行的孤立偏好。
fn storage_key(source: &str, word: &str) -> String {
    format!("local.mapping.{}", serde_json::json!([source, word]))
}

fn saved(c: &Connection, terms: Option<&[String]>) -> Result<RulesByKey, DbError> {
    let mut out = BTreeMap::new();
    // 扫描与提交仅查询本作品的原词。管理列表才读取全部覆盖项。
    let mut stmt = c.prepare_cached(if terms.is_some() {
        "SELECT value FROM settings WHERE key IN (SELECT value FROM json_each(?1))"
    } else {
        "SELECT value FROM settings WHERE key GLOB 'local.mapping.*'"
    })?;
    if let Some(terms) = terms {
        let keys = terms
            .iter()
            .map(|term| {
                let (source, word) = key(term);
                storage_key(&source, &word)
            })
            .collect::<Vec<_>>();
        stmt.raw_bind_parameter(1, serde_json::to_string(&keys).map_err(|_| BAD)?)?;
    }
    let mut rows = stmt.raw_query();
    while let Some(row) = rows.next()? {
        let rule: Rule = serde_json::from_str(&row.get::<_, String>(0)?)
            .map_err(|_| DbError::MigrationHistory)?;
        out.insert(key(&rule.raw_tag), rule);
    }
    Ok(out)
}

pub(crate) fn skips(c: &Connection) -> Result<Vec<Key>, DbError> {
    let mut stmt =
        c.prepare_cached("SELECT namespace,raw FROM online_tag_prefs WHERE pref='skip'")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub(crate) fn load(c: &Connection, terms: Option<&[String]>) -> Result<RulesByKey, DbError> {
    let mut rules = saved(c, terms)?;
    for (source, word) in skips(c)? {
        let raw_tag = format!("{}:{}", source.trim(), word.trim());
        let k = key(&raw_tag);
        let prior = rules.remove(&k);
        rules.insert(
            k,
            Rule {
                raw_tag,
                action: Action::Block,
                namespace: prior.as_ref().and_then(|p| p.namespace),
                name: prior.and_then(|p| p.name),
            },
        );
    }
    Ok(rules)
}

/// 返回本库记忆的本地规则及共享屏蔽。
pub fn list(db: &LibraryDb, uid: &str) -> Result<Vec<Rule>, DbError> {
    db.read(|c| {
        let view = c.unchecked_transaction()?;
        checked(&view, uid)?;
        Ok(load(&view, None)?.into_values().collect())
    })
}

/// 整批校验后在同一写事务保存。已提交的作品仍可按原批撤销。
pub fn save(db: &LibraryDb, uid: &str, changes: Vec<Rule>) -> Result<Vec<Rule>, DbError> {
    save_confirmed(db, uid, changes, Confirmation::default())
}

/// 在同一事务校验设置修订和已明确确认中止的作业。
pub fn save_confirmed(
    db: &LibraryDb,
    uid: &str,
    changes: Vec<Rule>,
    confirmation: Confirmation,
) -> Result<Vec<Rule>, DbError> {
    if changes.is_empty() || changes.len() > 10_000 {
        return Err(BAD);
    }
    let mut unique = BTreeMap::new();
    for change in changes {
        let rule = validate(change)?;
        let k = key(&rule.raw_tag);
        if let Some(old) = unique.insert(k, rule.clone()) {
            if (old.action, old.namespace, old.name) != (rule.action, rule.namespace, rule.name) {
                return Err(BAD);
            }
        }
    }
    let uid = uid.to_owned();
    db.write(move |tx| {
        checked(tx, &uid)?;
        confirmation.check(tx, &uid)?;
        let before = load(tx, None)?;
        if unique.iter().any(|(k, v)| {
            v.action == Action::Map && before.get(k).is_some_and(|old| old.action == Action::Block)
        }) {
            return Err(DbError::Conflict("请先恢复屏蔽词"));
        }
        unique.retain(|k, rule| match before.get(k) {
            Some(old) => {
                old != rule && !(old.action == Action::Block && rule.action == Action::Block)
            }
            None => rule.action != Action::Clear,
        });
        if unique.is_empty() {
            return Ok(before.into_values().collect());
        }
        for (source, word) in skips(tx)? {
            if unique.contains_key(&key(&format!("{source}:{word}"))) {
                tx.prepare_cached("DELETE FROM online_tag_prefs WHERE namespace=?1 AND raw=?2")?
                    .execute(params![source, word])?;
            }
        }
        let now = now_ms();
        for (k, mut rule) in unique {
            if let Some(old) = before.get(&k) {
                // 在线屏蔽保存在偏好中，本地专用屏蔽把目标保留在同一条记录。
                if rule.action == Action::Block
                    || (rule.action == Action::Clear
                        && old.action == Action::Block
                        && old.name.is_some())
                {
                    rule.namespace = old.namespace;
                    rule.name.clone_from(&old.name);
                    if rule.action == Action::Clear {
                        rule.action = Action::Map;
                    }
                }
            }
            store(tx, k, rule, now)?;
        }
        invalidate(tx, &uid)?;
        Ok(load(tx, None)?.into_values().collect())
    })
}

fn invalidate(tx: &Connection, uid: &str) -> Result<(), DbError> {
    tx.execute(
        "UPDATE local_options SET revision=revision+1 WHERE uid=?1",
        [uid],
    )?;
    tx.execute(
        "UPDATE local_batches SET state='cancelled' WHERE uid=?1
             AND state IN ('queued','running','paused','partial')",
        [uid],
    )?;
    Ok(())
}

fn store(
    tx: &rusqlite::Transaction<'_>,
    (source, word): Key,
    rule: Rule,
    now: i64,
) -> Result<(), DbError> {
    let storage = storage_key(&source, &word);
    let shared = online::namespace(&source, &word).is_some();
    if rule.action == Action::Clear || (shared && rule.action == Action::Block) {
        if rule.action == Action::Clear {
            tx.prepare_cached("DELETE FROM settings WHERE key=?1")?
                .execute([storage])?;
        } else {
            let (_, original) = rule.raw_tag.split_once(':').ok_or(BAD)?;
            online::block_for_mapping(tx, &source, original, now)?;
        }
    } else {
        tx.prepare_cached(
            "INSERT INTO settings(key,value,updated_at) VALUES (?1,?2,?3)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
        )?
        .execute(params![
            storage,
            serde_json::to_string(&rule).map_err(|_| BAD)?,
            now
        ])?;
    }
    Ok(())
}
