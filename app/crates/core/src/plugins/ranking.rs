use super::{PluginCandidate as Candidate, Value};
use crate::db::repo::normalize;
use std::collections::{HashMap, HashSet};

#[derive(Debug)]
pub struct RankedCandidate {
    pub candidate: Candidate,
    pub page_match: &'static str,
    pub related_providers: Vec<String>,
}

fn richness(c: &Candidate) -> usize {
    [
        !c.title.is_empty(),
        c.title_jpn.is_some(),
        c.page_count.is_some(),
        c.extra_json.is_some(),
        c.language.is_some(),
        c.category.is_some(),
        c.posted_at.is_some(),
    ]
    .into_iter()
    .filter(|b| *b)
    .count()
        + c.tags_preview.len()
}

fn points_to(a: &Candidate, b: &Candidate) -> bool {
    let Some(extra) = a
        .extra_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    else {
        return false;
    };
    let id = &extra["origin_gid"];
    extra["origin_provider"] == b.provider
        && (id == &b.external_id || id.as_u64().is_some_and(|n| n.to_string() == b.external_id))
}

fn compatible(a: &Candidate, b: &Candidate) -> bool {
    let same = |x: &str, y: &str| normalize(x).trim() == normalize(y).trim();
    let conflict = |x: &Option<String>, y: &Option<String>| {
        x.as_deref()
            .zip(y.as_deref())
            .is_some_and(|(x, y)| !x.is_empty() && !y.is_empty() && !same(x, y))
    };
    a.provider != b.provider
        && !a.title.trim().is_empty()
        && same(&a.title, &b.title)
        && !conflict(&a.title_jpn, &b.title_jpn)
        && !conflict(&a.language, &b.language)
        && !a.page_count.zip(b.page_count).is_some_and(|(x, y)| x != y)
        && (points_to(a, b) || points_to(b, a))
}

fn grams(s: &str) -> HashSet<(char, char)> {
    let s = normalize(s);
    let mut chars = s.trim().chars();
    std::iter::once(' ')
        .chain(chars.clone())
        .zip(chars.by_ref().chain(std::iter::once(' ')))
        .collect()
}

/// 只按明确指向和版本一致性折叠来源。相似度仅用于排序。
pub fn rank_candidates(
    input: Vec<Candidate>,
    title: &str,
    pages: Option<u32>,
    priority: &[String],
) -> Vec<RankedCandidate> {
    let mut unique: Vec<Candidate> = Vec::new();
    let mut indexes = HashMap::new();
    for c in input {
        let pos = *indexes
            .entry((c.provider.clone(), c.external_id.clone()))
            .or_insert(unique.len());
        if pos == unique.len() {
            unique.push(c)
        } else if richness(&c) > richness(&unique[pos]) {
            unique[pos] = c
        }
    }
    let order = |c: &Candidate| {
        priority
            .iter()
            .position(|p| *p == c.provider)
            .unwrap_or(usize::MAX)
    };
    unique.sort_by_key(order);
    let mut groups: Vec<RankedCandidate> = Vec::new();
    for c in unique {
        if let Some(group) = groups
            .iter_mut()
            .find(|g| g.related_providers.is_empty() && compatible(&g.candidate, &c))
        {
            group.related_providers.push(c.provider);
            continue;
        }
        let page_match = match pages.zip(c.page_count).map(|(x, y)| x.abs_diff(y)) {
            Some(0) => "exact",
            Some(1..=2) => "near",
            Some(_) => "different",
            None => "unknown",
        };
        groups.push(RankedCandidate {
            candidate: c,
            page_match,
            related_providers: vec![],
        });
    }
    let query = grams(title);
    let similarity = |s: &str| {
        let g = grams(s);
        query.intersection(&g).count() * 100000 / (query.len() + g.len())
    };
    groups.sort_by_cached_key(|g| {
        let c = &g.candidate;
        let score = similarity(&c.title).max(c.title_jpn.as_deref().map_or(0, similarity));
        (
            match g.page_match {
                "exact" => 0,
                "near" => 1,
                _ => 2,
            },
            std::cmp::Reverse(score),
            order(c),
        )
    });
    groups
}
