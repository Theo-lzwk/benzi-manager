use super::{mapped, search::parse_search, search_fold};
use crate::{
    db::repo::tags::{self, Tag, TagNamespace as Ns},
    error::DbError,
    naming::groups::{Group, Groups},
};
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};

/// 最后一个词的建议和整次查询额外命中的显示名。
pub struct SearchAssist {
    pub suggestions: Vec<SearchSuggestion>,
    pub related: Vec<String>,
}
/// 标签和提供最佳匹配的其他名字。
pub struct SearchSuggestion {
    pub tag: Tag,
    pub matched_alias: Option<String>,
}

fn hits<'a>(groups: &'a Groups, n: &str, scope: &str) -> Vec<&'a Group> {
    let partial = n.chars().nth(1).is_some();
    let mut result = Vec::new();
    let mut prefixes = HashSet::new();
    for g in &groups.groups {
        if (matches!(scope, "any" | "tag") || scope == g.namespace.as_str())
            && g.matches(n, partial)
        {
            result.push(g);
            if g.namespace == Ns::Ip {
                prefixes.extend(g.names.iter().map(|(_, s)| s.as_str()));
            }
        }
    }
    if !prefixes.is_empty() {
        for g in &groups.groups {
            if g.namespace == Ns::Ip
                && (g.official.is_some() || !g.tags.is_empty())
                && !g.matches(n, partial)
                && g.names.iter().any(|(_, key)| {
                    key.match_indices([' ', ':', '-', '・'])
                        .any(|(i, _)| prefixes.contains(&key[..i]))
                })
            {
                result.push(g);
            }
        }
    }
    result
}

pub(super) fn words(
    conn: &Connection,
    text: &str,
    expand: bool,
    local: Option<&super::desktop::Fields>,
) -> Result<(String, bool), DbError> {
    let tokens = parse_search(text);
    let any = tokens.iter().any(|(_, scope, _)| *scope == "any");
    let local = local.filter(|_| any);
    let expand = expand
        && tokens
            .iter()
            .any(|(_, scope, _)| !matches!(*scope, "series" | "title"));
    if !expand && local.is_none() {
        return Ok((serde_json::json!(tokens).to_string(), false));
    }
    let groups = expand.then(|| Groups::load(conn)).transpose()?;
    let mapped = groups
        .as_ref()
        .map(|groups| mapped::load(conn, groups))
        .transpose()?
        .unwrap_or_default();
    // 公共查询不会进入本地分支。只有普通词（含负词）能命中额外作品，
    // 限定词、标签 ID 条件、建议和分面标签仍只看已有关联。
    let mut notes = local
        .map(|_| super::desktop::note_hits(conn, &tokens))
        .transpose()?;
    let mut words = Vec::new();
    let mut has_local = false;
    for (index, (n, scope, negative)) in tokens.into_iter().enumerate() {
        let mut ids = Vec::new();
        let mut extra = Vec::new();
        let mut matched = HashSet::new();
        for group in groups.as_ref().into_iter().flat_map(|g| hits(g, &n, scope)) {
            ids.extend(group.tags.iter().map(|(id, _)| id.0));
            if scope == "any" {
                // 使用本次 Groups 中同一个对象判定命中，保留原作前缀等既有语义。
                // 不能以折叠后的字符串相同为由跨分类展开，也不能借用标题扩展的 64 项上限。
                if local.is_some() {
                    matched.insert(std::ptr::from_ref(group));
                }
                for (_, key) in &group.names {
                    if extra.len() >= 64 - usize::from(n.chars().nth(1).is_some()) {
                        break;
                    }
                    if key != &n && key.chars().nth(1).is_some() && !extra.contains(&key) {
                        extra.push(key);
                    }
                }
            }
        }
        ids.extend(
            mapped
                .iter()
                .filter(|m| m.matches(&n, scope))
                .map(|m| m.id.0),
        );
        ids.sort_unstable();
        ids.dedup();
        // 已包含较短匹配串的长名字不会额外命中标题或系列。
        extra.sort_by_key(|s| s.len());
        let mut terms: Vec<&str> = Vec::new();
        for key in extra {
            if !key.contains(&n) && !terms.iter().any(|s| key.contains(s)) {
                terms.push(key);
            }
        }
        if let (Some(fields), Some(hits), "any") = (local, &mut notes, scope) {
            let local_ids = &mut hits[index];
            fields.extend(&n, expand, &ids, local_ids, |ns, name| {
                !matched.is_empty()
                    && groups
                        .as_ref()
                        .and_then(|g| g.get(ns, name))
                        .is_some_and(|g| matched.contains(&std::ptr::from_ref(g)))
            });
            if !local_ids.is_empty() {
                has_local = true;
                words.push(serde_json::json!([
                    n, scope, negative, ids, terms, local_ids
                ]));
                continue;
            }
        }
        words.push(serde_json::json!([n, scope, negative, ids, terms]));
    }
    Ok((serde_json::Value::Array(words).to_string(), has_local))
}

fn rank(key: &str, n: &str) -> u8 {
    if key == n {
        0
    } else if key.starts_with(n) {
        1
    } else if key.contains(n) {
        2
    } else {
        3
    }
}

/// 补全最后一个词，排除词也可补全，但不计入已包括提示。
pub fn search_assist(conn: &Connection, text: &str, limit: u32) -> Result<SearchAssist, DbError> {
    if !(1..=500).contains(&limit) {
        return Err(DbError::InvalidArgument("建议条数须为 1 至 500"));
    }
    let snapshot = conn
        .is_autocommit()
        .then(|| conn.unchecked_transaction())
        .transpose()?;
    let conn = snapshot.as_deref().unwrap_or(conn);
    let groups = Groups::load(conn)?;
    let mapped = mapped::load(conn, &groups)?;
    let mut related = Vec::new();
    let mut suggestions = Vec::new();
    let tokens = super::search::parse_tokens(text, true);
    for (index, (n, scope, negative)) in tokens.iter().enumerate() {
        if matches!(*scope, "title" | "series") {
            continue;
        }
        let mut matched = HashMap::new();
        for group in hits(&groups, n, scope) {
            for (id, name) in &group.tags {
                if !negative && !search_fold(name).contains(n) && !related.contains(name) {
                    related.push(name.clone());
                }
                matched.insert(id.0, group);
            }
        }
        let mut originals = HashMap::new();
        for item in mapped.iter().filter(|m| m.matches(n, scope)) {
            if !negative
                && !search_fold(&item.display).contains(n)
                && !related.contains(&item.display)
            {
                related.push(item.display.clone());
            }
            originals
                .entry(item.id.0)
                .or_insert_with(Vec::new)
                .push((&item.alias, &item.key));
        }
        if index + 1 != tokens.len() || (n.is_empty() && *scope == "any") {
            continue;
        }
        let ids: Vec<_> = matched.keys().chain(originals.keys()).collect();
        let mut stmt = conn.prepare_cached(
            "SELECT t.id,t.namespace,t.name,(SELECT count(*) FROM work_tags WHERE tag_id=t.id)
            FROM tags t WHERE ((?1 IS NULL OR t.namespace=?1) AND instr(coalesce(t.search_key,t.name_norm),?2)>0)
            OR t.id IN (SELECT value FROM json_each(?3)) ORDER BY t.id",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![Ns::parse(scope), n, serde_json::json!(ids).to_string()],
            tags::tag_from_row,
        )?;
        for tag in rows {
            let tag = tag?;
            let direct = rank(&search_fold(&tag.name), n);
            let best = matched
                .get(&tag.id.0)
                .into_iter()
                .flat_map(|g| g.names.iter().map(|(s, k)| (s, k)))
                .chain(originals.get(&tag.id.0).into_iter().flatten().copied())
                .min_by_key(|(_, key)| rank(key, n));
            let alias = best.filter(|(_, key)| rank(key, n) < direct);
            let score = alias.map_or(direct, |(_, key)| rank(key, n));
            let priority = alias.is_some() && tag.namespace == Ns::Ip;
            suggestions.push((
                (score, !priority, -tag.work_count),
                SearchSuggestion {
                    tag,
                    matched_alias: alias.map(|(name, _)| name.clone()),
                },
            ));
        }
    }
    suggestions.sort_by_key(|(key, _)| *key);
    Ok(SearchAssist {
        suggestions: suggestions
            .into_iter()
            .take(limit as usize)
            .map(|(_, s)| s)
            .collect(),
        related,
    })
}
