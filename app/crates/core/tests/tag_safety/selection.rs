use super::*;

#[test]
fn pages_cover_formal_names_aliases_and_multiple_originals_without_guessing() {
    let f = fixture();
    f.sql(
        "INSERT INTO tag_aliases VALUES(1,'出行','出行','content','旅行',1,1);
         INSERT INTO settings VALUES('local.mapping.[\"other\",\"tour\"]',
            '{\"rawTag\":\"other:tour\",\"action\":\"map\",\"namespace\":\"content\",\"name\":\"旅行\"}',1);
         INSERT INTO settings VALUES('local.mapping.[\"other\",\"trip\"]',
            '{\"rawTag\":\"other:trip\",\"action\":\"map\",\"namespace\":\"content\",\"name\":\"旅行\"}',1);
         INSERT INTO settings VALUES('local.mapping.[\"other\",\"unlinked\"]',
            '{\"rawTag\":\"other:unlinked\",\"action\":\"map\",\"namespace\":\"content\",\"name\":\"未建\"}',1);",
    );
    let before = f.revision();
    let first = f.page(None, Some("旅行"), None, 1).unwrap();
    assert_eq!(first.items.len(), 1);
    assert!(first.items[0].matched_name);
    assert_eq!(first.items[0].usage.tag.namespace, Ns::Personal);
    let cursor = first.next.unwrap();
    for (ns, q) in [(Some(Ns::Content), "旅行"), (None, "出行")] {
        assert!(f.page(ns, Some(q), Some(cursor.clone()), 1).is_err());
    }
    let last = f.page(None, Some("旅行"), Some(cursor.clone()), 1).unwrap();
    assert!(last.next.is_none());
    assert_eq!(last.items[0].usage.tag.id, f.tag);
    assert_eq!(last.items[0].raw_tags, ["other:tour", "other:trip"]);
    let alias = f.page(Some(Ns::Content), Some("出行"), None, 1).unwrap();
    assert!(!alias.items[0].matched_name);
    assert_eq!(alias.items[0].matched_aliases, ["出行"]);
    let original = f.page(None, Some("ＴＲＩＰ"), None, 1).unwrap();
    assert_eq!(original.items[0].matched_raw_tags, ["other:trip"]);
    assert_eq!(original.items[0].usage.tag.id, f.tag);
    assert!(f
        .page(Some(Ns::Personal), Some("trip"), None, 10)
        .unwrap()
        .items
        .is_empty());
    assert!(f
        .page(None, Some("unlinked"), None, 10)
        .unwrap()
        .items
        .is_empty());
    assert!(f.page(None, None, None, 0).is_err());
    assert_eq!(f.revision(), before);

    f.sql("INSERT INTO work_tags VALUES(2,2,'manual',1,1,9)");
    assert!(f.page(None, Some("旅行"), Some(cursor), 1).is_err());
    f.sql("UPDATE settings SET value=replace(value,'旅行','其他') WHERE key LIKE '%trip%'");
    let before = f.revision();
    assert!(f.add(&original.items[0].choice, &[1]).is_err());
    assert_eq!(f.revision(), before);
}

#[test]
fn stable_order_and_clamped_page_size_include_last_zero_count_tag() {
    let f = fixture();
    f.db.write(|tx| {
        for id in 0..399 {
            tags::get_or_create(tx, Ns::Content, &format!("样例{id:03}"), 1)?;
        }
        Ok(())
    })
    .unwrap();
    let mut ids = vec![];
    let mut cursor = None;
    for size in [200, 200, 1] {
        let page = f.page(None, None, cursor, 5000).unwrap();
        assert_eq!(page.items.len(), size);
        ids.extend(page.items.into_iter().map(|item| item.usage.tag.id.0));
        cursor = page.next;
    }
    assert!(cursor.is_none());
    assert_eq!(ids, (1..=401).collect::<Vec<_>>());
}

#[test]
fn existing_link_never_creates_and_rechecks_database_generation_label_identity_and_all_works() {
    let f = fixture();
    let choice = f.choice();
    assert!(!choice.matches(f.tag, Ns::Personal, "旅行"));
    assert!(!choice.matches(f.tag, Ns::Content, "新名称"));
    let other = fixture();
    for (db, ids) in [
        (&f, vec![1, 999]),
        (&f, vec![999]),
        (&other, vec![1]),
        (&other, vec![1, 2]),
    ] {
        let before = db.revision();
        assert!(db.add(&choice, &ids).is_err());
        assert_eq!(db.revision(), before);
    }
    for sql in [
        "UPDATE meta SET value='2' WHERE key='data_generation'",
        "UPDATE meta SET value='1' WHERE key='data_generation'; UPDATE tags SET name='改变',name_norm='改变' WHERE id=2",
        "UPDATE tags SET name='旅行',name_norm='旅行',namespace='author' WHERE id=2",
        "DELETE FROM tags WHERE id=2",
        "INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(2,'content','旅行','旅行',3)",
    ] {
        f.sql(sql);
        let before = f.revision();
        for ids in [&[1][..], &[1,2]] {
            assert!(f.add(&choice, ids).is_err(), "{sql}");
            assert_eq!(f.revision(), before);
        }
    }
    let chosen_again = f.choice();
    assert_eq!(
        f.add(&chosen_again, &[2, 1, 1]).unwrap().1,
        [WorkId(1), WorkId(2)]
    );
    assert_eq!(target(&f.db, f.tag).0.work_count, 2);
}

#[test]
fn batch_rolls_back_manual_promotion_veto_and_suggestion_cleanup_then_retries() {
    let f = fixture();
    f.sql("INSERT INTO work_tags VALUES(1,2,'rule',0.5,0,3);
           INSERT INTO tag_vetoes VALUES(2,2,9);
           INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
             VALUES(1,'content','旅行','旅行',0.5,'title','pending',9,9),
                   (2,'content','旅行','旅行',0.5,'title','rejected',9,9);
           CREATE TRIGGER stop_second BEFORE INSERT ON work_tags WHEN NEW.work_id=2
           BEGIN SELECT RAISE(ABORT,'forced rollback'); END;");
    let choice = f.choice();
    assert!(f.add(&choice, &[1, 2]).is_err());
    f.db.read(|c| {
        assert!(c
            .prepare("SELECT 1 FROM work_tags WHERE tag_id=2 AND source='rule' AND confirmed=0")?
            .exists([])?);
        assert!(tags::is_vetoed(c, WorkId(2), f.tag)?);
        assert_eq!(
            c.query_row("SELECT count(*) FROM tag_suggestions", [], |r| r
                .get::<_, u32>(0))?,
            2
        );
        assert!(!c
            .prepare("SELECT 1 FROM reading_choices WHERE tag_id=2")?
            .exists([])?);
        Ok(())
    })
    .unwrap();
    f.sql("DROP TRIGGER stop_second");
    for _ in 0..2 {
        assert_eq!(f.add(&choice, &[2, 1]).unwrap().0.work_count, 2);
    }
    f.db.read(|c| {
        for sql in [
            "SELECT count(*) FROM work_tags WHERE tag_id=2 AND source='manual' AND confirmed=1",
            "SELECT count(*) FROM reading_choices WHERE tag_id=2 AND active=1",
            "SELECT count(*) FROM tags",
        ] {
            assert_eq!(c.query_row(sql, [], |r| r.get::<_, u32>(0))?, 2);
        }
        assert!(!tags::is_vetoed(c, WorkId(2), f.tag)?);
        assert!(!c.prepare("SELECT 1 FROM tag_suggestions")?.exists([])?);
        Ok(())
    })
    .unwrap();
}

#[test]
fn aliases_cannot_be_swapped_or_recreated_while_keeping_the_old_choice() {
    use benzi_core::db::repo::tag_aliases;
    let f = fixture();
    let alias =
        f.db.write(|tx| tag_aliases::upsert(tx, None, "出行", Some((Ns::Content, "旅行")), 1))
            .unwrap();
    let page = f.page(None, Some("出行"), None, 10).unwrap();
    let selected = &page.items[0].choice;
    let id = alias.id;
    f.db.write(move |tx| {
        tag_aliases::delete(tx, id, 2)?;
        tag_aliases::upsert(tx, None, "出行", Some((Ns::Content, "旅行")), 3)?;
        Ok(())
    })
    .unwrap();
    let before = f.revision();
    for ids in [&[1][..], &[1, 2]] {
        assert!(f.add(selected, ids).is_err());
        assert_eq!(f.revision(), before);
    }
    let fresh = f.page(None, Some("出行"), None, 10).unwrap();
    f.sql("UPDATE tag_aliases SET namespace='personal'");
    let before = f.revision();
    assert!(f.add(&fresh.items[0].choice, &[1]).is_err());
    assert_eq!(f.revision(), before);
    let next = f.page(None, Some("出行"), None, 10).unwrap();
    assert_eq!(next.items[0].usage.tag.id, TagId(1));
    assert_eq!(target(&f.db, f.tag).0.work_count, 0);
}

#[test]
fn concurrent_single_and_batch_are_idempotent_and_never_insert_a_duplicate() {
    let f = fixture();
    let choice = f.choice();
    let go = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let single = scope.spawn(|| {
            go.wait();
            f.add(&choice, &[1])
        });
        go.wait();
        f.add(&choice, &[1, 2]).unwrap();
        single.join().unwrap().unwrap();
    });
    f.db.read(|db| {
        for sql in [
            "SELECT count(*) FROM work_tags WHERE tag_id=2 AND source='manual'",
            "SELECT count(*) FROM reading_choices WHERE tag_id=2 AND active=1",
            "SELECT count(*) FROM tags",
        ] {
            assert_eq!(db.query_row(sql, [], |r| r.get::<_, u32>(0))?, 2);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn translation_only_hits_keep_original_keys_and_do_not_guess_or_change_scope() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = fixture();
    let dict = Dictionary::parse(serde_json::json!({
        "version":6,"data":[{"namespace":"other","data":{"trip":{"name":"出游"},"tour":{"name":"出游"}}}]
    }).to_string().as_bytes()).unwrap();
    let rules: Vec<_> = ["other:tour", "other:trip"]
        .into_iter()
        .map(|s| Rule {
            raw_tag: s.into(),
            action: Action::Map,
            namespace: Some(Ns::Content),
            name: Some("旅行".into()),
        })
        .collect();
    mapping::save(&f.db, &f.uid, rules).unwrap();
    let page =
        f.db.read(|db| {
            selections::candidates(
                db,
                selections::Library {
                    uid: f.uid.clone(),
                    generation: 1,
                },
                &dict,
                None,
                Some("出游".into()),
                None,
                200,
            )
        })
        .unwrap();
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert!(!row.matched_name);
    assert_eq!(row.usage.tag.id, f.tag);
    assert_eq!(row.matched_raw_tags, ["other:tour", "other:trip"]);
    assert_eq!(row.matched_translations, ["出游"]);
    assert_eq!(
        f.page(None, Some("出游"), None, 200).unwrap().items.len(),
        0
    );
    let before = f.revision();
    // 不接受把原本基于词典翻译命中的凭据用于另一份词典。
    assert!(f.add(&row.choice, &[1]).is_err());
    assert_eq!(f.revision(), before);
}

#[test]
fn exact_formal_names_precede_hundreds_of_popular_substrings_but_usage_order_does_not_change() {
    let f = fixture();
    let (popular, exact) =
        f.db.write(|tx| {
            let mut popular = Vec::new();
            for i in 0..237 {
                let name = match i {
                    0 => "alpha ねこ".to_owned(),
                    1 => "alpha ネコ".to_owned(),
                    _ => format!("主题Alpha  ネコ {i}"),
                };
                let id = tags::get_or_create(tx, Ns::Content, &name, 1)?;
                tx.execute("INSERT INTO work_tags VALUES(1,?1,'rule',1,1,1)", [id])?;
                popular.push(id);
            }
            let exact = [
                tags::get_or_create(tx, Ns::Content, "ALPHA  ネコ", 2)?,
                tags::get_or_create(tx, Ns::Author, "ＡＬＰＨＡ　 ﾈｺ", 3)?,
            ];
            assert_eq!(
                tags::get_or_create(tx, Ns::Content, " alpha  ﾈｺ ", 4)?,
                exact[0]
            );
            Ok((popular, exact))
        })
        .unwrap();
    let query = "\u{0085}Ａｌｐｈａ　 ﾈｺ　";
    let first = f.page(None, Some(query), None, 200).unwrap();
    assert_eq!(first.items.len(), 200);
    let next = f.page(None, Some(query), first.next, 200).unwrap();
    assert_eq!(next.items.len(), 39);
    assert!(next.next.is_none());
    let items: Vec<_> = first.items.into_iter().chain(next.items).collect();
    assert!(items.iter().all(|row| row.matched_name));
    assert!(items[..2].iter().all(|row| row.matched_exact_name));
    assert!(items[2..].iter().all(|row| !row.matched_exact_name));
    let ids: Vec<_> = items.iter().map(|row| row.usage.tag.id).collect();
    assert_eq!(ids, [exact.as_slice(), &popular].concat());
    assert_eq!(
        f.page(Some(Ns::Author), Some(query), None, 1)
            .unwrap()
            .items[0]
            .usage
            .tag
            .id,
        exact[1]
    );
    // Rust Unicode White_Space 含 U+0085，不含 U+FEFF。保留内部两个空格和假名差异。
    assert!(f
        .page(None, Some("\u{FEFF}ALPHA  ネコ"), None, 10)
        .unwrap()
        .items
        .is_empty());
    let old =
        f.db.read(|db| tags::usage(db, None, Some(query), None, 200))
            .unwrap();
    assert_eq!(
        old.items.iter().map(|item| item.tag.id).collect::<Vec<_>>(),
        popular[..200]
    );
    let last =
        f.db.read(|db| tags::usage(db, None, Some(query), old.next, 200))
            .unwrap();
    assert_eq!(
        last.items
            .iter()
            .map(|item| item.tag.id)
            .collect::<Vec<_>>(),
        [&popular[200..], exact.as_slice()].concat()
    );
}

#[test]
fn changing_an_original_to_a_different_existing_target_never_redirects_a_stale_selection() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = fixture();
    let second =
        f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "漫游", 4))
            .unwrap();
    let map = |name: &str| {
        mapping::save(
            &f.db,
            &f.uid,
            vec![Rule {
                raw_tag: "other:tour".into(),
                action: Action::Map,
                namespace: Some(Ns::Content),
                name: Some(name.into()),
            }],
        )
        .unwrap();
    };
    map("旅行");
    let old = f.page(None, Some("tour"), None, 1).unwrap().items.remove(0);
    assert_eq!(old.usage.tag.id, f.tag);
    map("漫游");
    let before = f.revision();
    assert!(f.add(&old.choice, &[1]).is_err());
    assert!(f.add(&old.choice, &[1, 2]).is_err());
    assert_eq!(f.revision(), before);
    let fresh = f.page(None, Some("tour"), None, 1).unwrap().items.remove(0);
    assert_eq!(fresh.usage.tag.id, second);
    assert_eq!(f.add(&fresh.choice, &[1, 2]).unwrap().0.id, second);
    assert_eq!(target(&f.db, f.tag).0.work_count, 0);
}
