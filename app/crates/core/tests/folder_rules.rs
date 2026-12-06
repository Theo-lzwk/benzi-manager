use benzi_core::{
    db::{
        repo::{
            folders::{self, DirKind, FolderMeaning as Meaning, FolderRuleInput, RuleSource},
            jobs, RootId,
        },
        LibraryDb,
    },
    folders::{apply_rules, suggest, validate_value, SuggestionContents},
};
use chrono::{Local, NaiveDate, TimeZone};
use rusqlite::params;
use std::time::{Duration, Instant};

const NOW: i64 = 1_735_776_000_000;

#[test]
fn suggestion_table() {
    let cases = [
        ("202501", None, Meaning::Acquired, None),
        ("202501xx", None, Meaning::Acquired, None),
        ("20240229", None, Meaning::Acquired, None),
        ("2025.01", None, Meaning::Acquired, None),
        ("2024/02.28-29", None, Meaning::Acquired, None),
        ("11.18-11.27", None, Meaning::Acquired, None),
        ("Ｃ１９９", None, Meaning::Event, None),
        ("C99", None, Meaning::Event, None),
        ("COMIC1☆42", None, Meaning::Event, None),
        ("コミティア999", None, Meaning::Event, None),
        ("例大祭", None, Meaning::Event, None),
        ("紅楼夢", None, Meaning::Event, None),
        ("♡", None, Meaning::Rating, Some("2")),
        ("♥️❤︎", None, Meaning::Rating, Some("5")),
        ("♥♥♥♡", None, Meaning::Rating, Some("19")),
        ("3. 单行本", None, Meaning::Type, None),
        ("3.单行本", None, Meaning::Type, None),
        ("作者", None, Meaning::AuthorContainer, None),
        ("主题", None, Meaning::TopicContainer, None),
        ("散本", None, Meaning::Single, None),
        ("作者/合成画师", None, Meaning::Author, None),
        (
            "自定义/合成社团（合成画师）",
            Some(Meaning::AuthorContainer),
            Meaning::Circle,
            None,
        ),
    ];
    for (path, parent, meaning, value) in cases {
        let suggestion = suggest(
            DirKind::Category,
            path,
            "合成根",
            parent,
            NOW,
            [2, 5, 19],
            SuggestionContents {
                direct_books: 2,
                in_single: false,
            },
        )
        .unwrap();
        assert_eq!(suggestion.meaning, meaning, "{path}");
        assert_eq!(suggestion.value.as_deref(), value, "{path}");
        assert_eq!(suggestion.source, RuleSource::Suggested);
    }
    for name in [
        "C9",
        "C1999",
        "见C199",
        "C199附录",
        "COMIC1☆",
        "コミティアX",
        "紅楼夢之外",
        "例大祭42",
        "♥ 标记",
        "\u{fe0f}♥",
        "20250229",
        "202513",
        "2025.00",
        "10.15-14",
        "11.18-11.31",
        "2025/02.28-29",
        "未知分类",
    ] {
        assert!(
            suggest(
                DirKind::Category,
                name,
                "合成根",
                None,
                NOW,
                [12, 16, 20],
                SuggestionContents::default()
            )
            .is_none(),
            "{name}"
        );
    }
    assert!(suggest(
        DirKind::Category,
        "作者/合成画师",
        "合成根",
        Some(Meaning::None),
        NOW,
        [12, 16, 20],
        SuggestionContents::default(),
    )
    .is_none());
    for kind in [DirKind::Book, DirKind::Other] {
        assert!(suggest(
            kind,
            "C199",
            "合成根",
            None,
            NOW,
            [12, 16, 20],
            SuggestionContents::default()
        )
        .is_none());
    }
    assert!(suggest(
        DirKind::Multivolume,
        "C199",
        "合成根",
        None,
        NOW,
        [12, 16, 20],
        SuggestionContents::default(),
    )
    .is_some());
}

#[test]
fn series_suggestion_requires_direct_books_and_respects_existing_meanings() {
    use benzi_core::db::repo::tags::TagNamespace::{Author, Circle};
    let propose = |path, parent, direct_books, in_single| {
        suggest(
            DirKind::Category,
            path,
            "合成根",
            parent,
            NOW,
            [12, 16, 20],
            SuggestionContents {
                direct_books,
                in_single,
            },
        )
    };
    for (path, tags) in [
        ("[模拟画师] 星轨札记", vec![(Author, "模拟画师".to_owned())]),
        (
            "［模拟社团 （模拟画师）］ 星轨札记",
            vec![
                (Circle, "模拟社团".to_owned()),
                (Author, "模拟画师".to_owned()),
            ],
        ),
    ] {
        let suggestion = propose(path, None, 2, false).unwrap();
        assert_eq!(suggestion.meaning, Meaning::Series);
        assert_eq!(suggestion.value.as_deref(), Some("星轨札记"));
        assert_eq!(suggestion.tags, tags);
        assert!(propose(path, None, 1, false).is_none());
        assert!(propose(path, None, 2, true).is_none());
    }
    assert!(propose("[模拟画师] （１－８）", None, 2, false).is_none());
    assert_eq!(
        propose("作者/[模拟画师] 星轨札记", None, 2, false)
            .unwrap()
            .meaning,
        Meaning::Author
    );
}

#[test]
fn validates_values() {
    for value in [
        None,
        Some(""),
        Some("-1"),
        Some("+1"),
        Some("21"),
        Some("1.5"),
        Some(" 1"),
    ] {
        assert!(validate_value(Meaning::Rating, value).is_err());
    }
    for value in ["0", "20"] {
        assert_eq!(
            validate_value(Meaning::Rating, Some(value))
                .unwrap()
                .as_deref(),
            Some(value)
        );
    }
    assert_eq!(
        validate_value(Meaning::Series, Some("  合成系列 "))
            .unwrap()
            .as_deref(),
        Some("合成系列")
    );
    assert_eq!(
        validate_value(Meaning::PersonalTag, Some("  ")).unwrap(),
        None
    );
    assert!(validate_value(Meaning::Event, Some("C199")).is_err());
}

fn setup() -> (tempfile::TempDir, LibraryDb) {
    let temp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(temp.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch("
            INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,42,0);
            INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES (1,1,'test','合成根',0);
            INSERT INTO dirs(id,root_id,rel_path,mtime_ns,kind,seen_scan_id)
              VALUES (1,1,'',0,'category',1);
        ")?;
        Ok(())
    }).unwrap();
    (temp, db)
}

#[test]
fn projection_is_idempotent_and_preserves_manual_values_and_vetoes() {
    let (_temp, db) = setup();
    db.write(|tx| {
        tx.execute_batch("
          INSERT INTO dirs(id,root_id,parent_id,rel_path,mtime_ns,kind,seen_scan_id) VALUES
            (2,1,1,'2024',0,'category',1),
            (3,1,2,'2024/02.28-29',0,'category',1),
            (4,1,3,'2024/02.28-29/C199',0,'category',1),
            (5,1,4,'2024/02.28-29/C199/模拟主题',0,'category',1),
            (6,1,5,'2024/02.28-29/C199/模拟主题/合成Ａ（画师Ｂ）',0,'category',1),
            (7,1,6,'2024/02.28-29/C199/模拟主题/合成Ａ（画师Ｂ）/近评分',0,'category',1),
            (8,1,7,'2024/02.28-29/C199/模拟主题/合成Ａ（画师Ｂ）/近评分/合成册',0,'multivolume',1),
            (9,1,8,'2024/02.28-29/C199/模拟主题/合成Ａ（画师Ｂ）/近评分/合成册/Vol.2',0,'book',1),
            (10,1,8,'2024/02.28-29/C199/模拟主题/合成Ａ（画师Ｂ）/近评分/合成册/第３巻',0,'book',1);
          INSERT INTO works(id,title,title_norm,rating,rating_source,created_at,updated_at) VALUES
            (1,'模拟一','模拟一',NULL,NULL,1,1),(2,'模拟二','模拟二',18,'manual',1,1);
          INSERT INTO editions(work_id,root_id,dir_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
              SELECT id,1,id+8,'book-'||id,title,'folder',1,0,1,1,1,1 FROM works;
          INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
            (1,'source','C199','c199',1),(2,'personal','保留标签','保留标签',1);
          INSERT INTO tag_vetoes VALUES (1,1,1);
          INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES (1,2,'manual',1);
          INSERT INTO series(id,name,name_norm,source,created_at)
            VALUES (1,'人工系列','人工系列','manual',1);
          INSERT INTO work_series VALUES (1,1,9,'manual');
        ")?;
        for (dir, meaning, value) in [
            (1, Meaning::Rating, Some("5")),
            (3, Meaning::Acquired, None),
            (4, Meaning::Event, None),
            (5, Meaning::TopicContainer, None),
            (6, Meaning::Circle, None),
            (7, Meaning::Rating, Some("12")),
        ] {
            let path = tx.query_row("SELECT rel_path FROM dirs WHERE id=?1", [dir], |r| r.get(0))?;
            folders::upsert_rule(tx, &FolderRuleInput {
                root_id: RootId(1), rel_path: path, meaning,
                value: value.map(str::to_owned), source: RuleSource::Manual, updated_at: NOW,
            })?;
        }
        Ok(())
    }).unwrap();
    let snapshot = || {
        db.read(|conn| {
        let query = |sql: &str| -> rusqlite::Result<Vec<String>> {
            let mut stmt = conn.prepare(sql)?;
            let result = stmt.query_map([], |r| r.get(0))?.collect();
            result
        };
        Ok((
            query("SELECT id||':'||coalesce(rating,'')||':'||coalesce(rating_source,'')||':'||coalesce(acquired_at,'')||':'||updated_at FROM works ORDER BY id")?,
            query("SELECT work_id||':'||name||':'||source||':'||work_tags.created_at FROM work_tags JOIN tags ON tags.id=tag_id ORDER BY 1")?,
            query("SELECT work_id||':'||name||':'||ordinal||':'||work_series.source FROM work_series JOIN series ON series.id=series_id ORDER BY 1")?,
        ))
    }).unwrap()
    };

    assert!(apply_rules(&db, RootId(1), NOW, || false).unwrap());
    let first = snapshot();
    let date = Local
        .from_local_datetime(
            &NaiveDate::from_ymd_opt(2024, 2, 28)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap(),
        )
        .earliest()
        .unwrap()
        .timestamp_millis();
    assert_eq!(
        first.0,
        [
            format!("1:12:folder:{date}:{NOW}"),
            format!("2:18:manual:{date}:{NOW}")
        ]
    );
    assert_eq!(
        first.1,
        [
            "1:保留标签:manual:1",
            "1:合成Ａ:folder:1",
            "1:合成Ａ（画师Ｂ）:folder:1",
            "1:画师Ｂ:folder:1",
            "2:C199:folder:1",
            "2:合成Ａ:folder:1",
            "2:合成Ａ（画师Ｂ）:folder:1",
            "2:画师Ｂ:folder:1"
        ]
    );
    assert_eq!(
        first.2,
        [
            "1:人工系列:9.0:manual",
            "1:合成册:2.0:folder",
            "2:合成册:3.0:folder"
        ]
    );
    assert!(apply_rules(&db, RootId(1), NOW + 1, || false).unwrap());
    assert_eq!(snapshot(), first);
    db.write(|tx| {
        tx.execute("DELETE FROM folder_rules", [])?;
        assert_eq!(
            tx.execute("UPDATE dirs SET kind='category' WHERE id=8", [])?,
            1
        );
        Ok(())
    })
    .unwrap();
    assert!(apply_rules(&db, RootId(1), NOW + 2, || false).unwrap());
    db.read(|conn| {
        assert_eq!(conn.query_row("SELECT count(*) FROM works WHERE acquired_at IS NULL AND
            ((id=1 AND rating IS NULL AND rating_source IS NULL) OR (id=2 AND rating=18 AND rating_source='manual'))",
            [], |r| r.get::<_, i64>(0))?, 2);
        Ok(())
    }).unwrap();
    let (_, tags, series) = snapshot();
    assert_eq!(tags, ["1:保留标签:manual:1"]);
    assert_eq!(series, ["1:人工系列:9.0:manual"]);
}

#[test]
fn cancellation_during_projection_leaves_works_unchanged() {
    let (_temp, db) = setup();
    db.write(|tx| {
        tx.execute_batch("
            INSERT INTO works(id,title,title_norm,created_at,updated_at)
            VALUES (1,'synthetic','synthetic',1,1);
            INSERT INTO editions(work_id,root_id,dir_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
            VALUES (1,1,1,'synthetic','synthetic','folder',1,0,1,1,1,1);
        ")?;
        folders::upsert_rule(
            tx,
            &FolderRuleInput {
                root_id: RootId(1),
                rel_path: String::new(),
                meaning: Meaning::Rating,
                value: Some("16".into()),
                source: RuleSource::Manual,
                updated_at: NOW,
            },
        )?;
        Ok(())
    })
    .unwrap();

    let checks = std::cell::Cell::new(0);
    assert!(!apply_rules(&db, RootId(1), NOW, || {
        checks.set(checks.get() + 1);
        checks.get() == 2
    })
    .unwrap());
    db.read(|conn| {
        let rating = conn.query_row("SELECT rating FROM works WHERE id=1", [], |row| {
            row.get::<_, Option<i64>>(0)
        })?;
        assert_eq!(rating, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn save_during_running_job_keeps_follow_up_pending() {
    let (_temp, db) = setup();
    db.write(|tx| {
        let root = RootId(1);
        let id = jobs::enqueue_folder_rules(tx, root, NOW)?;
        let old = jobs::take_next(tx, &[jobs::JobResource::Db], NOW)?.unwrap();
        assert_eq!(old.id, id);
        assert_eq!(jobs::enqueue_folder_rules(tx, root, NOW + 1)?, id);
        assert!(!jobs::complete(tx, old.id, NOW + 2)?);
        let next = jobs::take_next(tx, &[jobs::JobResource::Db], NOW + 2)?.unwrap();
        assert_eq!(next.id, id);
        assert!(jobs::complete(tx, next.id, NOW + 3)?);
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "性能验收，使用 release 构建"]
fn applies_25k_works_with_50_rules_under_five_seconds() {
    let (_temp, db) = setup();
    db.write(|tx| {
        for group in 0..25 {
            let event = format!("C{}", 100 + group);
            let path = format!("{event}/心形评分");
            let event_id = 2 + 2 * group;
            tx.execute("INSERT INTO dirs(id,root_id,parent_id,rel_path,mtime_ns,kind,seen_scan_id)
                        VALUES (?1,1,1,?2,0,'category',1),(?1+1,1,?1,?3,0,'category',1)",
                        params![event_id, event, path])?;
            for (rel_path, meaning, value) in [(event, Meaning::Event, None), (path, Meaning::Rating, Some("16".into()))] {
                folders::upsert_rule(tx, &FolderRuleInput {
                    root_id: RootId(1), rel_path, meaning, value,
                    source: RuleSource::Manual, updated_at: NOW,
                })?;
            }
        }
        tx.execute_batch("
          WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<25000)
          INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'模拟本','模拟本',1,1 FROM n;
          INSERT INTO editions(work_id,root_id,dir_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
          SELECT id,1,3+2*((id-1)/1000),'book-'||id,title,'cbz',1,0,1,1,1,1 FROM works;
        ")?;
        Ok(())
    }).unwrap();
    let start = Instant::now();
    assert!(apply_rules(&db, RootId(1), NOW, || false).unwrap());
    let elapsed = start.elapsed();
    eprintln!("25,000 本，50 条规则：{elapsed:?}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    db.read(|conn| {
        assert_eq!(
            conn.query_row("SELECT count(*) FROM works WHERE rating=16", [], |r| r
                .get::<_, i64>(0))?,
            25_000
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM work_tags WHERE source='folder'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            25_000
        );
        Ok(())
    })
    .unwrap();
}
