use super::*;
use crate::db::{
    repo::{suggestions, tag_aliases, tags, WorkId},
    LibraryDb,
};
use tempfile::TempDir;

fn fixture() -> (TempDir, LibraryDb) {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at)
 VALUES (1,'A','a',1,1),(2,'B','b',1,1),(3,'C','c',1,1)",
        )?;
        Ok(())
    })
    .unwrap();
    let uid = local_import::status(&db).unwrap().library_uid;
    local_import::save(
        &db,
        &uid,
        true,
        false,
        Rules {
            content: local_metadata::Mode::Auto,
            ..Rules::default()
        },
        true,
    )
    .unwrap();
    (tmp, db)
}

const TRIAL: Threshold = Threshold {
    works: 2,
    cooldown_ms: 12,
};

#[test]
fn scope_requires_opt_in_and_changes_revoke_grants() {
    let (_tmp, db) = fixture();
    db.write(|tx| {
        let tag = tags::get_or_create(tx, Ns::Content, "旅行", 0)?.0;
        assert_eq!(load(tx)?.mode, Mode::Learning);
        apply_with(tx, &Command::Favorite { tag, value: true }, 1, TRIAL)?;
        assert!(!can_auto(tx, tag, "content")?);
        for (mode, ns) in [
            (Mode::Manual, "content"),
            (Mode::Learning, "author"),
            (Mode::Curated, "invalid"),
        ] {
            assert!(apply_with(
                tx,
                &Command::Configure {
                    mode,
                    authorized: vec![ns.into()]
                },
                1,
                TRIAL
            )
            .is_err());
        }
        let grant = Command::Configure {
            mode: Mode::Curated,
            authorized: vec!["content".into()],
        };
        apply_with(tx, &grant, 1, TRIAL)?;
        assert!(can_auto(tx, tag, "content")?);
        assert!(!can_auto(tx, tag, "author")?);
        let before = revision(tx)?;
        tx.execute(
            "UPDATE local_options SET rules=json_set(rules,'$.archives',json('true'))",
            [],
        )?;
        assert!(revision(tx)? > before);
        assert!(load(tx)?.authorized.is_empty());
        apply_with(tx, &grant, 1, TRIAL)?;
        tx.execute("UPDATE local_options SET enabled=0", [])?;
        assert!(!can_auto(tx, tag, "content")?);
        assert!(apply_with(tx, &grant, 1, TRIAL).is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn active_only_counts_once_and_rename_merge_reuse_do_not_transfer_preferences() {
    let (tmp, db) = fixture();
    let (tag, token) = db
        .write(|tx| {
            let a = tags::get_or_create(tx, Ns::Content, "甲", 1)?;
            let b = tags::get_or_create(tx, Ns::Content, "乙", 1)?;
            let aid = identity(tx, a.0)?;
            tags::add_manual(tx, WorkId(1), a, 1)?;
            tags::add_manual(tx, WorkId(1), a, 1)?;
            tags::add_manual(tx, WorkId(1), b, 1)?;
            tags::rename(tx, a, "新甲")?;
            assert_eq!(identity(tx, a.0)?, aid);
            tags::merge(tx, a, b)?;
            assert_eq!(manage(tx)?.targets[0].works, 1);
            assert!(prompts(tx, 1, 10, TRIAL)?.is_empty());
            tags::add_manual(tx, WorkId(2), b, 2)?;
            assert_eq!(prompts(tx, 1, 10, TRIAL)?, [b.0]);
            apply_with(tx, &Command::Later { tag: b.0 }, 10, TRIAL)?;
            assert!(prompts(tx, 1, 21, TRIAL)?.is_empty());
            assert_eq!(prompts(tx, 2, 22, TRIAL)?, [b.0]);
            apply_with(tx, &Command::Never { tag: b.0 }, 22, TRIAL)?;
            assert!(prompts(tx, 2, 100, TRIAL)?.is_empty());
            apply_with(
                tx,
                &Command::Favorite {
                    tag: b.0,
                    value: true,
                },
                23,
                TRIAL,
            )?;
            assert!(tags::remove(tx, WorkId(2), b, 23)?);
            assert_eq!(manage(tx)?.targets[0].works, 1);
            assert!(tags::is_vetoed(tx, WorkId(2), b)?);
            Ok((b.0, identity(tx, b.0)?))
        })
        .unwrap();
    drop(db);
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(move |tx| {
        let state = manage(tx)?;
        assert!(state.targets[0].favorite && state.targets[0].silenced);
        assert_eq!(state.targets[0].identity, token);
        tx.execute("DELETE FROM tags WHERE id=?1", [tag])?;
        tx.execute(
            "INSERT INTO tags(id,namespace,name,name_norm,search_key,created_at)
 VALUES(?1,'content','新词','新词','新词',1)",
            [tag],
        )?;
        assert_ne!(identity(tx, tag)?, token);
        assert!(manage(tx)?.targets.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn block_and_ignore_hide_alias_without_destroying_pending_and_manual_can_restore() {
    let (_tmp, db) = fixture();
    db.write(|tx| {
        tag_aliases::upsert(tx, None, "别名", Some((Ns::Content, "摄影")), 1)?;
        tx.execute_batch(
            "INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,
 confidence,origin,created_at,updated_at) VALUES
 (1,1,'content','别名','别名',1,'title',1,1),
 (2,2,'content','摄影','摄影',1,'title',1,1),
 (3,3,'author','摄影','摄影',1,'title',1,1)",
        )?;
        let keys = vec![
            ("content".into(), "摄影".into()),
            ("female".into(), "photo".into()),
        ];
        reject(tx, 1, &keys, None, false, 2)?;
        reject(tx, 2, &keys, None, true, 2)?;
        assert_eq!(suggestions::total(tx)?, 1);
        assert_eq!(suggestions::accept(tx, &[1, 2], 2)?.count, 0);
        assert!(suggestions::for_work(tx, WorkId(1))?.is_empty());
        assert!(suggestions::for_work(tx, WorkId(2))?.is_empty());
        assert_eq!(
            tx.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, i64>(0))?,
            0
        );
        Ok(())
    })
    .unwrap();
    db.read(|c| {
        assert_eq!(suggestions::summary(c)?.total, 1);
        assert_eq!(
            suggestions::list(c, suggestions::Filter::default(), None, 1)?.works[0].work_id,
            WorkId(3)
        );
        Ok(())
    })
    .unwrap();
    db.write(|tx| {
        apply_with(
            tx,
            &Command::Unblock {
                id: manage(tx)?.blocks[0].id,
            },
            3,
            TRIAL,
        )?;
        assert_eq!(suggestions::total(tx)?, 2);
        assert_eq!(suggestions::accept(tx, &[1, 2], 3)?.count, 1);
        let t = tags::get_or_create(tx, Ns::Content, "摄影", 3)?;
        assert!(protect_target(tx, 1, t.0)?);
        tags::add_manual(tx, WorkId(1), t, 4)?;
        assert!(!protect_target(tx, 1, t.0)?);
        assert!(!protected(
            tx,
            1,
            &[("female".into(), "photo".into())],
            None
        )?);
        assert_eq!(manage(tx)?.targets[0].works, 2);
        assert_eq!(suggestions::total(tx)?, 1);
        assert_eq!(
            suggestions::for_work(tx, WorkId(3))?[0].namespace,
            Ns::Author
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn legacy_veto_hidden_except_explicit_accept_and_current_removal_survives_rebuild() {
    let (_tmp, db) = fixture();
    db.write(|tx| {
        let tag = tags::get_or_create(tx, Ns::Author, "合成作家", 1)?;
        tx.execute("INSERT INTO tag_vetoes VALUES (1,?1,2)", [tag])?;
        let pending = "INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,
            confidence,origin,created_at,updated_at)
            VALUES(1,'author','合成作家','合成作家',1,'title',1,1)";
        tx.execute(pending, [])?;
        let id = tx.last_insert_rowid();
        assert_eq!(suggestions::total(tx)?, 0);
        assert!(suggestions::for_work(tx, WorkId(1))?.is_empty());
        assert_eq!(
            suggestions::accept_where(tx, suggestions::Filter::default(), 3)?.count,
            0
        );
        assert!(tags::is_vetoed(tx, WorkId(1), tag)?);
        assert_eq!(suggestions::accept(tx, &[id], 3)?.count, 1);
        assert!(tags::remove(tx, WorkId(1), tag, 4)?);
        tx.execute(pending, [])?;
        let id = tx.last_insert_rowid();
        assert_eq!(suggestions::accept(tx, &[id], 5)?.count, 0);
        assert_eq!(suggestions::accept_non_local(tx, &[id], 5)?.count, 0);
        assert_eq!(
            suggestions::accept_where(tx, suggestions::Filter::default(), 5)?.count,
            0
        );
        let aliases = crate::db::repo::tag_aliases::Aliases::load(tx)?;
        let mut options = suggestions::Generation {
            ip_names: &mut suggestions::ip_names(tx)?,
            aliases: &aliases,
            protection: PendingProtection::library(tx, &aliases)?,
            auto_accept: &[Ns::Author],
            now: 6,
        };
        let items = crate::naming::suggest_with("[合成作家] 合成标题", |name, ip| {
            aliases.get(name, ip)
        });
        assert!(items.iter().any(|item| item.namespace == Ns::Author));
        assert_eq!(
            suggestions::replace(tx, WorkId(1), items, &mut options)?.1,
            0
        );
        assert!(tags::is_vetoed(tx, WorkId(1), tag)?);
        assert!(manage(tx)?.targets.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn decisions_before_tag_creation_follow_renames_even_after_alias_deletion() {
    let (_tmp, db) = fixture();
    db.write(|tx| {
        let keys = [
            ("content".into(), "原名称".into()),
            ("female".into(), "raw".into()),
        ];
        reject(tx, 1, &keys, None, false, 1)?;
        reject(tx, 2, &keys, None, true, 2)?;
        let tag = tags::get_or_create(tx, Ns::Content, "原名称", 3)?;
        tags::rename(tx, tag, "新名称")?;
        tx.execute("DELETE FROM tag_aliases", [])?;
        tx.execute_batch(
            "INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,
             confidence,origin,created_at,updated_at) VALUES
             (1,1,'content','新名称','新名称',1,'local',1,1),
             (2,2,'content','新名称','新名称',1,'local',1,1)",
        )?;
        assert_eq!(suggestions::total(tx)?, 0);
        assert_eq!(suggestions::accept(tx, &[1, 2], 4)?.count, 0);
        apply_with(
            tx,
            &Command::Unblock {
                id: manage(tx)?.blocks[0].id,
            },
            5,
            TRIAL,
        )?;
        assert_eq!(suggestions::accept(tx, &[1, 2], 6)?.works, [WorkId(2)]);
        tags::add_manual(tx, WorkId(1), tag, 7)?;
        assert!(!protected(tx, 1, &keys, Some(tag.0))?);
        assert_eq!(suggestions::total(tx)?, 0);
        Ok(())
    })
    .unwrap();
}

#[test]
fn skip_is_source_scoped_in_online_and_reading_candidates() {
    use crate::{
        local_metadata::{mapping::HistoryIndex, Evidence},
        online::{self, Dictionary, WorkOnlineRef},
        reading_tags::{group, protection},
    };
    let (_tmp, db) = fixture();
    db.write(|tx| {
        let work = WorkId(1);
        let dict = Dictionary::default();
        let raw = ["artist:first", "cosplayer:first"].map(String::from);
        online::set(tx, "cosplayer", "first", "skip", None, 1)?;
        let rules = Rules {
            author: local_metadata::Mode::Pending,
            ..Default::default()
        };
        let inspect = |terms: &[String]| -> Result<_, DbError> {
            let mut inspection = local_metadata::inspect_with_mount(tx, work, &rules, |_| None)?;
            inspection.editions.push(Evidence {
                edition_id: 1,
                revision: "rev".into(),
                source: "test".into(),
                gallery_id: None,
                status: "ok".into(),
                reason: String::new(),
                raw_tags: terms.to_vec(),
            });
            let history = HistoryIndex::for_reading(&inspection);
            let preview = local_metadata::preview_with_history(
                tx,
                &inspection,
                &rules,
                &dict,
                &history,
                false,
            )?;
            let (items, mut excluded) = protection::resolve(tx, work, &preview, &rules)?;
            let candidates = group::merge(&preview.tags, &items, &mut excluded)?;
            Ok(candidates)
        };
        let verify = |expected_id: Option<i64>| -> Result<(), DbError> {
            for terms in [&raw[..], &raw[..1]] {
                let candidates = inspect(terms)?;
                assert_eq!(candidates.len(), 1, "目标 {expected_id:?}, 原词 {terms:?}");
                assert_eq!(candidates[0].raw_tags, ["artist:first"]);
                assert_eq!(candidates[0].target_id, expected_id);
                assert!(!candidates[0]
                    .keys
                    .contains(&("cosplayer".into(), "first".into())));
            }
            assert!(inspect(&raw[1..])?.is_empty());
            Ok(())
        };
        verify(None)?;
        let author = tags::get_or_create(tx, Ns::Author, "first", 1)?;
        tags::add_manual(tx, WorkId(2), author, 1)?;
        verify(Some(author.0))?;
        let reference = WorkOnlineRef {
            provider: "chaika".into(),
            external_id: "2".into(),
            extra_json: None,
            fetched_at: 1,
        };
        assert_eq!(
            online::apply(tx, work, &reference, &raw, &dict, false)?.0,
            1
        );
        let pending = suggestions::for_work(tx, work)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].name, "first");
        assert_eq!(suggestions::accept(tx, &[pending[0].id], 1)?.count, 1);
        assert!(inspect(&raw)?.is_empty());
        assert!(tags::remove(tx, work, author, 2)?);
        assert!(inspect(&raw)?.is_empty());
        tags::add_manual(tx, work, author, 3)?;
        assert!(!tags::is_vetoed(tx, work, author)?);
        Ok(())
    })
    .unwrap();
}
