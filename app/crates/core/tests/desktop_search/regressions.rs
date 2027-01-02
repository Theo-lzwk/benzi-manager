//! 授权期间没有查询时的取证边界，以及有确定目标、尚无正式标签的同组名字。
use super::*;
use benzi_core::watch::{WatchBatch, WatchScope};
use std::cell::Cell;

fn read_count(s: &Shelf, text: &str, expected: &[i64]) -> usize {
    let opens = Cell::new(0);
    let ids = s
        .index
        .read(
            [text],
            || s.mount(),
            |p| {
                opens.set(opens.get() + 1);
                s.serial(p)
            },
            || false,
            |view| view.list(&query(text), true),
        )
        .unwrap();
    assert_eq!(ids.into_iter().map(|id| id.0).collect::<Vec<_>>(), expected);
    opens.get()
}

fn replace_in_place(s: &Shelf) {
    for (i, path) in [
        s.sidecar(),
        s.root().join("乙.zip"),
        s.root().join("丙.cbz"),
    ]
    .iter()
    .enumerate()
    {
        let old = fs::metadata(path).unwrap();
        let modified = old.modified().unwrap();
        let bytes = if i == 0 {
            xml("other:火山").into_bytes()
        } else {
            archive("other:火山")
        };
        fs::write(path, bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let new = fs::metadata(path).unwrap();
        assert_eq!(new.len(), old.len());
        assert_eq!(new.modified().unwrap(), modified);
    }
}

#[test]
fn no_query_between_disable_and_reenable_cannot_bridge_the_gap() {
    for (enabled, inactive) in [
        (false, rules()),
        (
            true,
            Rules {
                content: Mode::Skip,
                ..rules()
            },
        ),
        (
            true,
            Rules {
                archives: false,
                ..rules()
            },
        ),
    ] {
        for scope in [
            None,
            Some(WatchScope::Directories(vec!["目录".into()])),
            Some(WatchScope::Directories(vec![String::new()])),
            Some(WatchScope::Overflow),
            Some(WatchScope::Terminated),
        ] {
            let s = Shelf::new("other:美食");
            assert_eq!(read_count(&s, "美食", &[1, 2, 3]), 3);
            s.configure(enabled, inactive.clone());
            replace_in_place(&s);
            if let Some(scope) = scope {
                s.index.changed(&WatchBatch {
                    root_id: RootId(1),
                    scope,
                });
            }
            s.configure(true, rules());
            assert_eq!(read_count(&s, "美食", &[]), 3);
            assert_eq!(read_count(&s, "火山", &[1, 2, 3]), 0);
            assert_eq!(s.ids("火山 -美食"), [1, 2, 3]);
            assert!(s.ids("-火山").is_empty());
        }
    }
}

#[test]
fn unchanged_rules_one_step_at_a_time_keep_files_but_gaps_and_rollback_rebuild() {
    let s = Shelf::new("other:美食");
    let revision = || {
        s.db.read(|c| {
            Ok(c.query_row("SELECT revision FROM local_options", [], |r| {
                r.get::<_, i64>(0)
            })?)
        })
        .unwrap()
    };
    let start = revision();
    assert_eq!(read_count(&s, "美食", &[1, 2, 3]), 3);
    s.notes(Some("随笔"));
    assert_eq!(read_count(&s, "美食 随笔", &[1]), 0);
    local_import::save(&s.db, &s.uid, true, true, rules(), true).unwrap();
    assert_eq!(revision(), start + 1);
    assert_eq!(read_count(&s, "美食", &[1, 2, 3]), 0);
    s.map(Action::Map, Some("餐桌"));
    assert_eq!(revision(), start + 2);
    assert_eq!(read_count(&s, "餐桌", &[1, 2, 3]), 0);
    s.map(Action::Map, Some("厨房"));
    s.map(Action::Map, Some("厨具"));
    assert_eq!(revision(), start + 4);
    assert_eq!(read_count(&s, "厨具", &[1, 2, 3]), 3);
    assert_eq!(read_count(&s, "餐桌", &[]), 0);
    s.sql("UPDATE editions SET fp=zeroblob(16),fp_algo=1 WHERE id=3");
    assert_eq!(read_count(&s, "厨具", &[1, 2, 3]), 1);
    // 人工构造回退时，同版号以外的较小值绝不能当作连续授权。
    replace_in_place(&s);
    s.sql("UPDATE local_options SET revision=revision-1 WHERE singleton=1");
    assert_eq!(read_count(&s, "厨具", &[]), 3);
    assert_eq!(read_count(&s, "火山", &[1, 2, 3]), 0);
}

fn aliases(s: &Shelf) {
    s.db.write(|tx| {
        tag_aliases::upsert(tx, None, "食物小传", Some((Ns::Content, "餐桌")), 1)?;
        tag_aliases::upsert(tx, None, "书房小传", Some((Ns::Author, "餐桌")), 2)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn same_group_aliases_and_partial_terms_follow_only_resolved_targets_with_or_without_id() {
    let s = Shelf::new("other:美食,other:美食");
    s.map(Action::Map, Some("餐桌"));
    aliases(&s);
    let verify = || {
        for word in ["餐桌", "食物小传", "食物", "物小"] {
            assert_eq!(s.ids(word), [1, 2, 3]);
            assert!(s.ids(&format!("-{word}")).is_empty());
            assert!(s.search(query(word), false).is_empty());
            assert!(s
                .db
                .read(|c| query::library_query(c, &query(word)))
                .unwrap()
                .is_empty());
        }
        assert_eq!(s.ids("食"), [1, 2, 3]);
        for word in ["书房", "书房小传", "tag:食物小传", "content:食物小传"] {
            assert!(s.ids(word).is_empty());
        }
        assert!(s.ids("传").is_empty());
        assert_eq!(s.ids("-书房小传"), [1, 2, 3]);
        assert_eq!(s.search(query("美食 -食物小传"), false), [1, 2, 3]);
    };
    verify();
    assert_eq!(
        s.db.read(|c| Ok(c.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, i64>(0))?))
            .unwrap(),
        0
    );
    s.sql("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
        VALUES(7,2,'content','餐桌','餐桌',1,'local','rejected',1,1)");
    assert_eq!(s.ids("食物小传"), [1, 3]);
    assert_eq!(s.ids("-食物"), [2]);
    s.sql("DELETE FROM tag_suggestions WHERE id=7");
    s.configure(
        true,
        Rules {
            content: Mode::Skip,
            ..rules()
        },
    );
    assert!(s.ids("食物小传").is_empty());
    s.configure(true, rules());
    let id =
        s.db.write(|tx| tags::get_or_create(tx, Ns::Content, "餐桌", 5))
            .unwrap();
    verify();
    assert!(s
        .search(
            LibraryQuery {
                include: &[id],
                ..query("食物小传")
            },
            true
        )
        .is_empty());
    s.db.write(move |tx| {
        tx.execute(
            "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,?1,1)",
            [id],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(s.ids("食物"), [2, 3]);
    s.map(Action::Block, None);
    assert!(s.ids("食物小传").is_empty());
    assert_eq!(s.ids("-食物小传"), [1, 2, 3]);
}

#[test]
fn unknown_source_and_saved_notes_cannot_supply_a_namespace_for_aliases() {
    let s = Shelf::new("unrecognized:餐桌");
    s.notes(Some("餐桌"));
    aliases(&s);
    assert_eq!(s.ids("餐桌"), [1, 2, 3]);
    for alias in ["食物小传", "书房小传"] {
        assert!(s.ids(alias).is_empty());
        assert_eq!(s.ids(&format!("-{alias}")), [1, 2, 3]);
        assert!(s.search(query(alias), false).is_empty());
    }
    s.configure(false, rules());
    assert_eq!(s.ids("餐桌"), [1]);
    assert!(s.ids("食物小传").is_empty());
}
