mod scan_support;
use benzi_core::{
    db::{
        repo::{scans::list_issues, RootId},
        LibraryDb,
    },
    error::ErrorCode,
    scan::{
        run_scan,
        ScanMode::{self, *},
        ScanOutcome, ScanRequest, ScanSummary,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::{tempdir, TempDir};

struct Fixture {
    db: LibraryDb,
    root: PathBuf,
    _tmp: TempDir,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("图书📖");
        fs::create_dir(&root).unwrap();
        let db = LibraryDb::open(tmp.path().join("db")).unwrap();
        db.write(|tx| {
            tx.execute("INSERT INTO volumes(serial,last_seen_at) VALUES(1,0)", [])?;
            tx.execute(
                "INSERT INTO roots(volume_id,rel_path,display_name,added_at) VALUES(1,'','示例',0)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        Self {
            db,
            root,
            _tmp: tmp,
        }
    }
    fn run(&self, mode: ScanMode) -> ScanSummary {
        self.scan(mode, 8, None)
    }
    fn req(&self, mode: ScanMode, n: usize, subtree: Option<&str>) -> ScanRequest {
        ScanRequest {
            root_id: RootId(1),
            root_path: self.root.clone(),
            mode,
            threads: n,
            subtree: subtree.map(str::to_owned),
            expected_serial: None,
        }
    }
    fn scan(&self, mode: ScanMode, n: usize, sub: Option<&str>) -> ScanSummary {
        run_scan(
            &self.db,
            &self.req(mode, n, sub),
            &AtomicBool::new(false),
            &|_| {},
        )
        .unwrap()
    }
    fn num(&self, sql: &str) -> i64 {
        self.db
            .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
            .unwrap()
    }
    fn strings(&self, sql: &str) -> Vec<String> {
        self.db
            .read(|c| {
                let mut q = c.prepare(sql)?;
                let rows = q.query_map([], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap()
    }
    fn write(&self, p: &str, bytes: &[u8]) {
        let p = self.root.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, bytes).unwrap();
    }
    fn sql(&self, sql: &'static str) {
        self.db.write(move |c| Ok(c.execute_batch(sql)?)).unwrap();
    }
}

fn populate(f: &Fixture) {
    for p in [
        "书/10.jpg",
        "书/２.PNG",
        "分类/书2/01.bmp",
        "合卷/上/1.jpg",
        "合卷/Vol.２/1.jpeg",
        "混合/页.gif",
        "混合/插图/1.webp",
        ".hidden/1.jpg",
        "书/.skip.jpg",
        "__MACOSX/1.jpg",
        "特殊/Thumbs.db",
        "特殊/desktop.ini",
        "特殊/未知.RAR",
    ] {
        f.write(p, b"abc");
    }
    let zip = scan_support::archive(&[(b"x/1.jpg", b"A"), (b"2.PNG", b"B")], false);
    for p in [
        "分类/附录.CBZ",
        "空册/样本.zip",
        "合卷/上/附件.zip",
        "混合/附件.cbz",
    ] {
        f.write(p, &zip);
    }
}

#[test]
fn scanned_series_suggestion_applies_and_removes_folder_effects() {
    use benzi_core::{
        db::repo::folders::{self, FolderMeaning, FolderRuleInput, RuleSource},
        folders::{apply_rules, inside_single, suggest, SuggestionContents},
    };

    const NAME: &str = "［模拟社团 （模拟画师）］ 星轨札记 （１－８）";
    const ARCHIVES: &str = "[模拟画师] 月潮札记";
    const NESTED: &str = "[模拟画师] 雾桥札记";
    const NOW: i64 = 1_735_776_000_000;
    let f = Fixture::new();
    for (folder, book) in [
        (NAME, "星轨 10附录"),
        (NAME, "星轨 2附录"),
        (NAME, "星轨 Vol.4"),
        (NAME, "星轨 第5巻"),
        (NESTED, "星轨 合集/一期"),
        (NESTED, "星轨 合集/二期"),
        ("散本/中间/[模拟画师] 单本测试", "星轨 附录甲"),
        ("散本/中间/[模拟画师] 单本测试", "星轨 附录乙"),
    ] {
        f.write(&format!("{folder}/{book}/1.jpg"), book.as_bytes());
    }
    for (folder, book) in [
        (NAME, "星轨 第4話"),
        (ARCHIVES, "月潮甲"),
        (ARCHIVES, "月潮乙"),
    ] {
        f.write(
            &format!("{folder}/{book}.cbz"),
            &scan_support::archive(&[(b"1.jpg", book.as_bytes())], false),
        );
    }
    f.run(Full);
    assert_eq!(f.num("SELECT count(*) FROM work_series"), 0);
    assert_eq!(
        f.num("SELECT count(*) FROM work_tags WHERE source='folder'"),
        0
    );

    let proposal = |parent: &str, path: &str, direct_books| {
        f.db.read(|conn| {
            let child = folders::list_children(conn, RootId(1), parent)?
                .into_iter()
                .find(|child| child.dir.snapshot.rel_path == path)
                .unwrap();
            assert_eq!(child.direct_books, direct_books);
            let in_single = inside_single(conn, RootId(1), parent, "示例")?;
            Ok(suggest(
                child.dir.snapshot.kind,
                path,
                "示例",
                None,
                child.scan_time,
                [6, 8, 10],
                SuggestionContents {
                    direct_books,
                    in_single,
                },
            ))
        })
        .unwrap()
    };
    let series = proposal("", NAME, 5).unwrap();
    assert_eq!(series.meaning, FolderMeaning::Series);
    assert_eq!(series.value.as_deref(), Some("星轨札记"));
    assert_eq!(
        proposal("", ARCHIVES, 2).unwrap().value.as_deref(),
        Some("月潮札记")
    );
    assert!(proposal("", NESTED, 0).is_none());
    let single = "散本/中间";
    assert!(proposal(single, "散本/中间/[模拟画师] 单本测试", 2).is_none());

    let id = f.db.write(move |tx| {
        tx.execute_batch("
            INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES (1,'personal','手动书签','手动书签',1);
            INSERT INTO work_tags(work_id,tag_id,source,created_at)
              SELECT work_id,1,'manual',1 FROM editions WHERE name='星轨 2附录';
            INSERT INTO series(id,name,name_norm,source,created_at) VALUES (1,'手动合集','手动合集','manual',1);
            INSERT INTO work_series(work_id,series_id,ordinal,source)
              SELECT work_id,1,9,'manual' FROM editions WHERE name='星轨 2附录';
        ")?;
        folders::upsert_rule(tx, &FolderRuleInput {
            root_id: RootId(1), rel_path: NAME.into(), meaning: series.meaning,
            value: series.value, source: RuleSource::Manual, updated_at: NOW,
        })
    }).unwrap();

    for _ in 0..2 {
        assert!(apply_rules(&f.db, RootId(1), NOW, || false).unwrap());
        assert_eq!(f.strings(
            "SELECT e.name||'='||CAST(ws.ordinal AS INTEGER) FROM work_series ws
             JOIN series s ON s.id=ws.series_id JOIN editions e ON e.work_id=ws.work_id
             WHERE s.name='星轨札记' AND s.source='folder' AND ws.source='folder' ORDER BY ws.ordinal"
        ), ["星轨 2附录=1", "星轨 10附录=2", "星轨 Vol.4=4", "星轨 第5巻=5", "星轨 第4話=6"]);
        assert_eq!(f.strings(
            "SELECT t.namespace||':'||t.name||'='||count(*) FROM work_tags wt JOIN tags t ON t.id=wt.tag_id
             WHERE wt.source='folder' GROUP BY t.id ORDER BY t.namespace"
        ), ["author:模拟画师=5", "circle:模拟社团=5"]);
    }

    assert!(f.db.write(move |tx| folders::delete_rule(tx, id)).unwrap());
    assert!(apply_rules(&f.db, RootId(1), NOW, || false).unwrap());
    assert_eq!(
        f.num("SELECT count(*) FROM work_tags WHERE source='folder'"),
        0
    );
    assert_eq!(
        f.num("SELECT count(*) FROM work_series WHERE source='folder'"),
        0
    );
    assert_eq!(f.strings("SELECT name FROM work_tags JOIN tags ON tags.id=tag_id WHERE work_tags.source='manual'"), ["手动书签"]);
    assert_eq!(f.strings("SELECT name||'='||CAST(ordinal AS INTEGER) FROM work_series JOIN series ON series.id=series_id WHERE work_series.source='manual'"), ["手动合集=9"]);
}

#[test]
fn keeps_archive_folder_with_saved_rule_visible_after_removing_an_archive() {
    use benzi_core::db::repo::folders::{self, FolderMeaning, FolderRuleInput, RuleSource};

    let f = Fixture::new();
    let parent = format!("合成分类{}", "x".repeat(225));
    let folder = format!("{parent}/［模拟画师］ 雪原札记");
    let removed = format!("{folder}/合成甲.cbz");
    #[cfg(windows)]
    assert!(
        f.root
            .join(&removed)
            .to_string_lossy()
            .encode_utf16()
            .count()
            > 260
    );
    for file in [removed.clone(), format!("{folder}/合成乙.cbz")] {
        f.write(
            &file,
            &scan_support::archive(&[(b"1.jpg", b"synthetic")], false),
        );
    }
    f.run(Full);
    let rule_folder = folder.clone();
    f.db.write(move |tx| {
        assert!(folders::has_archive_pair(tx, RootId(1), &rule_folder)?);
        folders::upsert_rule(
            tx,
            &FolderRuleInput {
                root_id: RootId(1),
                rel_path: rule_folder,
                meaning: FolderMeaning::PersonalTag,
                value: Some("合成标签".into()),
                source: RuleSource::Manual,
                updated_at: 1,
            },
        )
    })
    .unwrap();

    fs::remove_file(f.root.join(removed)).unwrap();
    f.run(Full);
    f.db.read(|conn| {
        assert!(!folders::has_archive_pair(conn, RootId(1), &folder)?);
        let parents = folders::list_children(conn, RootId(1), "")?;
        assert!(parents
            .iter()
            .any(|node| node.dir.snapshot.rel_path == parent && node.has_children));
        let children = folders::list_children(conn, RootId(1), &parent)?;
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].dir.snapshot.rel_path, folder);
        assert_eq!(children[0].direct_books, 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn classifications_archives_metadata_and_parallel_equivalence() {
    let f = Fixture::new();
    populate(&f);
    let a = f.scan(Full, 1, None);
    assert_eq!(a.status, ScanOutcome::Ok);
    assert_eq!(a.stats.editions_added, 10);
    assert_eq!(a.unsupported_archives, 1);
    assert_eq!(f.strings("SELECT rel_path||'='||kind FROM dirs WHERE rel_path IN ('书','合卷','分类','混合','特殊','空册') ORDER BY rel_path"),
        ["书=book","分类=category","合卷=multivolume","混合=multivolume","特殊=other","空册=other"]);
    assert_eq!(
        f.num("SELECT size_bytes FROM editions WHERE rel_path='书'"),
        6
    );
    assert_eq!(f.num("SELECT count(*) FROM editions WHERE format<>'folder' AND page_count=2 AND length(fp)=16"),4);
    assert_eq!(f.num("SELECT count(*) FROM jobs WHERE priority=3 AND resource='io:1' AND dedupe_key='fingerprint:'||target_id"),6);
    assert_eq!(
        f.num("SELECT count(*) FROM work_series WHERE ordinal=2 AND source='folder'"),
        1
    );
    let other = Fixture::new();
    let mut req = f.req(Full, 8, None);
    let summary = run_scan(&other.db, &req, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(a.stats, summary.stats);
    for query in [
        "SELECT id||':'||work_id||':'||dir_id||':'||rel_path||':'||page_count||':'||size_bytes||':'||mtime_ns||':'||hex(fp) FROM editions ORDER BY id",
        "SELECT id||':'||rel_path||':'||kind||':'||coalesce(parent_id,0) FROM dirs ORDER BY id",
        "SELECT json_array(kind,dedupe_key,payload) FROM jobs ORDER BY id",
    ] {
        assert_eq!(f.strings(query), other.strings(query));
    }
    req.mode = Incremental;
    for n in [1, 8] {
        req.threads = n;
        let unchanged = run_scan(&other.db, &req, &AtomicBool::new(false), &|_| {}).unwrap();
        assert_eq!(unchanged.stats.dirs_changed, 0);
        assert_eq!(unchanged.stats.dirs_checked, a.stats.dirs_checked);
    }
    f.scan(Verify, 1, None);
    req.mode = Verify;
    run_scan(&other.db, &req, &AtomicBool::new(false), &|_| {}).unwrap();
    fs::rename(f.root.join("分类/书2"), f.root.join("书2")).unwrap();
    f.write("分类/新册/01.png", b"new");
    fs::remove_file(f.root.join("分类/附录.CBZ")).unwrap();
    let single = f.scan(Incremental, 1, None);
    req.mode = Incremental;
    req.threads = 8;
    let parallel = run_scan(&other.db, &req, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(single.stats, parallel.stats);
    assert_eq!(single.stats.editions_added, 1);
    assert_eq!(single.stats.editions_relinked, 1);
    assert_eq!(single.stats.editions_missing, 2);
    for query in [
        "SELECT id||':'||work_id||':'||coalesce(dir_id,0)||':'||rel_path||':'||status||':'||page_count||':'||size_bytes||':'||hex(fp) FROM editions ORDER BY id",
        "SELECT id||':'||rel_path||':'||kind||':'||coalesce(parent_id,0) FROM dirs ORDER BY id",
        "SELECT json_array(kind,dedupe_key,payload) FROM jobs ORDER BY id",
    ] {
        assert_eq!(f.strings(query), other.strings(query));
    }
}

#[test]
fn incremental_relink_preserves_users_and_refreshes_pages() {
    let f = Fixture::new();
    f.write("甲/旧册/01.jpg", b"first");
    fs::create_dir(f.root.join("乙")).unwrap();
    f.run(Full);
    f.run(Verify);
    f.sql(
        "UPDATE works SET rating=9,rating_source='manual';
        INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('personal','示例','示例',0);
        INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(1,1,'manual',0);
        INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES(1,0,1,0);",
    );
    fs::rename(f.root.join("甲/旧册"), f.root.join("甲/新册")).unwrap();
    assert_eq!(f.run(Incremental).stats.editions_relinked, 1);
    fs::rename(f.root.join("甲/新册"), f.root.join("乙/新册")).unwrap();
    f.write("甲/另一册/01.jpg", b"different");
    let s = f.run(Incremental);
    assert_eq!((s.stats.editions_added, s.stats.editions_relinked), (1, 1));
    assert_eq!(
        f.num("SELECT work_id FROM editions WHERE id=1 AND rel_path='乙/新册' AND status='ok'"),
        1
    );
    let outside = f._tmp.path().join("暂存");
    fs::rename(f.root.join("乙"), &outside).unwrap();
    assert_eq!(f.run(Incremental).stats.editions_missing, 1);
    assert_eq!(
        f.num("SELECT count(*) FROM dirs WHERE rel_path='乙' OR rel_path='乙/新册'"),
        0
    );
    fs::rename(outside, f.root.join("丙")).unwrap();
    assert_eq!(f.run(Incremental).stats.editions_relinked, 1);
    assert_eq!(f.num("SELECT rating FROM works JOIN work_tags ON work_tags.work_id=works.id JOIN editions ON editions.work_id=works.id JOIN progress ON progress.edition_id=editions.id WHERE editions.rel_path='丙/新册' AND tag_id=1 AND page=0"),9);
    f.sql("UPDATE jobs SET state='done'");
    f.write("丙/新册/02.png", b"page");
    let changed = f.run(Incremental);
    assert_eq!(changed.stats.editions_updated, 1);
    assert_eq!(f.num("SELECT page_count FROM editions WHERE id=1"), 2);
    assert_eq!(
        f.num("SELECT count(*) FROM jobs WHERE state='queued' AND dedupe_key='fingerprint:1'"),
        1
    );
}

#[test]
fn full_relink_conflict_copy_and_subtree_boundaries() {
    let f = Fixture::new();
    for p in ["A/one/1.jpg", "A/two/1.jpg", "AB/three/1.jpg"] {
        f.write(p, b"same");
    }
    f.run(Full);
    f.run(Verify);
    fs::rename(f.root.join("A"), f._tmp.path().join("old")).unwrap();
    f.write("A/new/1.jpg", b"same");
    let s = f.scan(Full, 8, Some("A"));
    assert_eq!(s.stats.editions_relinked, 1);
    assert_eq!(
        f.db.read(|c| list_issues(c, s.scan_id)).unwrap()[0].code,
        ErrorCode::Conflict
    );
    assert_eq!(
        f.num("SELECT count(*) FROM editions WHERE status='ok' AND rel_path='AB/three'"),
        1
    );
    f.write("copy/1.jpg", b"unique");
    f.run(Incremental);
    f.write("other/1.jpg", b"unique");
    let s = f.run(Incremental);
    assert_eq!((s.stats.editions_added, s.stats.editions_relinked), (1, 0));
}

#[test]
fn offline_cancel_ignore_and_rediscover() {
    let f = Fixture::new();
    f.write("分类/原册/1.jpg", b"safe");
    f.run(Full);
    f.run(Verify);
    let elsewhere = f._tmp.path().join("离线");
    fs::rename(&f.root, &elsewhere).unwrap();
    assert_eq!(
        run_scan(
            &f.db,
            &f.req(Incremental, 8, None),
            &AtomicBool::new(false),
            &|_| {}
        )
        .unwrap_err()
        .code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        f.num("SELECT count(*) FROM editions WHERE status='missing'"),
        0
    );
    fs::rename(elsewhere, &f.root).unwrap();
    fs::rename(f.root.join("分类/原册"), f.root.join("分类/新册")).unwrap();
    let cancel = AtomicBool::new(false);
    let s = run_scan(&f.db, &f.req(Full, 8, None), &cancel, &|_| {
        cancel.store(true, Ordering::Release)
    })
    .unwrap();
    assert_eq!(s.status, ScanOutcome::Cancelled);
    assert_eq!(s.stats.editions_missing, 0);
    assert_eq!(s.stats.editions_relinked, 0);
    assert_eq!(
        f.num("SELECT count(*) FROM editions WHERE rel_path='分类/原册' AND status='ok'"),
        1
    );
    f.run(Incremental);
    f.sql("INSERT INTO folder_rules(root_id,rel_path,meaning,source,updated_at) VALUES(1,'分类','ignore','manual',0)");
    assert_eq!(f.run(Incremental).stats.editions_missing, 1);
    assert_eq!(f.run(Incremental).stats.dirs_changed, 0);
    f.sql("DELETE FROM folder_rules");
    f.run(Incremental);
    assert_eq!(
        f.num("SELECT count(*) FROM editions WHERE status='ok' AND rel_path='分类/新册'"),
        1
    );
}

#[test]
fn volume_swap_before_publication_leaves_library_rows_untouched() {
    let f = Fixture::new();
    f.write("old/01.jpg", b"old");
    f.run(Full);
    let snapshots = f.strings("SELECT rel_path || ':' || mtime_ns FROM dirs ORDER BY rel_path");
    fs::remove_dir_all(f.root.join("old")).unwrap();
    f.write("new/01.jpg", b"new");

    let mut req = f.req(Incremental, 2, Some(""));
    req.expected_serial = Some(1);
    let probes = std::cell::Cell::new(0);
    let error = benzi_core::scan::run_scan_with_volume_probe(
        &f.db,
        &req,
        &AtomicBool::new(false),
        &|_| {},
        &|path| {
            assert_eq!(path, f.root);
            assert!(path.is_dir());
            let count = probes.get();
            probes.set(count + 1);
            Ok(if count == 0 { 1 } else { 2 })
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::LibraryOffline);
    assert_eq!(probes.get(), 2);
    assert_eq!(
        f.strings("SELECT rel_path || ':' || status FROM editions"),
        ["old:ok"]
    );
    assert_eq!(
        f.strings("SELECT rel_path || ':' || mtime_ns FROM dirs ORDER BY rel_path"),
        snapshots
    );
}

#[test]
fn volume_swap_after_staging_does_not_mark_missing() {
    let f = Fixture::new();
    f.write("old/01.jpg", b"old");
    f.run(Full);
    fs::remove_dir_all(f.root.join("old")).unwrap();
    f.write("new/01.jpg", b"new");

    let mut req = f.req(Incremental, 2, Some(""));
    req.expected_serial = Some(1);
    let probes = std::cell::Cell::new(0);
    let error = benzi_core::scan::run_scan_with_volume_probe(
        &f.db,
        &req,
        &AtomicBool::new(false),
        &|_| {},
        &|_| {
            let count = probes.get() + 1;
            probes.set(count);
            Ok(if count < 3 { 1 } else { 2 })
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::LibraryOffline);
    assert_eq!(probes.get(), 3);
    assert_eq!(
        f.strings("SELECT rel_path || ':' || status FROM editions"),
        ["old:ok"]
    );
}

#[test]
fn volume_swap_after_staging_does_not_publish_additions_without_missing() {
    let f = Fixture::new();
    f.write("new/01.jpg", b"new");
    let mut req = f.req(Incremental, 2, Some("new"));
    req.expected_serial = Some(1);
    let probes = std::cell::Cell::new(0);
    let error = benzi_core::scan::run_scan_with_volume_probe(
        &f.db,
        &req,
        &AtomicBool::new(false),
        &|_| {},
        &|_| {
            let count = probes.get() + 1;
            probes.set(count);
            Ok(if count < 3 { 1 } else { 2 })
        },
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::LibraryOffline);
    assert_eq!(probes.get(), 3);
    assert!(f.strings("SELECT rel_path FROM editions").is_empty());
}

#[test]
fn root_removed_during_check_or_verify_is_reported_offline() {
    for (mode, phase) in [(Incremental, "checking"), (Verify, "fingerprinting")] {
        let f = Fixture::new();
        f.write("分类/原册/1.jpg", b"safe");
        f.run(Full);
        let parked = f._tmp.path().join("离线");
        let checked = AtomicBool::new(false);
        let error = run_scan(
            &f.db,
            &f.req(mode, 8, None),
            &AtomicBool::new(false),
            &|progress| {
                if progress.phase == phase && !checked.swap(true, Ordering::Relaxed) {
                    fs::rename(&f.root, &parked).unwrap();
                }
            },
        )
        .unwrap_err();
        assert!(matches!(
            error.code(),
            ErrorCode::NotFound | ErrorCode::LibraryOffline
        ));
        assert_eq!(f.num("SELECT count(*) FROM editions WHERE status='ok'"), 1);
        assert_eq!(
            f.num("SELECT count(*) FROM scan_runs WHERE status='failed'"),
            1
        );
    }
}

#[cfg(windows)]
#[test]
fn incremental_relinks_case_only_directory_rename() {
    let f = Fixture::new();
    f.write("Series/Book/01.jpg", b"same");
    f.run(Full);
    f.run(Verify);
    fs::rename(f.root.join("Series"), f.root.join("temporary-name")).unwrap();
    fs::rename(f.root.join("temporary-name"), f.root.join("series")).unwrap();
    // 强制检查旧路径，复现 NTFS 仍能通过旧大小写列出目录的情况。
    f.sql("UPDATE dirs SET mtime_ns=-1");
    let summary = f.run(Incremental);
    assert_eq!(summary.stats.editions_added, 0);
    assert_eq!(summary.stats.editions_relinked, 1);
    assert_eq!(
        f.strings("SELECT id||':'||rel_path FROM editions WHERE status='ok'"),
        ["1:series/Book"]
    );
    assert_eq!(
        f.num("SELECT count(*) FROM dirs WHERE rel_path LIKE 'series/%'"),
        1
    );
}

#[test]
fn verify_same_name_replacement_and_damaged_archives() {
    let f = Fixture::new();
    let good = scan_support::archive(&[(b"p.jpg", b"aaa")], false);
    f.write("正常.zip", &good);
    for (i, offset) in [0, 12, 16].into_iter().enumerate() {
        let mut bad = good.clone();
        let end = bad.len() - 22;
        if offset == 0 {
            bad.truncate(end);
        } else {
            bad[end + offset..end + offset + 4].copy_from_slice(&((64u32 << 20) + 1).to_le_bytes());
        }
        f.write(&format!("坏{i}.zip"), &bad);
    }
    let full = f.run(Full);
    assert_eq!(full.status, ScanOutcome::Partial);
    assert_eq!(full.stats.issues, 3);
    assert_eq!(
        f.num(
            "SELECT count(*) FROM editions WHERE status='unreadable' AND error_code='corrupt_file'"
        ),
        3
    );
    let fp = f.strings("SELECT hex(fp) FROM editions WHERE status='ok'");
    f.write(
        "正常.zip",
        &scan_support::archive(&[(b"p.jpg", b"bbb")], false),
    );
    // 把目录时间恢复为入库快照，精确模拟不修改目录时间的同名覆盖。
    let parent_time = f.num("SELECT mtime_ns FROM dirs WHERE rel_path=''");
    let stamp = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(parent_time as u64);
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .access_mode(0x100)
            .custom_flags(0x02000000)
            .open(&f.root)
            .unwrap()
    };
    #[cfg(not(windows))]
    let handle = fs::File::open(&f.root).unwrap();
    handle.set_modified(stamp).unwrap();
    drop(handle);
    assert_eq!(f.run(Incremental).stats.dirs_changed, 0);
    let s = f.run(Verify);
    assert_eq!(s.stats.editions_updated, 1);
    assert_ne!(
        fp,
        f.strings("SELECT hex(fp) FROM editions WHERE status='ok'")
    );
}
#[test]
fn long_unicode_path_roundtrip() {
    let f = Fixture::new();
    let name = vec!["卷［１２］日本語📚".repeat(4); 9].join("/");
    f.write(&format!("{name}/頁.png"), b"page");
    assert!(
        f.root
            .join(&name)
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .count()
            > 260
    );
    f.run(Full);
    f.run(Incremental);
    assert_eq!(
        f.strings("SELECT rel_path FROM editions WHERE status='ok'"),
        [name]
    );
}

#[test]
fn new_nested_scope_and_return_to_same_path() {
    let f = Fixture::new();
    f.write("分类/系列/本/1.jpg", b"one");
    f.write("旁支/1.jpg", b"two");
    let scoped = f.scan(Incremental, 8, Some("分类/系列/本"));
    assert_eq!(scoped.stats.editions_added, 1);
    assert_eq!(f.strings("SELECT rel_path FROM editions"), ["分类/系列/本"]);
    assert_eq!(f.run(Incremental).stats.editions_added, 1);
    let park = f._tmp.path().join("移出");
    fs::rename(f.root.join("分类"), &park).unwrap();
    assert_eq!(f.run(Incremental).stats.editions_missing, 1);
    fs::rename(park, f.root.join("分类")).unwrap();
    assert_eq!(f.run(Incremental).stats.editions_relinked, 1);
}

#[test]
fn replacing_category_with_a_file_confirms_descendants_missing() {
    let f = Fixture::new();
    f.write("分类/架/本/1.jpg", b"A");
    f.run(Full);
    fs::rename(f.root.join("分类"), f._tmp.path().join("暂存")).unwrap();
    f.write("分类", b"txt");
    let s = f.run(Incremental);
    assert_eq!(s.status, ScanOutcome::Ok);
    assert_eq!(s.stats.editions_missing, 1);
    assert_eq!(f.num("SELECT count(*) FROM dirs"), 1);
}

fn prepare_publish_batches(f: &Fixture) {
    f.write("旧址/1.jpg", b"original");
    f.run(Full);
    f.run(Verify);
    fs::rename(f.root.join("旧址"), f.root.join("新址")).unwrap();
    f.write("另一本/1.jpg", b"new");
    f.sql("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1100)
        INSERT INTO works(title,title_norm,created_at,updated_at) SELECT '测试','测试',0,0 FROM n;
        INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT id,1,printf('absent%04d.zip',id),'测试','zip',1,0,1,0,0,1 FROM works WHERE id>1;
        UPDATE dirs SET mtime_ns=-1");
}

#[test]
fn cancel_after_first_batch_completes_publication() {
    let f = Fixture::new();
    prepare_publish_batches(&f);
    f.sql("CREATE TRIGGER hold_second_batch AFTER UPDATE OF status ON editions WHEN NEW.id=1100 AND NEW.status='missing'
        BEGIN SELECT sum(i) FROM (WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<1000000) SELECT i FROM n); END;");
    let cancel = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let worker =
            scope.spawn(|| run_scan(&f.db, &f.req(Full, 8, None), &cancel, &|_| {}).unwrap());
        while !worker.is_finished() {
            if f.num("SELECT count(*) FROM editions WHERE status='missing'") > 0 {
                cancel.store(true, Ordering::Release);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let s = worker.join().unwrap();
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(s.status, ScanOutcome::Ok);
        assert_eq!(s.stats.editions_missing, 1101);
        assert_eq!((s.stats.editions_relinked, s.stats.editions_added), (1, 1));
        assert_eq!(
            f.num("SELECT count(*) FROM editions WHERE status='missing'"),
            1100
        );
    });
}

#[test]
fn failed_publication_recovers_on_incremental_retry() {
    let clean = Fixture::new();
    let retry = Fixture::new();
    prepare_publish_batches(&clean);
    prepare_publish_batches(&retry);
    let reference = clean.run(Incremental);
    retry.sql(
        "CREATE TRIGGER fail_batch BEFORE UPDATE OF status ON editions
        WHEN NEW.id=1050 AND NEW.status='missing' BEGIN SELECT RAISE(ABORT,'injected'); END",
    );
    assert!(run_scan(
        &retry.db,
        &retry.req(Incremental, 8, None),
        &AtomicBool::new(false),
        &|_| {}
    )
    .is_err());
    assert_eq!(
        retry.num("SELECT count(*) FROM editions WHERE status='missing'"),
        1000
    );
    retry.sql("DROP TRIGGER fail_batch");
    let second = retry.run(Incremental);
    assert_eq!(second.stats.editions_relinked, 1);
    assert_eq!(
        second.stats.editions_relinked,
        reference.stats.editions_relinked
    );
    for query in [
        "SELECT count(*) FROM editions",
        "SELECT count(*) FROM works",
        "SELECT count(*) FROM editions WHERE status='missing'",
    ] {
        assert_eq!(retry.num(query), clean.num(query));
    }
    let identities =
        "SELECT id||':'||work_id||':'||rel_path||':'||status FROM editions ORDER BY id";
    assert_eq!(retry.strings(identities), clean.strings(identities));
    assert_eq!(retry.run(Incremental).stats.editions_added, 0);
}

#[test]
fn retry_removes_stale_series_for_unchanged_volume() {
    let f = Fixture::new();
    f.write("系列/1/01.jpg", b"one");
    f.write("系列/2/01.jpg", b"two");
    f.run(Full);
    let membership = "SELECT count(*) FROM work_series s JOIN editions e ON e.work_id=s.work_id
                      WHERE s.source='folder' AND e.rel_path='系列/1'";
    assert_eq!(f.num(membership), 1);

    fs::rename(f.root.join("系列/2"), f._tmp.path().join("移出")).unwrap();
    f.write("系列/新册/01.jpg", b"new");
    f.sql(
        "UPDATE dirs SET mtime_ns=-1 WHERE rel_path='系列';
        CREATE TRIGGER fail_missing BEFORE UPDATE OF status ON editions
        WHEN NEW.rel_path='系列/2' AND NEW.status='missing'
        BEGIN SELECT RAISE(ABORT,'injected'); END;",
    );
    assert!(run_scan(
        &f.db,
        &f.req(Incremental, 8, None),
        &AtomicBool::new(false),
        &|_| {}
    )
    .is_err());
    f.sql("DROP TRIGGER fail_missing");

    assert_eq!(f.run(Incremental).status, ScanOutcome::Ok);
    assert_eq!(f.num(membership), 0);
    assert_eq!(
        f.strings("SELECT kind FROM dirs WHERE rel_path='系列'"),
        ["category"]
    );
}

#[test]
fn two_handles_to_one_database_return_busy() {
    let f = Fixture::new();
    let second = LibraryDb::open(f._tmp.path().join("db/.")).unwrap();
    let req = f.req(Full, 1, None);
    let cancel = AtomicBool::new(false);
    let called = AtomicBool::new(false);
    run_scan(&f.db, &req, &cancel, &|_| {
        let error = std::thread::scope(|scope| {
            scope
                .spawn(|| run_scan(&second, &req, &cancel, &|_| {}))
                .join()
                .unwrap()
        })
        .unwrap_err();
        assert_eq!(error.code(), ErrorCode::Busy);
        called.store(true, Ordering::Relaxed);
    })
    .unwrap();
    assert!(called.load(Ordering::Relaxed));
    assert!(run_scan(&second, &req, &cancel, &|_| {}).is_ok());
}

#[test]
fn replacement_at_missing_path_has_its_own_user_data() {
    for fingerprinted in [true, false] {
        let f = Fixture::new();
        f.write("原址/1.jpg", b"old");
        f.run(Full);
        if fingerprinted {
            f.run(Verify);
        }
        f.sql("UPDATE works SET rating=10,rating_source='manual';
            INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('personal','测试','测试',0);
            INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(1,1,'manual',0);
            INSERT INTO progress(edition_id,page,page_count,updated_at) VALUES(1,0,1,0)");
        let parked = f._tmp.path().join("暂存");
        fs::rename(f.root.join("原址"), &parked).unwrap();
        assert_eq!(f.run(Incremental).stats.editions_missing, 1);
        f.write("原址/1.jpg", if fingerprinted { b"new" } else { b"old" });
        let result = f.run(Incremental);
        assert_eq!(
            (result.stats.editions_added, result.stats.editions_relinked),
            (1, 0)
        );
        assert_eq!(
            f.num(
                "SELECT count(*) FROM editions e JOIN works w ON w.id=e.work_id
            LEFT JOIN work_tags t ON t.work_id=w.id LEFT JOIN progress p ON p.edition_id=e.id
            WHERE e.rel_path='原址' AND e.status='ok' AND e.id<>1 AND w.id<>1 AND w.rating IS NULL
            AND t.tag_id IS NULL AND p.page IS NULL"
            ),
            1
        );
        assert_eq!(
            f.num(
                "SELECT count(*) FROM editions e JOIN works w ON w.id=e.work_id
            JOIN work_tags t ON t.work_id=w.id JOIN progress p ON p.edition_id=e.id
            WHERE e.id=1 AND e.status='missing' AND w.rating=10 AND t.tag_id=1 AND p.page=0"
            ),
            1
        );
        if fingerprinted {
            fs::rename(parked, f.root.join("新址")).unwrap();
            assert_eq!(f.run(Incremental).stats.editions_relinked, 1);
            assert_eq!(
                f.num("SELECT id FROM editions WHERE rel_path='新址' AND status='ok'"),
                1
            );
        }
    }
}

#[cfg(any(windows, unix))]
#[test]
fn non_unicode_name_is_skipped_and_recorded() {
    let f = Fixture::new();
    f.write("本/01.jpg", b"A");
    #[cfg(windows)]
    let name = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xd800, 46, 106, 112, 103])
    };
    #[cfg(unix)]
    let name = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(b"\xff.jpg".to_vec())
    };
    fs::write(f.root.join("本").join(name), b"B").unwrap();
    let summary = f.run(Full);
    assert_eq!(summary.status, ScanOutcome::Partial);
    assert_eq!(
        f.db.read(|c| list_issues(c, summary.scan_id)).unwrap()[0].code,
        ErrorCode::PathNotUnicode
    );
    assert_eq!(f.num("SELECT page_count FROM editions"), 1);
    assert_eq!(f.run(Verify).stats.editions_updated, 1);
}
#[cfg(windows)]
#[test]
fn unreadable_subtree_keeps_editions() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    f.write("受限/藏书/1.jpg", b"x");
    f.run(Full);
    let handle = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x02000000)
        .open(f.root.join("受限"))
        .unwrap();
    for mode in [Full, Incremental] {
        f.sql("UPDATE dirs SET mtime_ns=-1");
        let s = f.run(mode);
        assert_eq!(s.status, ScanOutcome::Partial);
        assert!(s.stats.issues > 0);
        assert_eq!(f.num("SELECT count(*) FROM editions WHERE status='ok'"), 1);
    }
    drop(handle);
}

fn tree_totals(root: &Path) -> (usize, usize, u64, std::time::SystemTime) {
    let stamp = fs::metadata(root).unwrap().modified().unwrap();
    let mut paths = vec![root.to_path_buf()];
    let (mut files, mut dirs, mut bytes) = (0, 0, 0);
    while let Some(p) = paths.pop() {
        dirs += 1;
        for entry in fs::read_dir(p).unwrap() {
            let e = entry.unwrap();
            let ty = e.file_type().unwrap();
            if ty.is_dir() && !ty.is_symlink() {
                paths.push(e.path());
            } else if ty.is_file() {
                files += 1;
                bytes += e.metadata().unwrap().len();
            }
        }
    }
    (files, dirs, bytes, stamp)
}
#[test]
fn valid_zero_page_archive_is_skipped_and_historical_record_cleaned() {
    let f = Fixture::new();
    let empty_zip =
        scan_support::archive(&[(b"source.psd", b"psd"), (b"readme.txt", b"hi")], false);
    let comic_zip = scan_support::archive(&[(b"001.jpg", b"img")], false);
    f.write("mixed/empty_psd.zip", &empty_zip);
    f.write("mixed/valid_comic.zip", &comic_zip);
    f.write("mixed/corrupt.cbz", b"not-a-zip");
    // 预置一条历史 0 页压缩包脏记录，验证重新全扫后会被自动清理。
    f.sql(
        "INSERT INTO scan_runs(root_id,mode,started_at,status,threads) VALUES(1,'full',0,'ok',1);
         INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(99,'empty_psd','empty_psd',0,0);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,status,added_at,updated_at,seen_scan_id)
         VALUES(99,99,1,'mixed/empty_psd.zip','empty_psd','zip',1,1,0,'ok',0,0,1);",
    );
    let summary = f.run(Full);
    // 损坏压缩包仍应产生扫描问题，不静默吞错。
    assert!(summary.stats.issues > 0);
    assert_eq!(
        f.strings("SELECT rel_path FROM editions ORDER BY rel_path"),
        ["mixed/corrupt.cbz", "mixed/valid_comic.zip"]
    );
    assert_eq!(f.num("SELECT count(*) FROM works WHERE id=99"), 0);
    assert_eq!(
        f.num("SELECT count(*) FROM editions WHERE rel_path='mixed/empty_psd.zip'"),
        0
    );
}

#[test]
fn zero_page_recheck_is_scoped_and_idempotent() {
    for mode in [Incremental, Full] {
        let f = Fixture::new();
        let normal = scan_support::archive(&[(b"1.png", b"x")], false);
        let empty = scan_support::archive(&[(b"notes.txt", b"text")], false);
        for name in [
            "a.zip",
            "b.cbz",
            "keep.zip",
            "bad.zip",
            "missing.zip",
            "fixed.cbz",
        ] {
            f.write(&format!("books/inner/{name}"), &normal);
        }
        f.write("outside/c.zip", &normal);
        f.write("books/ignored/d.zip", &normal);
        f.run(Full);
        f.sql("UPDATE editions SET page_count=0 WHERE name!='keep';
            UPDATE editions SET status='missing',missing_since=1 WHERE name='missing';
            UPDATE editions SET work_id=(SELECT work_id FROM editions WHERE name='keep') WHERE name='b';
            INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(900,'orphan','orphan',0,0);
            INSERT INTO series(id,name,name_norm,search_key,source,created_at)
            VALUES(901,'related','related','related','folder',0),(902,'manual','manual','manual','manual',0),
                  (903,'unrelated','unrelated','unrelated','folder',0);
            INSERT INTO work_series(work_id,series_id,source) SELECT work_id,901,'folder' FROM editions WHERE name='a';
            INSERT INTO work_series(work_id,series_id,source) SELECT work_id,902,'manual' FROM editions WHERE name='a';
            INSERT INTO folder_rules(root_id,rel_path,meaning,source,updated_at) VALUES(1,'books/ignored','ignore','manual',0)");
        for p in [
            "books/inner/a.zip",
            "books/inner/b.cbz",
            "outside/c.zip",
            "books/ignored/d.zip",
            "books/inner/missing.zip",
        ] {
            f.write(p, &empty);
        }
        f.write("books/inner/bad.zip", b"broken");
        let mut data =
            scan_support::archive(&[(b"old.jpg", &[1; 2048]), (b"extra.jpg", b"stale")], false);
        data[..normal.len()].copy_from_slice(&normal);
        f.write("books/inner/fixed.cbz", &data);
        for _ in 0..2 {
            f.scan(mode, 2, Some("books"));
            assert_eq!(
                f.strings("SELECT name FROM editions ORDER BY name"),
                ["bad", "c", "d", "fixed", "keep", "missing"]
            );
            assert_eq!(f.num("SELECT count(*) FROM works WHERE id=900"), 1);
            assert_eq!(f.num("SELECT count(*) FROM works w JOIN editions e ON w.id=e.work_id WHERE e.name='keep'"),1);
            assert_eq!(
                f.strings("SELECT name FROM series ORDER BY name"),
                ["manual", "unrelated"]
            );
            assert_eq!(
                f.num("SELECT page_count FROM editions WHERE name='fixed'"),
                1
            );
            assert_eq!(
                f.num("SELECT count(*) FROM editions WHERE name='fixed' AND fp IS NOT NULL"),
                1
            );
            assert_eq!(
                fs::read(f.root.join("books/inner/fixed.cbz")).unwrap(),
                data
            );
        }
    }
}

#[test]
fn unchanged_directory_only_opens_historical_zero_page_archives() {
    let f = Fixture::new();
    let normal = scan_support::archive(&[(b"a.jpg", b"ok")], false);
    f.write("zero.zip", &normal);
    f.write("untouched.zip", &normal);
    f.write("historical.zip", &normal);
    f.write(".hidden.zip", &scan_support::archive(&[], false));
    f.run(Full);
    f.sql(
        "UPDATE editions SET page_count=0 WHERE name='zero';
           UPDATE editions SET rel_path='.hidden.zip', name='hidden', page_count=0
           WHERE name='historical'",
    );
    let time = fs::metadata(&f.root).unwrap().modified().unwrap();
    f.write("zero.zip", &scan_support::archive(&[], false));
    f.write("untouched.zip", b"would fail if opened");
    assert_eq!(fs::metadata(&f.root).unwrap().modified().unwrap(), time);
    for _ in 0..2 {
        let result = f.run(Incremental);
        assert_eq!(result.files_listed, 0);
        assert_eq!(result.stats.issues, 0);
        assert_eq!(
            f.strings("SELECT name FROM editions ORDER BY name"),
            ["hidden", "untouched"]
        );
        assert_eq!(f.num("SELECT count(*) FROM works"), 2);
    }
}

#[test]
fn folder_series_stays_when_membership_moves_during_scan() {
    let f = Fixture::new();
    for dir in ["left/shared/1", "left/shared/2"] {
        f.write(&format!("{dir}/1.jpg"), b"img");
    }
    f.run(Full);
    f.sql("UPDATE series SET created_at=123 WHERE name='shared'");
    let original_id = f.num("SELECT id FROM series WHERE name='shared'");
    fs::create_dir_all(f.root.join("left/shared/notes")).unwrap();
    for dir in ["right/shared/1", "right/shared/2"] {
        f.write(&format!("{dir}/1.jpg"), b"img");
    }
    f.run(Full);
    assert_eq!(
        f.num("SELECT id FROM series WHERE name='shared'"),
        original_id
    );
    assert_eq!(
        f.num("SELECT created_at FROM series WHERE name='shared'"),
        123
    );
    assert_eq!(f.num("SELECT count(*) FROM work_series WHERE series_id=(SELECT id FROM series WHERE name='shared')"), 2);
}

#[test]
fn nested_single_work_folder_does_not_create_empty_series() {
    use benzi_core::db::repo::tags;

    let f = Fixture::new();
    // 场景 A：父目录无图，仅含单个数字命名的子作品目录。
    f.write("nested_single/01/001.jpg", b"img");
    // 场景 B：父目录有图，仅含一个无图子目录（有效作品数仍为 1）。
    f.write("parent_with_empty_sub/001.jpg", b"img");
    fs::create_dir_all(f.root.join("parent_with_empty_sub/notes")).unwrap();
    // 本轮没有影响这两个系列，不能跨范围清理。
    f.sql(
        "INSERT INTO series(id,name,name_norm,search_key,source,created_at)
         VALUES(10,'auto_empty','auto_empty','auto_empty','folder',0),
               (11,'manual_empty','manual_empty','manual_empty','manual',0);",
    );
    let summary = f.run(Full);
    assert_eq!(summary.status, ScanOutcome::Ok);
    assert_eq!(
        f.strings("SELECT rel_path FROM editions ORDER BY rel_path"),
        ["nested_single/01", "parent_with_empty_sub"]
    );
    assert_eq!(
        f.strings("SELECT rel_path||'='||kind FROM dirs WHERE rel_path IN ('nested_single','parent_with_empty_sub') ORDER BY rel_path"),
        ["nested_single=category", "parent_with_empty_sub=multivolume"]
    );
    assert_eq!(f.num("SELECT count(*) FROM work_series"), 0);
    assert_eq!(
        f.strings("SELECT name FROM series ORDER BY name"),
        ["auto_empty", "manual_empty"]
    );
    // 即使库里仍残留一条 source='folder' 且 0 本的脏系列，list_series 也不应返回它。
    f.sql(
        "INSERT INTO series(id,name,name_norm,search_key,source,created_at)
         VALUES(12,'legacy_zero','legacy_zero','legacy_zero','folder',0);",
    );
    let visible: Vec<String> =
        f.db.read(|c| tags::list_series(c, None, 20))
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
    assert_eq!(visible, ["manual_empty"]);
}

#[test]
#[ignore = "显式检查环境变量指定的只读资料库"]
fn configured_library_stays_read_only() {
    let Some(path) = std::env::var_os("BENZI_LIBRARY") else {
        return;
    };
    let mut f = Fixture::new();
    f.root = PathBuf::from(path);
    let before = tree_totals(&f.root);
    let full = f.run(Full);
    let inc = f.run(Incremental);
    assert_ne!(full.status, ScanOutcome::Failed);
    assert_eq!(inc.stats.editions_missing, 0);
    assert_eq!(before, tree_totals(&f.root));
}
