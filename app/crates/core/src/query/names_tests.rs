use super::*;
use crate::db::{
    repo::{suggestions, tag_aliases, tags::TagNamespace as Ns},
    LibraryDb,
};
use crate::suggestions::generate;
use tempfile::TempDir;

fn seed(count: i64) -> (TempDir, LibraryDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(move |tx|{
        tx.execute_batch("INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'','合成',0);")?;
        tx.execute("WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id<?1)
        INSERT INTO works(id,title,title_norm,created_at,updated_at)
        SELECT id,printf('合成 %d',id),printf('合成 %d',id),0,0 FROM ids",[count])?;
        tx.execute_batch("UPDATE works SET title='アークナイツ',search_key='あーくないつ' WHERE id=2;
        INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
        SELECT id,1,printf('synthetic-%d',id),'合成 (アークナイツ：エンドフィールド)','zip',100,20,4,'ok',id,0,1 FROM works;
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
        (1,'ip','Arknights','arknights',0),(2,'ip','Arknights: Endfield','arknights: endfield',0),
        (3,'author','合成作者','合成作者',0),(4,'ip','Genshin Impact','genshin impact',0);
        INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES (1,1,'manual',0),(3,2,'manual',0),(4,3,'manual',0);")?;
        Ok(())
    }).unwrap();
    (dir, db)
}

fn query(text: &str) -> LibraryQuery<'_> {
    LibraryQuery {
        text: Some(text),
        root: None,
        include: &[],
        exclude: &[],
        rating_min: None,
        rating_max: None,
        unrated: false,
        formats: &[],
        series_id: None,
        status: StatusFilter::All,
        sort: SortKey::Added,
        descending: false,
        seed: 1,
    }
}

#[test]
fn expanded_list_facets_and_regeneration() {
    let (_dir, db) = seed(4);
    let check = |text: &str, expand, expected: &[i64]| {
        db.read(|conn| {
            let q = query(text);
            let ids = library_query_with_aliases(conn, &q, expand)?;
            assert_eq!(
                ids.iter().map(|id| id.0).collect::<Vec<_>>(),
                expected,
                "{text}"
            );
            assert_eq!(
                library_facets_with_aliases(conn, &q, expand)?.total,
                ids.len() as u64
            );
            Ok(())
        })
        .unwrap();
    };
    check("明日方舟", true, &[1, 2, 3]);
    check("明日方舟", false, &[]);
    check("-明日方舟", true, &[4]);
    check("ip:明日方舟", true, &[1, 3]);
    check("title:明日方舟", true, &[]);
    check("舟", true, &[]);
    check("tag:方舟", true, &[1, 3]);
    check("明日方舟 -ip:终末地", true, &[1, 2]);
    check("ip:Arknights", false, &[1, 3]);
    db.write(|tx| {
        let series = tags::get_or_create_series(
            tx,
            "Genshin Impact 合成系列",
            tags::SeriesSource::Folder,
            0,
        )?;
        tx.execute(
            "INSERT INTO work_series(work_id,series_id,source) VALUES(4,?1,'folder')",
            [series],
        )?;
        Ok(())
    })
    .unwrap();
    check("series:原神", true, &[]);
    check("原神 series:Genshin", true, &[4]);
    db.write(|tx| {
        tag_aliases::upsert(tx, None, "粥", Some((Ns::Ip, "Arknights")), 1)?;
        tag_aliases::upsert(tx, None, "zmd", Some((Ns::Ip, "Arknights: Endfield")), 2)?;
        tags::rename(tx, crate::db::repo::TagId(2), "zmd")?;
        assert!(!tag_aliases::list(tx)?.iter().any(|a| a.pattern == "zmd"));
        assert!(tag_aliases::upsert(tx, None, "粥", Some((Ns::Ip, "zmd")), 3).is_err());
        assert!(tag_aliases::upsert(tx, None, "Arknights", Some((Ns::Ip, "zmd")), 4).is_err());
        Ok(())
    })
    .unwrap();
    check("粥", true, &[1, 2, 3]);
    check("明日方舟", true, &[1, 2, 3]);
    check("zmd", true, &[3]);
    generate(&db, &[WorkId(4)], || false, |_| {}).unwrap();
    db.read(|conn| {
        let items = suggestions::for_work(conn, WorkId(4))?;
        assert!(items
            .iter()
            .any(|i| i.namespace == Ns::Ip && i.name == "zmd"));
        assert!(!items.iter().any(|i| i.name == "Arknights: Endfield"));
        assert_eq!(tags::list(conn, Some(Ns::Ip), None, 20)?.len(), 3);
        Ok(())
    })
    .unwrap();
}

#[test]
fn transitive_aliases_respect_scope_and_related_ip_boundaries() {
    let (_dir, db) = seed(4);
    db.write(|tx| {
        tag_aliases::upsert(tx, None, "笔", Some((Ns::Author, "旧署名")), 1)?;
        tag_aliases::upsert(tx, None, "旧署名", Some((Ns::Author, "合成作者")), 2)?;
        tag_aliases::upsert(tx, None, "粥", Some((Ns::Ip, "Arknights")), 3)?;
        for name in ["Arknights-外传", "Arknights续作"] {
            tags::get_or_create(tx, Ns::Ip, name, 0)?;
        }
        Ok(())
    })
    .unwrap();
    db.read(|conn| {
        assert_eq!(library_query(conn, &query("author:笔"))?, [WorkId(4)]);
        assert!(library_query(conn, &query("ip:笔"))?.is_empty());
        let result = search_assist(conn, "笔 -tag:粥", 8)?;
        assert_eq!(result.related, ["合成作者"]);
        assert!(result
            .suggestions
            .iter()
            .any(|s| s.tag.name == "Arknights-外传"));
        assert!(!result
            .suggestions
            .iter()
            .any(|s| s.tag.name == "Arknights续作"));
        assert!(search_assist(conn, "笔 ", 8)?.suggestions.is_empty());
        assert_eq!(
            search_assist(conn, "笔 author:", 1)?.suggestions[0]
                .tag
                .name,
            "合成作者"
        );
        assert_eq!(
            tags::usage(conn, Some(Ns::Author), Some("笔"), None, 5)?.items[0]
                .tag
                .name,
            "合成作者"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn assist_ranking_and_usage() {
    let (_dir, db) = seed(4);
    db.write(|tx|{
        tags::rename(tx,crate::db::repo::TagId(1),"粥")?;
        for name in ["前明日方舟","明日方舟甲","明日方舟乙","明日方舟"] {
            tags::get_or_create(tx,Ns::Author,name,0)?;
        }
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) SELECT 2,id,'manual',0 FROM tags WHERE name='明日方舟乙'",[])?;
        Ok(())
    }).unwrap();
    db.read(|conn| {
        let result = search_assist(conn, "-ip:原神 明日方舟", 8)?;
        assert_eq!(result.related, ["粥", "Arknights: Endfield"]);
        assert_eq!(
            result.suggestions[0].matched_alias.as_deref(),
            Some("明日方舟")
        );
        let names: Vec<_> = result
            .suggestions
            .iter()
            .map(|s| s.tag.name.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "粥",
                "明日方舟",
                "Arknights: Endfield",
                "明日方舟乙",
                "明日方舟甲",
                "前明日方舟"
            ]
        );
        let page = tags::usage(conn, Some(Ns::Ip), Some("明日方舟"), None, 1)?;
        assert_eq!(page.items[0].tag.name, "粥");
        assert_eq!(page.items[0].aliases[0].pattern, "Arknights");
        assert_eq!(page.items[0].ip_names.as_ref().unwrap().en, "Arknights");
        let page = tags::usage(conn, None, Some("原神"), None, 1)?;
        let names = page.items[0].ip_names.as_ref().unwrap();
        assert_eq!(names.zh, names.ja);
        assert!(tags::usage(conn, Some(Ns::Author), None, None, 1)?.items[0]
            .ip_names
            .is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "手动运行三万件合成资料库热缓存对照"]
fn expansion_timing() {
    let (_dir, db) = seed(30000);
    db.write(|tx|{
        tx.execute_batch("INSERT INTO tags(id,namespace,name,name_norm,created_at)
            SELECT id+10,'content',printf('标签 %d',id),printf('标签 %d',id),0 FROM works WHERE id<=800;
            INSERT INTO work_tags(work_id,tag_id,source,created_at)
            SELECT w.id,11+((w.id*8+t.id)%800),'manual',0 FROM works w CROSS JOIN tags t WHERE t.id BETWEEN 11 AND 18;")?;
        Ok(())
    }).unwrap();
    db.read(|conn| {
        for text in ["明日方舟", "合成 12 -明日方舟"] {
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..21 {
                for expand in [false, true] {
                    let now = std::time::Instant::now();
                    let _ = library_query_with_aliases(conn, &query(text), expand)?;
                    if round > 0 {
                        times[usize::from(expand)].push(now.elapsed().as_micros());
                    }
                }
            }
            println!("{text} us {times:?}");
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn renamed_ip_and_case_only_aliases_follow_display_name() {
    let (_dir, db) = seed(4);
    let id = db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Ip, "ブルーアーカイブ", 0)?;
            tags::rename(tx, id, "蔚蓝档案")?;
            tags::get_or_create(tx, Ns::Author, "Blue Archive", 0)?;
            Ok(id)
        })
        .unwrap();
    db.read(|conn| {
        let page = tags::usage(conn, Some(Ns::Ip), Some("蔚蓝档案"), None, 5)?;
        assert_eq!(page.items[0].tag.id, id);
        assert_eq!(page.items[0].alias_of, None);
        let authors = tags::usage(conn, Some(Ns::Author), Some("Blue Archive"), None, 5)?;
        assert_eq!(authors.items[0].alias_of, None);
        Ok(())
    })
    .unwrap();
    db.write(|tx| {
        let author = tags::get_or_create(tx, Ns::Author, "Sample", 0)?;
        tag_aliases::upsert(tx, None, "SAMPLE", Some((Ns::Author, "Sample")), 1)?;
        tag_aliases::upsert(tx, None, "笔名", Some((Ns::Author, "Sample")), 2)?;
        tags::rename(tx, author, "SAMPLE")?;
        let aliases = tag_aliases::list(tx)?;
        assert!(!aliases.iter().any(|a| a.pattern == "SAMPLE"));
        assert!(aliases
            .iter()
            .any(|a| a.pattern == "笔名" && a.target == Some((Ns::Author, "SAMPLE".into()))));
        Ok(())
    })
    .unwrap();
}

#[test]
fn inferred_ip_alias_does_not_capture_same_named_author() {
    // 用户把日文原作改成中文显示名后，推导出的英文规范名只对原作字段生效。
    let aliases = tag_aliases::Aliases::from_list(&[tag_aliases::TagAlias {
        id: 1,
        pattern: "ブルーアーカイブ".into(),
        target: Some((Ns::Ip, "蔚蓝档案".into())),
    }]);
    let items = crate::naming::suggest_with(
        "[Blue Archive] 合成 (ブルーアーカイブ)",
        |pattern, ip| aliases.get(pattern, ip),
    );
    let pairs: Vec<_> = items
        .iter()
        .map(|s| (s.namespace, s.name.as_str()))
        .collect();
    assert!(pairs.contains(&(Ns::Author, "Blue Archive")), "{pairs:?}");
    assert!(pairs.contains(&(Ns::Ip, "蔚蓝档案")), "{pairs:?}");
    assert!(!pairs.contains(&(Ns::Ip, "Blue Archive")), "{pairs:?}");
}
