//! 保护按作品读取旧证据，活动项和归档项的常驻、构建峰值不能混为一项。
use super::*;
use crate::db::repo::WorkId;

fn write(f: &Fixture, sql: &'static str) {
    f.index
        .db
        .write(move |tx| Ok(tx.execute_batch(sql)?))
        .unwrap();
}

fn create(f: &Fixture, count: i64) {
    f.index.db.write(move |tx| {
        tx.execute("WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<?1)
            INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
            SELECT i,uid,1,'{}','full','completed',0,1,'{}' FROM local_options CROSS JOIN ids", [count])?;
        tx.execute_batch("INSERT INTO local_items(batch,work,state) SELECT id,1,'done' FROM local_batches;
            INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm,active)
            SELECT id,1,1,printf('old%d',id),1,'xml',
                CASE WHEN id=1 THEN 'other:初始' ELSE printf('other:历史%d',id) END,
                'content','历史目标','other',CASE WHEN id=1 THEN '初始' ELSE printf('历史%d',id) END,
                CASE WHEN id%2=0 THEN -1 ELSE 0 END FROM local_batches;
            INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'content','历史目标','历史目标',0)")?;
        Ok(())
    }).unwrap();
}

fn measured(f: &Fixture) -> (usize, usize) {
    f.index
        .db
        .read(|c| {
            let mut b = Budget::default();
            b.reserve_mappings(c, &|| false)?;
            let mappings = b.used();
            b.reset();
            b.reserve_prior(c, WorkId(1))?;
            Ok((mappings, b.used()))
        })
        .unwrap()
}

#[test]
fn inactive_history_only_counts_when_used_and_cannot_return_partial_hits() {
    let f = Fixture::sized(3);
    create(&f, 192);
    write(
        &f,
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(2,1,1)",
    );
    let (ordinary, prior) = measured(&f);
    assert!(ordinary < 8192 && prior > 100_000);
    limited(&f, 8192);
    assert_eq!(f.count("初始"), 3); // 否决属于另一本，没有加载这份历史
    write(
        &f,
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,1,1)",
    );
    too_many(&f, "初始");
    let stats = f.stats();
    too_many(&f, "书 -初始");
    assert_eq!(f.stats(), stats);
    assert_eq!(f.count("title:书"), 3);
    assert!(f.index.cache.lock().unwrap().words.is_empty());
    limited(&f, 256 << 10);
    assert_eq!(f.count("初始"), 2);
    assert_eq!(f.count("书 -初始"), 1);
    write(&f, "UPDATE local_evidence SET active=1");
    let (active, same) = measured(&f);
    assert!(active + prior > 256 << 10 && same == prior);
    too_many(&f, "初始"); // 活动历史的常驻索引和逐作保护读表在构建期同时存在
    write(
        &f,
        "INSERT INTO local_history(batch) SELECT id FROM local_batches",
    );
    let (archived, same) = measured(&f);
    assert!(archived < 8192 && same == prior);
    changed(&f);
    assert_eq!(f.count("初始"), 2);
    println!(
        "inactive=192 mappings={ordinary} prior={prior} active={active} archived={archived} bytes"
    );
}

#[test]
fn archived_renames_are_budgeted_and_the_actual_previous_target_is_hidden() {
    let f = Fixture::sized(3);
    create(&f, 1);
    write(
        &f,
        "INSERT INTO local_history(batch) VALUES(1);
        INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,1,1)",
    );
    let (_, before) = measured(&f);
    assert_eq!(f.count("初始"), 2);
    write(&f,"INSERT INTO local_history_targets(batch,work,edition,ns,norm,target_ns,target_norm,archived_batch)
        VALUES(1,1,1,'content','历史目标','content',printf('%02000d',1),1)");
    let (_, after) = measured(&f);
    assert!(after > before + 8192);
    limited(&f, 8192);
    too_many(&f, "初始");
    limited(&f, 32 << 10);
    assert_eq!(f.count("初始"), 3);
    write(
        &f,
        "UPDATE local_history_targets SET target_norm='历史目标'",
    );
    assert_eq!(f.count("初始"), 2);
    println!("single prior before={before} renamed={after} bytes");
}

#[test]
fn old_targets_occupy_a_temporary_peak_and_derived_keys_live_across_works() {
    let f = Fixture::sized(3);
    create(&f, 24);
    write(&f,"INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,1,1);
        INSERT INTO local_items(batch,work,state) SELECT id,2,'done' FROM local_batches;
        INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm,active)
        SELECT batch,2,2,revision,parser,source,raw,ns,norm,raw_ns,raw_norm,active FROM local_evidence WHERE work=1");
    let (mapping, prior) = measured(&f);
    let threshold = |expected| {
        let (mut low, mut high) = (8192, 128 << 10);
        while high - low > 1 {
            let next = (low + high) / 2;
            limited(&f, next);
            match f.try_count("初始") {
                Ok(result) => {
                    assert_eq!(result, expected);
                    high = next;
                }
                Err(e) if budget::is_exceeded(&e) => low = next,
                _ => panic!("必须得到完整结果或明确超限"),
            }
        }
        limited(&f, low);
        too_many(&f, "初始");
        limited(&f, high);
        assert_eq!(f.count("初始"), expected);
        high
    };
    let one = threshold(2);
    assert!(one >= prior + mapping + 24 * 192);
    write(
        &f,
        "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(2,1,1)",
    );
    let two = threshold(1);
    let extra = two - one - (measured(&f).0 - mapping);
    assert!((24 * 192..prior).contains(&extra));
    println!(
        "per_work=24 prior={prior} derived={extra} one_work_peak={one} two_work_peak={two} bytes"
    );
}
