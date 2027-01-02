//! 只消费同一数据库快照的本地预览。沿用原分类、排序与限额，不重新选择译名。
use super::{policy, Resolved, State};
use crate::{
    db::repo::{normalize, tag_aliases::Aliases, tags::TagNamespace as Ns, WorkId},
    error::DbError,
    local_metadata::{
        self,
        mapping::{self, Key},
        Diff, Mode, Preview, Rules,
    },
    online,
};
use rusqlite::{Connection, OptionalExtension};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct WorkState {
    protected: BTreeSet<Key>,
    pending: BTreeMap<Key, BTreeSet<i64>>,
}

impl WorkState {
    fn load(c: &Connection, work: WorkId, aliases: &Aliases) -> Result<Self, DbError> {
        let mut state = Self::default();
        let mut stmt = c.prepare_cached(
            "SELECT t.namespace,t.name,NULL,NULL FROM work_tags w JOIN tags t ON t.id=w.tag_id WHERE w.work_id=?1
             UNION ALL SELECT t.namespace,t.name,NULL,NULL FROM tag_vetoes v JOIN tags t ON t.id=v.tag_id WHERE v.work_id=?1
             UNION ALL SELECT namespace,name,CASE WHEN state='pending' THEN id END,online_alias
               FROM tag_suggestions WHERE work_id=?1")?;
        let mut rows = stmt.query([work])?;
        while let Some(row) = rows.next()? {
            let n: Ns = row.get(0)?;
            let name: String = row.get(1)?;
            let raw: Option<String> = row.get(3)?;
            let keys = std::iter::once(name)
                .chain(raw)
                .flat_map(|word| policy::name_keys(aliases, n, &word));
            if let Some(id) = row.get::<_, Option<i64>>(2)? {
                for key in keys {
                    state.pending.entry(key).or_default().insert(id);
                }
            } else {
                state.protected.extend(keys);
            }
        }
        Ok(state)
    }

    fn ids(&self, keys: &BTreeSet<Key>) -> Vec<i64> {
        keys.iter()
            .filter_map(|k| self.pending.get(k))
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

fn classify(diff: &Diff, ns: Option<Ns>, rules: &Rules, conflict: bool) -> State {
    if matches!(diff.action.as_str(), "existing" | "blocked")
        || ns.is_some_and(|n| rules.mode(n) == Mode::Skip)
    {
        return State::Hidden;
    }
    if conflict
        || ns.is_none()
        || diff.action == "conflict"
        || (diff.action == "skipped" && !matches!(diff.reason.as_str(), "synonym" | "tag_limit"))
    {
        return State::Clarify;
    }
    if (diff.action == "auto" || diff.reason == "synonym")
        && ns.is_some_and(|n| rules.mode(n) == Mode::Auto)
    {
        State::Eligible
    } else {
        State::Manual
    }
}

fn uncertain(reason: &str) -> bool {
    matches!(
        reason,
        "ambiguous" | "needs_mapping" | "unknown_namespace" | "mapping_changed"
    )
}

pub(super) fn group(item: &Resolved) -> Option<Key> {
    let ns = Ns::parse(&item.namespace)?;
    (!uncertain(&item.reason)).then(|| {
        (
            item.namespace.clone(),
            online::local::preview_key(ns, &item.name),
        )
    })
}

type Resolution = (Vec<Resolved>, Vec<i64>);

/// 每个 Diff 原位返回一项。另列出即使旁文件消失也须从原建议区隐藏的待选编号。
pub(super) fn resolve(
    c: &Connection,
    work: WorkId,
    preview: &Preview,
    rules: &Rules,
) -> Result<Resolution, DbError> {
    let aliases = Aliases::load(c)?;
    let mut state = WorkState::load(c, work, &aliases)?;
    let previous = local_metadata::previous_keys(c, work)?;
    // 本库屏蔽的原词可能已从旁文件消失，保留的映射目标仍须作用于其他来源的旧待选。
    let mappings = mapping::load(c, None)?;
    for (raw, rule) in &mappings {
        if rule.action != mapping::Action::Block {
            continue;
        }
        if let Some(keys) = previous.get(raw) {
            state.protected.extend(keys.iter().cloned());
        }
        if let (Some(n), Some(name)) = (rule.namespace, rule.name.as_deref()) {
            state.protected.extend(policy::name_keys(&aliases, n, name));
        }
    }
    let conflict = preview.editions.iter().any(|e| e.status == "conflict");
    let mut lookup = c.prepare_cached("SELECT id FROM tags WHERE namespace=?1 AND name_norm=?2")?;
    let mut positions = online::TagPositions::default();
    let settings = online::settings(c)?;
    let mut items = Vec::with_capacity(preview.tags.len());
    for d in &preview.tags {
        let raw = mapping::key(&d.raw_tag);
        let ns = Ns::parse(&d.namespace);
        let mut kind = classify(d, ns, rules, conflict);
        // 原预览优先显示“已经待选”，此处仍要识别超过上限的单选项。
        let ranked = !matches!(
            d.reason.as_str(),
            "blocked" | "synonym" | "ambiguous" | "needs_mapping" | "unknown_namespace"
        );
        let limited = ns
            .filter(|_| ranked)
            .is_some_and(|n| !positions.advance(n, &settings).is_empty());
        let mut reason = d.reason.clone();
        if limited && kind >= State::Manual {
            kind = State::Manual;
            reason = "tag_limit".into();
        }
        // 旧来源偏好只跳过自身。同名标签已存在不构成这条原词的目标对照，
        // 否则同名的其他来源会在分组时一同被隐藏。
        if d.reason == "blocked"
            && mappings
                .get(&raw)
                .is_some_and(|r| r.action == mapping::Action::Block && r.name.is_none())
            && !previous.contains_key(&raw)
        {
            items.push(Resolved {
                namespace: String::new(),
                name: d.name.clone(),
                key: raw.1.clone(),
                target_id: None,
                pending_ids: Vec::new(),
                state: State::Hidden,
                reason,
                keys: vec![raw],
            });
            continue;
        }
        let mut keys = previous
            .get(&raw)
            .into_iter()
            .flatten()
            .cloned()
            .collect::<BTreeSet<_>>();
        let source = online::namespace(&raw.0, &raw.1);
        if let Some(n) = source.or(ns.filter(|_| raw.0.is_empty())) {
            keys.extend(policy::name_keys(&aliases, n, &raw.1));
        }
        // 未明确分类或多义时，预览名称只是一种解释，不借它生成目标 ID。
        let uncertain = uncertain(&d.reason);
        let mut target_id = None;
        if let Some(n) = ns.filter(|_| !uncertain) {
            keys.extend(policy::name_keys(&aliases, n, &d.name));
            target_id = lookup
                .query_row(rusqlite::params![n, normalize(&d.name).trim()], |r| {
                    r.get(0)
                })
                .optional()?;
            if d.reason == "blocked"
                || keys.iter().any(|(category, name)| {
                    category != "content" && aliases.get(name, category == "ip") == Some(None)
                })
            {
                state.protected.extend(keys.iter().cloned());
            }
        }
        let pending_ids = state.ids(&keys);
        keys.insert(raw.clone());
        let keys = keys.into_iter().collect::<Vec<_>>();
        if policy::protected(c, work.0, &keys, target_id)? {
            state.protected.extend(keys.iter().cloned());
            kind = State::Hidden;
        }
        if !pending_ids.is_empty() {
            kind = kind.min(State::Manual);
        }
        items.push(Resolved {
            namespace: d.namespace.clone(),
            name: d.name.clone(),
            key: if uncertain { raw.1 } else { d.key.clone() },
            target_id,
            pending_ids,
            state: kind,
            reason,
            keys,
        });
    }
    // 同义原词没有独立额度。主词若被拒绝、超限或仍待人工核实，后来的词不得绕开。
    let mut groups = BTreeMap::new();
    for item in &mut items {
        if item.keys.iter().any(|k| state.protected.contains(k)) {
            item.state = State::Hidden;
        }
        let Some(key) = group(item) else { continue };
        let (status, limited, primary) =
            groups.entry(key).or_insert((State::Eligible, false, false));
        *primary |= item.reason != "synonym";
        *limited |= item.reason == "tag_limit";
        *status = (*status).min(item.state);
    }
    for item in &mut items {
        if let Some((status, limited, primary)) = group(item).and_then(|k| groups.get(&k)) {
            item.state = *status;
            // preserve_previous_keys 可能将主词改回旧目标，余下同义词不能自行取得采纳资格。
            if !primary && item.state > State::Clarify {
                item.state = State::Clarify;
                item.reason = "mapping_changed".into();
                item.target_id = None;
            }
            if *limited && item.state == State::Manual {
                item.reason = "tag_limit".into();
            }
        }
        // 跳过分类仅停止附带来源，保留其他来源的待选入口；屏蔽、否决及正式关联仍在下方排除。
        if Ns::parse(&item.namespace).is_some_and(|ns| rules.mode(ns) == Mode::Skip) {
            item.pending_ids.clear();
        }
    }
    let mut hidden = state.ids(&state.protected);
    hidden.extend(policy::hidden_pending(c, Some(work.0))?);
    for (key, ids) in &state.pending {
        if policy::protected(c, work.0, std::slice::from_ref(key), None)? {
            hidden.extend(ids);
        }
    }
    Ok((items, hidden))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{
        repo::{tag_aliases, tags},
        LibraryDb,
    };
    use crate::local_metadata::Evidence;
    use crate::online::Dictionary;

    fn fixture() -> (tempfile::TempDir, LibraryDb) {
        let tmp = tempfile::tempdir().unwrap();
        let db = LibraryDb::open(tmp.path().join("db")).unwrap();
        db.write(|tx|{
            tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'a','a',0,0)",[])?;
            Ok(())
        }).unwrap();
        (tmp, db)
    }

    fn check(db: &LibraryDb, raw: &[&str], dict: &Dictionary) -> BTreeMap<String, Resolved> {
        let rules = Rules {
            author: Mode::Auto,
            character: Mode::Auto,
            content: Mode::Auto,
            language: Mode::Auto,
            circle: Mode::Skip,
            ..Rules::default()
        };
        db.read(|c| {
            let before = c.total_changes();
            let mut inspection =
                local_metadata::inspect_with_mount(c, WorkId(1), &rules, |_| None)?;
            inspection.editions.push(Evidence {
                edition_id: 1,
                revision: "rev".into(),
                source: "test".into(),
                gallery_id: None,
                status: "ok".into(),
                reason: String::new(),
                raw_tags: raw.iter().map(|r| r.to_string()).collect(),
            });
            let history = mapping::HistoryIndex::for_reading(&inspection);
            let preview = local_metadata::preview_with_history(
                c,
                &inspection,
                &rules,
                dict,
                &history,
                false,
            )?;
            // 本作没有历史以外的证据时，点查与旧预览应完成相同的命名和排序。
            assert_eq!(
                preview,
                local_metadata::preview(c, &inspection, &rules, dict)?
            );
            let (rows, _) = resolve(c, WorkId(1), &preview, &rules)?;
            assert_eq!(before, c.total_changes());
            Ok(preview
                .tags
                .into_iter()
                .map(|d| d.raw_tag)
                .zip(rows)
                .collect())
        })
        .unwrap()
    }

    #[test]
    fn personal_mapping_and_alias_beat_dictionary_without_guessing_ambiguous_targets() {
        let (_tmp, db) = fixture();
        let author = db
            .write(|tx| {
                tags::get_or_create(tx, Ns::Content, "duplicate", 1)?;
                tag_aliases::upsert(tx, None, "nickname", Some((Ns::Content, "自定")), 1)?;
                tags::get_or_create(tx, Ns::Author, "duplicate", 1)
            })
            .unwrap();
        let uid = crate::local_import::status(&db).unwrap().library_uid;
        mapping::save(
            &db,
            &uid,
            vec![mapping::Rule {
                raw_tag: "other:keyword".into(),
                action: mapping::Action::Map,
                namespace: Some(Ns::Author),
                name: Some("duplicate".into()),
            }],
        )
        .unwrap();
        let dict=Dictionary::parse(r#"{"version":6,"data":[{"namespace":"other","data":{"nickname":{"name":"译名"},"keyword":{"name":"译名"}}}]}"#.as_bytes()).unwrap();
        let rows = check(
            &db,
            &[
                "duplicate",
                "artist:duplicate",
                "other:duplicate",
                "other:nickname",
                "other:keyword",
                "group:duplicate",
                "unfamiliar",
            ],
            &dict,
        );
        assert_eq!(rows["duplicate"].state, State::Clarify);
        assert_eq!(rows["duplicate"].target_id, None);
        assert_eq!(rows["unfamiliar"].state, State::Clarify);
        assert_eq!(rows["group:duplicate"].state, State::Hidden);
        assert_eq!(rows["other:nickname"].name, "自定");
        assert_eq!(rows["other:keyword"].target_id, Some(author.0));
        assert_eq!(rows["artist:duplicate"].target_id, Some(author.0));
        assert_ne!(rows["other:duplicate"].target_id, Some(author.0));
    }

    #[test]
    fn reject_or_veto_beats_pending_on_either_side_without_leaking_across_categories() {
        let (_tmp, db) = fixture();
        db.write(|tx|{
            let id=tags::get_or_create(tx,Ns::Content,"最终",1)?;
            tx.execute("INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,?,0)",[id])?;
            tx.execute_batch("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
            VALUES (10,1,'content','原词','原词',1,'filename','rejected',0,0),
            (11,1,'content','译名','译名',1,'online','pending',0,0),
            (12,1,'content','待定','待定',1,'local','pending',0,0);")?;
            Ok(())
        }).unwrap();
        let dict=Dictionary::parse(r#"{"version":6,"data":[{"namespace":"other","data":{"原词":{"name":"译名"},"待定":{"name":"最终"}}}]}"#.as_bytes()).unwrap();
        let rows = check(
            &db,
            &["other:原词", "other:待定", "artist:原词", "artist:最终"],
            &dict,
        );
        assert_eq!(rows["other:原词"].pending_ids, [11]);
        assert_eq!(rows["other:原词"].state, State::Hidden);
        assert_eq!(rows["other:待定"].pending_ids, [12]);
        assert_eq!(rows["other:待定"].state, State::Hidden);
        assert_eq!(rows["artist:原词"].state, State::Eligible);
        assert_eq!(rows["artist:最终"].state, State::Eligible);
    }

    #[test]
    fn scoped_lookup_preserves_ip_variants_online_manual_aliases_and_local_language() {
        let (_tmp, db) = fixture();
        db.write(|tx| {
            tags::get_or_create(tx, Ns::Ip, "Orbit-77", 1)?;
            tags::get_or_create(tx, Ns::Language, "中国語", 1)?;
            online::set(tx, "artist", "Blue", "map", Some((Ns::Content, "蓝天")), 1)?;
            Ok(())
        })
        .unwrap();
        let rows = check(
            &db,
            &["parody:orbit77", "artist:ＢＬＵＥ", "language:chinese"],
            &Dictionary::default(),
        );
        for (raw, name) in [
            ("parody:orbit77", "Orbit-77"),
            ("artist:ＢＬＵＥ", "蓝天"),
            ("language:chinese", "中国語"),
        ] {
            assert_eq!(rows[raw].name, name);
            assert!(rows[raw].target_id.is_some());
        }
    }

    #[test]
    fn old_pending_and_synonyms_at_position_eleven_require_individual_review() {
        let (_tmp, db) = fixture();
        db.write(|tx|{
            tx.execute("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
            VALUES(1,'character','z','z',1,'title',0,0)",[])?;
            tag_aliases::upsert(tx,None,"zz",Some((Ns::Character,"z")),1)?;
            Ok(())
        }).unwrap();
        let mut names = (0..10)
            .map(|i| format!("character:c{i}"))
            .collect::<Vec<_>>();
        names.extend(["character:z".into(), "character:zz".into()]);
        let rows = check(
            &db,
            &names.iter().map(String::as_str).collect::<Vec<_>>(),
            &Dictionary::default(),
        );
        assert_eq!(rows["character:c9"].state, State::Eligible);
        for key in ["character:z", "character:zz"] {
            assert_eq!(rows[key].state, State::Manual);
            assert_eq!(rows[key].reason, "tag_limit");
        }
    }
}
