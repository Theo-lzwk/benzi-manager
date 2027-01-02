//! 按真实保护集合验证短名、长目标与同作去重。只分配小规模合成数据。
use super::*;
use crate::db::repo::{
    suggestions, tag_aliases,
    tags::{self, TagNamespace as Ns},
};

const LIMIT: usize = 128 << 10;
const LONG: usize = 1024;

fn estimate(f: &Fixture, limit: usize) -> Result<usize, DbError> {
    f.index.db.read(|c| {
        let mut b = Budget::limited(limit);
        b.reserve_mappings(c, &|| false)?;
        Ok(b.used())
    })
}

fn write(f: &Fixture, sql: &'static str) {
    f.index
        .db
        .write(move |tx| Ok(tx.execute_batch(sql)?))
        .unwrap();
}

fn target(f: &Fixture, ns: Ns, pattern: &'static str, length: usize) -> i64 {
    f.index
        .db
        .write(move |tx| {
            let name = "a".repeat(length);
            tags::get_or_create(tx, ns, &name, 1)?;
            Ok(tag_aliases::upsert(tx, None, pattern, Some((ns, &name)), 1)?.id)
        })
        .unwrap()
}

fn rejected(current: bool) -> Fixture {
    let f = Fixture::sized(64);
    f.index.db.write(move |tx|{
        tx.execute("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
            SELECT id,id,'content','旧','旧',1,'local',?1,1,1 FROM works", [if current {"pending"} else {"rejected"}])?;
        if current {
            assert_eq!(suggestions::reject(tx,&(1..=64).collect::<Vec<_>>(),2)?,64);
        }
        let rows:i64=tx.query_row("SELECT count(*) FROM reading_denials",[],|r|r.get(0))?;
        assert_eq!(rows,if current {64} else {0});
        Ok(())
    }).unwrap();
    f
}

#[test]
fn current_rejections_retain_each_resolved_name_in_two_sets() {
    let f = rejected(true);
    target(&f, Ns::Content, "旧", LONG);
    let bytes = estimate(&f, usize::MAX).unwrap();
    println!("current={bytes}");
    assert!(bytes >= 2 * 64 * LONG);
    assert!(budget::is_exceeded(&estimate(&f, LIMIT).unwrap_err()));
}

#[test]
fn legacy_rejections_retain_one_copy_and_support_online_aliases() {
    let f = rejected(false);
    target(&f, Ns::Content, "旧", LONG);
    let bytes = estimate(&f, usize::MAX).unwrap();
    println!("legacy={bytes}");
    assert!(bytes >= 64 * LONG);
    write(
        &f,
        "UPDATE tag_suggestions SET name='新',name_norm='新',online_alias='旧'",
    );
    assert!(estimate(&f, usize::MAX).unwrap() >= 64 * LONG);
}

#[test]
fn old_spellings_keep_one_current_label_per_matching_setting() {
    let f = Fixture::sized(2);
    f.index
        .db
        .write(|tx| {
            let name = "a".repeat(LONG);
            let id = tags::get_or_create(tx, Ns::Content, &name, 1)?;
            for i in 0..64 {
                let old = tags::get_or_create(tx, Ns::Content, &format!("旧{i}"), 1)?;
                assert_eq!(tags::rename(tx, old, &name)?.0.id, id);
            }
            for alias in tag_aliases::list(tx)? {
                tag_aliases::delete(tx, alias.id, 2)?;
            }
            Ok(())
        })
        .unwrap();
    let full = estimate(&f, usize::MAX).unwrap();
    write(
        &f,
        "UPDATE settings SET value='0' WHERE key GLOB 'local.renamed.*'",
    );
    let missing = estimate(&f, usize::MAX).unwrap();
    println!("renamed={full} missing={missing}");
    assert!(full >= missing + 64 * LONG);
}

#[test]
fn short_same_work_and_unrelated_targets_do_not_expand_across_works() {
    let f = rejected(true);
    let id = target(&f, Ns::Author, "旧", LONG);
    let other = estimate(&f, LIMIT).unwrap();
    f.index
        .db
        .write(move |tx| tag_aliases::delete(tx, id, 5))
        .unwrap();
    let id = target(&f, Ns::Content, "旧", 3);
    let short = estimate(&f, LIMIT).unwrap();
    f.index
        .db
        .write(move |tx| tag_aliases::delete(tx, id, 7))
        .unwrap();
    target(&f, Ns::Content, "旧", LONG);
    let full = estimate(&f, usize::MAX).unwrap();
    assert!(full >= other + 2 * 64 * LONG);
    assert!(full >= short + 2 * 64 * (LONG - 3));
    // name 和 online_alias 同名。原键、同一目标的现名及 veto 在各自集合内去重。
    write(&f,"UPDATE tag_suggestions SET online_alias=name;
        UPDATE reading_denials SET tag_id=(SELECT id FROM tags WHERE namespace='content' AND length(name)=1024);
        INSERT INTO tag_vetoes(work_id,tag_id,created_at) SELECT work_id,tag_id,1 FROM reading_denials");
    let overlapping = estimate(&f, usize::MAX).unwrap();
    assert!(overlapping.abs_diff(full) < LONG);
    assert_eq!(estimate(&f, overlapping).unwrap(), overlapping);
    assert!(budget::is_exceeded(
        &estimate(&f, overlapping - 1).unwrap_err()
    ));
    println!("other={other} short={short} both={full} overlapping={overlapping}");
}

#[test]
fn present_name_and_veto_keys_resolve_before_pending_is_materialized() {
    let f = Fixture::sized(64);
    target(&f, Ns::Content, "旧", LONG);
    // 模拟历史库中与已有别名同名的词，保留另一项仅有来源前缀的原始否决。
    f.index
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Content, "旧", 1)?;
            tx.execute(
                "INSERT INTO reading_denials(work_id,namespace,key,tag_id)
            SELECT id,'other','来源',?1 FROM works",
                [id],
            )?;
            Ok(())
        })
        .unwrap();
    let active = estimate(&f, usize::MAX).unwrap();
    write(&f, "UPDATE reading_denials SET tag_id=NULL");
    let missing = estimate(&f, usize::MAX).unwrap();
    assert!(active >= missing + 64 * LONG);
    write(
        &f,
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at)
        SELECT w.id,t.id,1 FROM works w JOIN tags t ON t.name='旧'",
    );
    assert_eq!(estimate(&f, usize::MAX).unwrap(), active);
    write(&f, "DELETE FROM reading_denials");
    let veto = estimate(&f, usize::MAX).unwrap();
    assert!(veto > 64 * LONG);
    write(
        &f,
        "DELETE FROM tag_vetoes;
        INSERT INTO reading_denials(work_id,namespace,key,tag_id)
        SELECT w.id,'other','来源',t.id FROM works w JOIN tags t ON length(t.name)=1024",
    );
    let current = estimate(&f, usize::MAX).unwrap();
    assert!(current >= missing + 64 * LONG);
    println!("current_alias={active} missing={missing} veto={veto} direct={current}");
}

#[test]
fn library_blocks_share_names_and_only_load_pending_rows_when_needed() {
    let f = Fixture::sized(64);
    target(&f, Ns::Content, "旧", LONG);
    let plain = estimate(&f, LIMIT).unwrap();
    write(&f,"INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
        SELECT id,'content','待选','待选',1,'local','pending',0,0 FROM works");
    assert_eq!(estimate(&f, LIMIT).unwrap(), plain);
    write(
        &f,
        "INSERT INTO reading_blocks(namespace,key,tag_id)
        SELECT 'content','旧',id FROM tags;
        INSERT INTO reading_block_keys SELECT id,namespace,key FROM reading_blocks",
    );
    let single = estimate(&f, LIMIT).unwrap();
    assert!(single > plain + 64 * 600 + LONG);
    write(
        &f,
        "INSERT INTO reading_blocks(namespace,key,tag_id)
        SELECT 'content','旧',1 FROM works;
        INSERT OR IGNORE INTO reading_block_keys SELECT id,namespace,key FROM reading_blocks",
    );
    assert_eq!(estimate(&f, LIMIT).unwrap(), single);
    write(&f, "UPDATE reading_blocks SET tag_id=NULL");
    assert_eq!(estimate(&f, LIMIT).unwrap(), single);
    write(&f, "UPDATE reading_block_keys SET namespace='author'");
    assert!(estimate(&f, LIMIT).unwrap() + LONG <= single);
    println!("library plain={plain} one_or_many={single}");
}

#[test]
fn over_budget_preserves_rejections_and_shrinking_the_target_allows_retry() {
    let f = rejected(true);
    let id = target(&f, Ns::Content, "旧", LONG);
    target(&f, Ns::Content, "初始", LONG);
    limited(&f, 512 << 10);
    assert_eq!(f.count("初始"), 0);
    assert_eq!(f.count("书 -初始"), 64);
    // 128 KiB 只比较映射。完整查询还持有 64 份 ZIP 证据和关联，前后固定 192 KiB。
    let large = estimate(&f, usize::MAX).unwrap();
    assert!(large > 192 << 10);
    limited(&f, 192 << 10);
    too_many(&f, "书 -初始");
    let before = f.stats();
    too_many(&f, "初始");
    assert_eq!(f.stats(), before);
    assert_eq!(f.count("title:书"), 64);
    {
        let cache = f.index.cache.lock().unwrap();
        assert!(cache.files.is_empty() && cache.fields.is_none() && cache.words.is_empty());
    }
    f.index
        .db
        .write(move |tx| {
            tag_aliases::upsert(tx, Some(id), "旧", Some((Ns::Content, "短")), 10)?;
            Ok(())
        })
        .unwrap();
    let small = estimate(&f, LIMIT).unwrap();
    changed(&f);
    assert_eq!(f.count("初始"), 64);
    let base = f.index.cache.lock().unwrap().budget.used();
    println!("mapping before={large} after={small} files={base}");
    assert!(base + small < 192 << 10);
    let reads = f.stats().0;
    assert_eq!(f.count("书 -初始"), 0);
    assert_eq!(f.stats().0, reads);
    f.index
        .db
        .read(|c| {
            for sql in [
                "SELECT count(*) FROM reading_denials",
                "SELECT count(*) FROM tag_suggestions WHERE state='rejected'",
            ] {
                assert_eq!(c.query_row(sql, [], |r| r.get::<_, usize>(0))?, 64);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn cancelling_denials_or_rejections_never_delivers_an_incomplete_set() {
    let f = rejected(true);
    target(&f, Ns::Content, "旧", LONG);
    for step in [2, 66] {
        let seen = Cell::new(0);
        let attempt = f.index.db.read(|c| {
            let mut b = Budget::default();
            b.reserve_mappings(c, &|| {
                seen.set(seen.get() + 1);
                seen.get() == step
            })?;
            Ok(())
        });
        assert!(matches!(attempt, Err(DbError::Closed)));
        assert_eq!(seen.get(), step);
    }
    assert_eq!(f.count("初始"), 64);
}

#[test]
fn an_explicit_mapping_block_reserves_the_resolved_library_name_once() {
    use local_metadata::mapping::{self, Action, Rule};
    let f = Fixture::sized(2);
    target(&f, Ns::Content, "旧", LONG);
    target(&f, Ns::Content, "初始", LONG);
    let raw = "other:另一词";
    let set = |action, namespace, name| {
        mapping::save(
            &f.index.db,
            &f.uid,
            vec![Rule {
                raw_tag: raw.into(),
                action,
                namespace,
                name,
            }],
        )
        .unwrap();
    };
    set(Action::Map, Some(Ns::Content), Some("旧".into()));
    let open = estimate(&f, LIMIT).unwrap();
    assert_eq!(f.count("初始"), 2);
    set(Action::Block, None, None);
    let blocked = estimate(&f, LIMIT).unwrap();
    assert!(blocked > open + LONG);
    assert_eq!(f.count("初始"), 0);
    set(Action::Clear, None, None);
    assert_eq!(f.count("初始"), 2);
}
