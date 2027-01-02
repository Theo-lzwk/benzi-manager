//! 真实偏好写入、来源分类、孤立与不完整的原词证据。
use super::*;
use benzi_core::{local_metadata::mapping, online};
use serde_json::json;

fn choice(f: &Fixture, dict: &Dictionary, id: TagId) -> selections::Choice {
    let library = selections::Library {
        uid: f.uid.clone(),
        generation: 1,
    };
    f.db.read(|c| selections::candidates(c, library, dict, None, None, None, 20))
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.usage.tag.id == id)
        .unwrap()
        .choice
}

fn dictionary(source: &str, word: &str, name: &str) -> Dictionary {
    Dictionary::parse(
        json!({
            "version": 6, "data": [{"namespace": source, "data": {(word): {"name": name}}}]
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap()
}

#[test]
fn dictionaries_compare_actual_entries_including_empty_names_and_versions() {
    let original = dictionary("other", "a", "");
    assert!(original.same_contents(&dictionary("other", "a", "")));
    assert!(!original.same_contents(&dictionary("other", "b", "")));
    assert!(!original.same_contents(&dictionary("other", "a", "甲")));
    assert!(!original.same_contents(&dictionary("female", "a", "")));
    let mut later = dictionary("other", "a", "");
    later.version = 7;
    assert!(!original.same_contents(&later));
}

fn assert_retained(
    f: &Fixture,
    id: TagId,
    dict: Dictionary,
    selected: selections::Choice,
    plan: Preview,
) {
    let original = target(&f.db, id);
    let snapshot = f.revision();
    // 刚选中、真正重新选中两种情形都要在预检拦截。旧预检不允许越过提交复验。
    for pick in [selected, choice(f, &dict, id)] {
        let result = f.db.read(|c| deletion::preview(c, &dict, pick));
        assert!(matches!(result, Err(DbError::Conflict(_))));
        assert_eq!(f.revision(), snapshot);
    }
    let result = f.db.write(move |tx| deletion::delete(tx, &dict, plan));
    assert!(matches!(result, Err(DbError::Conflict(_))));
    assert_eq!(f.revision(), snapshot);
    assert_eq!(target(&f.db, id), original);
}

#[test]
fn special_source_categories_keep_blocked_targets_before_and_after_selection_or_preview() {
    for (source, word, name, other) in [
        ("parody", "original", "原创", Ns::Ip),
        ("parody", "ＯＲＩＧＩＮＡＬ", "原创", Ns::Ip),
        ("language", "translated", "译本", Ns::Language),
        ("language", "rewrite", "重新编排", Ns::Language),
        ("language", "speechless", "留白", Ns::Language),
        ("language", "text cleaned", "清除文字", Ns::Language),
    ] {
        for verb in ["skip", "add"] {
            let f = fixture();
            let (id, unrelated) =
                f.db.write(move |tx| {
                    Ok((
                        tags::get_or_create(tx, Ns::Attribute, name, 3)?,
                        tags::get_or_create(tx, other, name, 4)?,
                    ))
                })
                .unwrap();
            let dict = if source == "language" {
                dictionary(source, word, name)
            } else {
                Dictionary::default()
            };
            let selected = choice(&f, &dict, id);
            let plan =
                f.db.read(|c| deletion::preview(c, &dict, selected.clone()))
                    .unwrap();
            f.db.write(move |tx| online::set(tx, source, word, verb, None, 6))
                .unwrap();
            let list =
                serde_json::to_value(mapping::vocabulary(&f.db, &f.uid, &dict).unwrap()).unwrap();
            assert_eq!(list["rows"][0]["target"]["id"], id.0, "{source}:{word}");
            if verb == "skip" {
                assert_eq!(list["rows"][0]["status"], "blocked");
            }
            assert_retained(&f, id, dict, selected, plan);
            let same_dict = if source == "language" {
                dictionary(source, word, name)
            } else {
                Dictionary::default()
            };
            let control = choice(&f, &same_dict, unrelated);
            let free =
                f.db.read(|c| deletion::preview(c, &same_dict, control))
                    .unwrap();
            f.db.write(move |tx| deletion::delete(tx, &same_dict, free))
                .unwrap();
            assert!(f.db.read(|c| tags::get(c, unrelated)).is_err());
            assert_eq!(target(&f.db, id).0.name, name);
        }
    }
}

#[test]
fn old_preferences_hidden_history_and_raw_reading_evidence_keep_special_targets() {
    for sql in [
        "INSERT INTO online_tag_prefs VALUES('parody','ＯＲＩＧＩＮＡＬ','skip')".to_owned(),
        "INSERT INTO online_tag_prefs VALUES('parody','original','favorite')".to_owned(),
        "INSERT INTO reading_denials(work_id,namespace,key) VALUES(1,'parody','original')".to_owned(),
        "INSERT INTO reading_blocks(namespace,key) VALUES('parody','original')".to_owned(),
        format!("{BATCH} INSERT INTO local_evidence VALUES(1,2,3,'x',1,'file',NULL,'parody:original','content','其他',0,'parody','original')"),
    ] {
        let f = fixture();
        let id = f.db.write(|tx| tags::get_or_create(tx, Ns::Attribute, "原创", 1)).unwrap();
        let dict = Dictionary::default();
        let selected = choice(&f, &dict, id);
        let plan = f.preview(selected.clone()).unwrap();
        f.sql(&sql);
        assert_retained(&f, id, dict, selected, plan);
    }
}

#[test]
fn canonical_synonyms_and_local_formal_prefixes_remain_protected() {
    for word in ["chinese", "ＣＨＩＮＥＳＥ"] {
        let f = fixture();
        let id =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Language, "中文", 1))
                .unwrap();
        let dict = Dictionary::default();
        let selected = choice(&f, &dict, id);
        let plan = f.preview(selected.clone()).unwrap();
        f.db.write(move |tx| online::set(tx, "language", word, "skip", None, 8))
            .unwrap();
        let list =
            serde_json::to_value(mapping::vocabulary(&f.db, &f.uid, &dict).unwrap()).unwrap();
        assert_eq!(list["rows"][0]["target"]["id"], id.0);
        assert_retained(&f, id, dict, selected, plan);
    }
    blocks(
        r#"INSERT INTO settings VALUES('local.mapping.["content","旅行"]','{"rawTag":"content:旅行","action":"block","namespace":null,"name":null}',0)"#,
        "原词",
    );
}

#[test]
fn ambiguous_dictionary_candidates_are_preserved_without_guessing_the_target() {
    let f = fixture();
    let other =
        f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "远足", 7))
            .unwrap();
    let dict = || {
        Dictionary::parse(
            json!({
                "version": 6, "data": [{"namespace": "other", "data": {
                    "Travel":{"name":"旅行"}, "ＴＲＡＶＥＬ":{"name":"远足"}
                }}]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap()
    };
    let a = f.choice();
    let b = choice(&f, &dict(), other);
    let p = f.preview(a.clone()).unwrap();
    let q = f.preview(b.clone()).unwrap();
    f.db.write(|tx| online::set(tx, "other", "travel", "skip", None, 3))
        .unwrap();
    let rows = serde_json::to_value(mapping::vocabulary(&f.db, &f.uid, &dict()).unwrap()).unwrap();
    assert_eq!(rows["rows"][0]["status"], "blocked");
    assert!(rows["rows"][0]["target"].is_null());
    assert_eq!(rows["rows"][0]["candidates"].as_array().unwrap().len(), 2);
    assert_retained(&f, f.tag, dict(), a, p);
    assert_retained(&f, other, dict(), b, q);
}
