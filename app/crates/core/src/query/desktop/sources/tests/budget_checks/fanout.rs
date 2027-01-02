//! 同一解析键可匹配多个正式标签，历史复制发生在复核作品关联之前。
use super::*;
use crate::db::repo::{
    suggestions::comparison_key,
    tags::{self, TagNamespace as Ns},
    TagId, WorkId,
};

const SMALL: usize = 256 << 10;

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

fn base() -> Fixture {
    let f = Fixture::sized(64);
    let name = "synthetic".repeat(13);
    let raw = format!("parody:{name}");
    let zip = pack(&format!("初始,{raw}"));
    for i in 1..=64 {
        fs::write(f.root.path().join(format!("root/{i}/版本.zip")), &zip).unwrap();
    }
    let rules = Rules {
        archives: true,
        ip: Mode::Auto,
        ..Rules::default()
    };
    let preview = f
        .index
        .db
        .read(|c| {
            let inspection = local_metadata::inspect_with_mount(c, WorkId(1), &rules, |_| {
                Some(f.root.path().into())
            })?;
            local_metadata::preview(c, &inspection, &rules, &Dictionary::default())
        })
        .unwrap();
    f.index.db.write(move |tx| {
        let e = &preview.editions[0];
        let d = preview.tags.iter().find(|t| t.raw_tag == raw).unwrap();
        assert_eq!((&*d.namespace, &*d.key, &*d.action), ("ip", &*name, "auto"));
        let id = tags::get_or_create(tx, Ns::Ip, &name, 1)?;
        tx.execute_batch("INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
            SELECT 1,uid,revision,rules,'full','completed',0,64,'{}' FROM local_options;
            INSERT INTO local_items(batch,work,state) SELECT 1,id,'done' FROM works;")?;
        tx.execute("INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm,active)
            SELECT 1,id,id,?1,1,?2,?3,?4,?5,'parody',?5,1 FROM works",
            params![e.revision, e.source, raw, d.namespace, d.key])?;
        for work in 1..=64 {
            tags::add_manual(tx, WorkId(work), id, 3)?;
        }
        Ok(())
    }).unwrap();
    f
}

fn variants(f: &Fixture, from: i64, end: i64) {
    f.index
        .db
        .write(move |tx| {
            let name = "synthetic".repeat(13);
            for i in from..end {
                let marks: String = (0..6)
                    .map(|j| if (i >> j) & 1 == 1 { '-' } else { '_' })
                    .collect();
                let variant = format!("{}{}{}", &name[..5], marks, &name[5..]);
                assert_eq!(comparison_key(Ns::Ip, &variant), name);
                let id = tags::get_or_create(tx, Ns::Ip, &variant, 4)?;
                assert_eq!(id, TagId(i + 1));
                tags::add_manual(tx, WorkId(i), id, 5)?;
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn actual_matches_charge_every_copy_before_building_and_recover_after_archival() {
    for observed in [false, true] {
        let f = base();
        if observed {
            write(
                &f,
                "UPDATE local_evidence SET ns='',norm=json_array(raw,json_array(ns,norm))",
            );
        }
        let one = estimate(&f, SMALL).unwrap();
        limited(&f, SMALL);
        assert_eq!(f.count("初始"), 64);
        let mut count = 1;
        for ids in [16, 32, 64] {
            variants(&f, count, ids);
            count = ids;
            let bytes = estimate(&f, usize::MAX).unwrap();
            // 仅三段字符串已有 243 B，另有三个 String、三个 i64 和两项标记。
            let copies = 64 * ids as usize;
            println!("observed={observed} one={one} ids={ids} copies={copies} estimate={bytes}");
            assert!(bytes >= copies * (243 + 3 * size_of::<String>() + 3 * size_of::<i64>() + 2));
            assert_eq!(estimate(&f, bytes).unwrap(), bytes);
            for limit in [SMALL, bytes - 1] {
                assert!(budget::is_exceeded(&estimate(&f, limit).unwrap_err()));
            }
        }
        too_many(&f, "书 -初始");
        let stats = f.stats();
        too_many(&f, "初始");
        assert_eq!(f.stats(), stats);
        {
            let cache = f.index.cache.lock().unwrap();
            assert!(cache.fields.is_none() && cache.files.is_empty() && cache.words.is_empty());
        }
        assert_eq!(f.count("title:书"), 64);
        limited(&f, 8 << 20);
        assert_eq!(f.count("初始"), 64);
        assert_eq!(f.count("书 -初始"), 0);
        limited(&f, SMALL);
        too_many(&f, "初始");
        write(&f, "INSERT INTO local_history(batch) VALUES(1)");
        changed(&f);
        assert_eq!(f.count("初始"), 64);
        let reads = f.stats().0;
        assert_eq!(f.count("书 -初始"), 0);
        assert_eq!(f.stats().0, reads);
    }
}

#[test]
fn only_valid_matching_labels_expand_even_when_no_work_is_linked() {
    let f = base();
    variants(&f, 1, 64);
    // 相同键、相同分类、无关联的 ID 也在 build 阶段复制。另一分类和别的键不参与。
    write(&f, "DELETE FROM work_tags");
    let full = estimate(&f, usize::MAX).unwrap();
    assert!(full > SMALL);
    for (invalidate, restore) in [
        ("UPDATE local_evidence SET parser=2", "UPDATE local_evidence SET parser=1"),
        ("UPDATE local_evidence SET revision=''", "UPDATE local_evidence SET revision='r'"),
        ("UPDATE local_batches SET state='undone'", "UPDATE local_batches SET state='completed'"),
        ("UPDATE local_batches SET state='partial_undo'", "UPDATE local_batches SET state='completed'"),
        ("UPDATE editions SET status='missing'", "UPDATE editions SET status='ok'"),
        ("UPDATE roots SET enabled=0","UPDATE roots SET enabled=1"),
        ("UPDATE local_evidence SET edition=work+1","UPDATE local_evidence SET edition=work"),
        ("UPDATE local_evidence SET gallery=1; INSERT INTO work_online_refs(work_id,provider,external_id,fetched_at)
           SELECT id,'eh','2',0 FROM works", "UPDATE work_online_refs SET external_id='1'"),
        ("UPDATE local_evidence SET ns='author'", "UPDATE local_evidence SET ns='ip'"),
        ("UPDATE local_evidence SET norm='其他'", "UPDATE local_evidence SET norm=raw_norm"),
        ("UPDATE local_evidence SET ns='',norm=json_array(raw,null)",
         "UPDATE local_evidence SET ns='ip',norm=raw_norm"),
    ] {
        write(&f, invalidate);
        let reduced = estimate(&f, SMALL).unwrap();
        assert!(reduced < full / 4, "{invalidate}");
        write(&f, restore);
        assert_eq!(estimate(&f, usize::MAX).unwrap(), full, "{restore}");
    }
    write(&f, "UPDATE local_evidence SET ns='',norm='bad'");
    assert!(matches!(
        estimate(&f, SMALL),
        Err(DbError::MigrationHistory)
    ));
    write(&f, "UPDATE local_evidence SET active=0");
    assert!(estimate(&f, SMALL).is_ok());
}

#[test]
fn other_namespaces_use_the_same_comparison_and_separate_raw_keys() {
    let f = base();
    f.index.db.write(|tx| {
        for (ns, names) in [
            (Ns::Language, ["英文","English","英訳"]),
            (Ns::Attribute, ["无修正","無修正","Uncensored"]),
        ] {
            for name in names {
                assert_eq!(comparison_key(ns, name), names[0]);
                tags::get_or_create(tx, ns, name, 1)?;
            }
            tags::get_or_create(tx, Ns::Content, names[0], 1)?;
        }
        tx.execute_batch("UPDATE local_evidence SET ns='language',norm='英文',raw='other:甲';
            UPDATE local_evidence SET ns='',norm=json_array(raw,json_array('attribute','无修正')) WHERE work%2=0")?;
        Ok(())
    }).unwrap();
    let shared = estimate(&f, SMALL).unwrap();
    write(&f, "UPDATE local_evidence SET parser=0");
    let invalid = estimate(&f, SMALL).unwrap();
    assert!(shared - invalid > 64 * 3 * 256);
    write(&f,"UPDATE local_evidence SET parser=1,raw=printf('other:%03d',work);
        UPDATE local_evidence SET norm=json_array(raw,json_array('attribute','无修正')) WHERE ns=''");
    let distinct = estimate(&f, usize::MAX).unwrap();
    assert!(distinct > shared + 62 * 3 * 600);
    write(&f, "UPDATE local_evidence SET ns='content',norm='英文'");
    let one = estimate(&f, usize::MAX).unwrap();
    assert!(distinct > one + 64 * 2 * 600);
    println!(
        "language_attribute shared={shared} distinct={distinct} invalid={invalid} single={one}"
    );
}

#[test]
fn counters_and_decoding_can_stop_without_allocating_the_product() {
    let f = base();
    variants(&f, 1, 64);
    for stop_at in [2, 66] {
        let steps = Cell::new(0);
        let result = f.index.db.read(|c| {
            Budget::default().reserve_mappings(c, &|| {
                steps.set(steps.get() + 1);
                steps.get() == stop_at
            })
        });
        assert!(matches!(result, Err(DbError::Closed)));
        assert_eq!(steps.get(), stop_at);
    }
    write(
        &f,
        "UPDATE local_evidence SET raw=printf('%06000d',1) WHERE work=1;
        UPDATE local_evidence SET parser=0",
    );
    assert!(budget::is_exceeded(&estimate(&f, SMALL).unwrap_err()));
    let peak = estimate(&f, usize::MAX).unwrap();
    assert_eq!(estimate(&f, peak).unwrap(), peak);
    assert!(budget::is_exceeded(&estimate(&f, peak - 1).unwrap_err()));
    write(&f, "UPDATE local_evidence SET raw='other:恢复'");
    assert!(estimate(&f, SMALL).is_ok());
}
