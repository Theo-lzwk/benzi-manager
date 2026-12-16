use benzi_core::{
    db::{
        repo::{
            suggestions, tag_aliases,
            tags::{self, TagNamespace as Ns},
            WorkId,
        },
        LibraryDb,
    },
    online::{self, Dictionary, WorkOnlineRef},
    plugins::{rank_candidates, PluginCandidate as C},
};

#[test]
fn only_explicit_compatible_versions_fold() {
    let a = C {
        provider: "eh".into(),
        external_id: "12".into(),
        page_count: Some(12),
        title: "合成 1 上 前篇".into(),
        language: Some("japanese".into()),
        ..Default::default()
    };
    let b = C {
        provider: "chaika".into(),
        external_id: "31".into(),
        extra_json: Some(r#"{"origin_provider":"eh","origin_gid":"12"}"#.into()),
        ..a.clone()
    };
    let rank = |items| rank_candidates(items, &a.title, Some(12), &["chaika".into(), "eh".into()]);
    let folded = rank(vec![
        a.clone(),
        b.clone(),
        C {
            title: String::new(),
            ..b.clone()
        },
    ]);
    assert_eq!(folded.len(), 1);
    assert_eq!(folded[0].candidate, b);
    assert_eq!(folded[0].related_providers, ["eh"]);
    for title in [
        "合成 2 上 前篇",
        "合成 1 下 前篇",
        "合成 1 上 后篇",
        "合成 1 上 前篇 汉化",
    ] {
        assert_eq!(
            rank(vec![
                a.clone(),
                C {
                    title: title.into(),
                    ..b.clone()
                }
            ])
            .len(),
            2
        );
    }
    for other in [
        C {
            page_count: Some(13),
            ..b.clone()
        },
        C {
            language: Some("chinese".into()),
            ..b.clone()
        },
        C {
            extra_json: None,
            ..b.clone()
        },
    ] {
        assert_eq!(rank(vec![a.clone(), other]).len(), 2)
    }
    let sorted = rank(vec![
        C {
            page_count: Some(16),
            external_id: "5".into(),
            ..a.clone()
        },
        C {
            page_count: Some(10),
            external_id: "6".into(),
            ..a.clone()
        },
        C {
            title: "甲".into(),
            external_id: "7".into(),
            ..a.clone()
        },
        a.clone(),
    ]);
    assert_eq!(
        sorted
            .iter()
            .map(|x| x.candidate.external_id.as_str())
            .collect::<Vec<_>>(),
        ["12", "7", "6", "5"]
    );
}

#[test]
fn preview_is_read_only_and_confirm_is_idempotent() {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'合成','合成',0,0)",
        )?;
        let w = WorkId(1);
        let d = Dictionary::default();
        let id = tags::get_or_create(tx, Ns::Author, "合成作者", 1)?;
        tags::add_manual(tx, w, id, 1)?;
        tag_aliases::upsert(tx, None, "alias", Some((Ns::Author, "合成作者")), 1)?;
        let veto = tags::get_or_create(tx, Ns::Author, "veto", 1)?;
        tx.execute(
            "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,?1,1)",
            [veto],
        )?;
        online::set(tx, "other", "ignored", "skip", None, 1)?;
        online::set(tx, "cosplayer", "first", "skip", None, 1)?;
        let mut r = WorkOnlineRef {
            provider: "chaika".into(),
            external_id: "2".into(),
            extra_json: None,
            fetched_at: 1,
        };
        let raw = [
            "artist:alias",
            "artist:veto",
            "other:ignored",
            "cosplayer:first",
            "artist:first",
            "artist:FIRST",
            "artist:second",
        ]
        .map(String::from);
        let before = tx.total_changes();
        let diff = online::preview(tx, w, &r.provider, &raw, &d)?;
        assert_eq!(tx.total_changes(), before);
        assert_eq!(diff.len(), 5);
        let status = |s: &str| diff.iter().find(|t| t.raw_tag == s).unwrap().status;
        assert_eq!(status("artist:alias"), "existing");
        assert_eq!(status("artist:veto"), "rejected");
        assert_eq!(status("other:ignored"), "skipped");
        assert_eq!(status("artist:first"), "new");
        assert_eq!(online::apply(tx, w, &r, &raw[..6], &d, false)?.0, 1);
        let pending = suggestions::for_work(tx, w)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].name, "first");
        assert_eq!(pending[0].source_provider.as_deref(), Some("chaika"));
        assert_eq!(
            online::preview(tx, w, "hitomi", &raw[4..5], &d)?[0].status,
            "pending"
        );
        for p in ["chaika", "hitomi"] {
            r.provider = p.into();
            assert_eq!(online::apply(tx, w, &r, &raw[..6], &d, false)?.0, 0);
        }
        suggestions::reject(tx, &[pending[0].id], 2)?;
        assert_eq!(
            online::preview(tx, w, "eh", &raw[4..5], &d)?[0].status,
            "rejected"
        );
        assert_eq!(online::apply(tx, w, &r, &raw[..6], &d, false)?.0, 0);
        assert!(suggestions::for_work(tx, w)?.is_empty());
        assert_eq!(online::list_work_refs(tx, w)?.len(), 2);
        Ok(())
    })
    .unwrap();
}

#[test]
fn legacy_import_keeps_its_default_limit_on_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'合成','合成',0,0)",
        )?;
        let mut opts = online::settings(tx)?;
        opts.enabled = true;
        opts.content_limit = 5;
        online::save_settings(tx, &opts, 1)?;
        let work = WorkId(1);
        let gallery = online::Gallery {
            gid: 123,
            token: "abcdef1234".into(),
        };
        let tags = ["a", "b", "c", "d", "e", "f"].map(|letter| format!("other:synthetic {letter}"));
        let dict = Dictionary::default();
        online::import(tx, work, &gallery, &tags, &dict, 1)?;
        online::import(tx, work, &gallery, &tags, &dict, 2)?;
        let pending = suggestions::for_work(tx, work)?;
        assert_eq!(pending.len(), 5);
        assert!(!pending.iter().any(|item| item.name == "synthetic f"));
        Ok(())
    })
    .unwrap();
}
