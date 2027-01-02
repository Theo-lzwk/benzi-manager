use super::{digest, mapping, Action, Candidate, DbError, Resolved, State};
use crate::local_metadata::Diff;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq, PartialOrd, Ord, Serialize)]
enum Identity {
    Existing(i64),
    New(mapping::Key),
    Raw(mapping::Key),
}

fn identity(item: &Resolved, raw: &str) -> Identity {
    if let Some(id) = item.target_id {
        Identity::Existing(id)
    } else if let Some(key) = super::protection::group(item).filter(|_| !item.key.is_empty()) {
        // 版本冲突只限制操作。沿用保护阶段的目标键，避免同一建议被拆到多行。
        Identity::New(key)
    } else {
        Identity::Raw(mapping::key(raw))
    }
}

pub(super) fn merge(
    diffs: &[Diff],
    resolved: &[Resolved],
    excluded: &mut Vec<i64>,
) -> Result<Vec<Candidate>, DbError> {
    if diffs.len() != resolved.len() {
        return Err(DbError::InvalidArgument("候选证据不完整"));
    }
    let mut groups = BTreeMap::new();
    for (diff, item) in diffs.iter().zip(resolved) {
        groups
            .entry(identity(item, &diff.raw_tag))
            .or_insert_with(Vec::new)
            .push((diff, item));
        excluded.extend(&item.pending_ids);
    }
    excluded.sort_unstable();
    excluded.dedup();
    let mut result = Vec::new();
    for (key, group) in groups {
        let Some((_, primary)) = group
            .iter()
            .min_by_key(|(_, r)| (r.state, r.reason == "synonym"))
        else {
            continue;
        };
        let mut actions = match primary.state {
            State::Hidden => continue,
            State::Clarify => vec![Action::Clarify],
            State::Manual | State::Eligible => vec![Action::Add, Action::AddAndFavorite],
        };
        actions.extend([Action::Ignore, Action::Block]);
        let mut raw_tags = BTreeSet::new();
        let mut edition_ids = BTreeSet::new();
        let mut pending_ids = BTreeSet::new();
        for (diff, item) in &group {
            raw_tags.insert(diff.raw_tag.clone());
            edition_ids.extend(diff.edition_ids.iter().copied());
            pending_ids.extend(item.pending_ids.iter().copied());
        }
        let mut keys = group
            .iter()
            .flat_map(|(_, r)| r.keys.iter().cloned())
            .collect::<BTreeSet<_>>();
        let source = raw_tags.first().map(|raw| mapping::key(raw));
        if let Some(k) = &source {
            keys.remove(k);
        }
        result.push(Candidate {
            id: digest(&key)?,
            keys: source.into_iter().chain(keys).collect(),
            namespace: primary.namespace.clone(),
            name: primary.name.clone(),
            key: primary.key.clone(),
            target_id: primary.target_id,
            raw_tags: raw_tags.into_iter().collect(),
            edition_ids: edition_ids.into_iter().collect(),
            pending_ids: pending_ids.into_iter().collect(),
            state: primary.state,
            reason: primary.reason.clone(),
            actions,
            single_only: group.iter().any(|(_, item)| item.reason == "tag_limit"),
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(raw: &str, target: Option<i64>, state: State, reason: &str) -> (Diff, Resolved) {
        let diff = Diff {
            namespace: "content".into(),
            name: "旅行".into(),
            key: "旅行".into(),
            raw_tag: raw.into(),
            action: String::new(),
            reason: reason.into(),
            edition_ids: vec![2, 3],
        };
        let resolved = Resolved {
            namespace: diff.namespace.clone(),
            name: diff.name.clone(),
            key: diff.key.clone(),
            target_id: target,
            pending_ids: vec![],
            state,
            reason: reason.into(),
            keys: vec![],
        };
        (diff, resolved)
    }

    #[test]
    fn merge_keeps_all_evidence_and_stricter_action() {
        let (mut a, mut x) = pair("other:travel", Some(3), State::Eligible, "synonym");
        let (b, mut y) = pair("other:journey", Some(3), State::Manual, "tag_limit");
        a.edition_ids = vec![1, 2];
        x.pending_ids = vec![8];
        y.pending_ids = vec![7, 8];
        let mut excluded = vec![10];
        let merged = merge(&[a, b], &[x, y], &mut excluded).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].state, State::Manual);
        assert!(merged[0].single_only);
        assert_eq!(merged[0].edition_ids, [1, 2, 3]);
        assert_eq!(merged[0].pending_ids, [7, 8]);
        assert_eq!(merged[0].raw_tags, ["other:journey", "other:travel"]);
        assert_eq!(excluded, [7, 8, 10]);
    }

    #[test]
    fn version_conflict_keeps_identity_and_one_pending_without_allowing_add() {
        for reason in ["check_evidence", "already_pending"] {
            let (mut a, mut x) = pair("other:travel", None, State::Clarify, reason);
            let (b, mut y) = pair("other:journey", None, State::Clarify, "synonym");
            a.edition_ids = vec![1];
            if reason == "already_pending" {
                x.pending_ids.push(7);
                y.pending_ids.push(7);
            }
            let expected = x.pending_ids.clone();
            let mut excluded = vec![];
            let rows = merge(&[a, b], &[x, y], &mut excluded).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].raw_tags, ["other:journey", "other:travel"]);
            assert_eq!(rows[0].edition_ids, [1, 2, 3]);
            assert_eq!(rows[0].pending_ids, expected);
            assert_eq!(excluded, expected);
            assert_eq!(rows[0].state, State::Clarify);
            assert_eq!(
                rows[0].actions,
                [Action::Clarify, Action::Ignore, Action::Block]
            );
        }
    }

    #[test]
    fn uncertain_mapping_and_other_category_remain_distinct_from_known_target() {
        let (a, x) = pair("other:travel", None, State::Clarify, "check_evidence");
        let (b, y) = pair("other:journey", None, State::Clarify, "mapping_changed");
        let (mut c, mut z) = pair("artist:travel", None, State::Clarify, "check_evidence");
        c.namespace = "author".into();
        z.namespace = c.namespace.clone();
        let rows = merge(&[a, b, c], &[x, y, z], &mut vec![]).unwrap();
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn clarify_keys_include_source_and_do_not_merge_on_translation() {
        let (a, x) = pair("unknown:Travel", None, State::Clarify, "needs_mapping");
        let (b, y) = pair("unknown:travel", None, State::Clarify, "needs_mapping");
        let (c, z) = pair("other:travel", None, State::Clarify, "ambiguous");
        let rows = merge(&[a, b, c], &[x, y, z], &mut vec![]).unwrap();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0].id, rows[1].id);
        assert!(rows.iter().all(|c| !c.actions.contains(&Action::Add)));
    }

    #[test]
    fn hidden_target_suppresses_synonyms_and_evidence_mismatch_fails_closed() {
        let (a, x) = pair("other:travel", Some(1), State::Eligible, "");
        let (b, y) = pair("other:journey", Some(1), State::Hidden, "blocked");
        assert!(merge(std::slice::from_ref(&a), &[], &mut vec![]).is_err());
        assert!(merge(&[a, b], &[x, y], &mut vec![]).unwrap().is_empty());
    }
}
