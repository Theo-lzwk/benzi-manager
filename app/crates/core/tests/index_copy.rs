use benzi_core::{
    db::{
        repo::{settings, RootId},
        LibraryDb,
    },
    fingerprint::{folder_fp, FP_ALGO},
    index_copy,
    scan::{run_scan, ScanMode, ScanOutcome, ScanRequest},
};
use rusqlite::params;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Instant, SystemTime},
};

const ROOT: RootId = RootId(1);
const COPY_SUMMARY: index_copy::CopySummary = index_copy::CopySummary {
    written_at: 0,
    works: 1,
    editions: 1,
};

fn db_at(dir: &Path) -> LibraryDb {
    let db = LibraryDb::open(dir).unwrap();
    db.write(|tx| {
        tx.execute("INSERT INTO volumes(serial,last_seen_at) VALUES(1,0)", [])?;
        tx.execute(
            "INSERT INTO roots(volume_id,rel_path,display_name,added_at) VALUES(1,'','合成根',0)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    db
}
fn scan(db: &LibraryDb, root: &Path, mode: ScanMode) {
    let summary = run_scan(
        db,
        &ScanRequest {
            root_id: ROOT,
            root_path: root.to_owned(),
            mode,
            threads: 4,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    assert_eq!(summary.status, ScanOutcome::Ok);
}
fn set_enabled(db: &LibraryDb, enabled: bool) {
    db.write(move |tx| {
        let mut opts = settings::get(tx)?;
        opts.library_index_copy = enabled;
        settings::set(tx, &opts, 1)
    })
    .unwrap();
}
fn sql(db: &LibraryDb, statement: &'static str) {
    db.write(move |tx| Ok(tx.execute_batch(statement)?))
        .unwrap();
}
fn number(db: &LibraryDb, query: &str) -> i64 {
    db.read(|c| Ok(c.query_row(query, [], |r| r.get(0))?))
        .unwrap()
}

#[test]
fn root_folder_copy_restores_after_mtime_changes_without_rehashing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("合成单本根");
    let data = temp.path().join("data");
    page(&root, "", b"synthetic page");
    let source = db_at(&data);
    scan(&source, &root, ScanMode::Incremental);
    sql(&source, "UPDATE works SET rating=8,rating_source='manual';
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'ip','合成标签','合成标签',0);
        INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(1,1,'manual',1,0);
        UPDATE editions SET fp_at=42");
    let fingerprint = |db: &LibraryDb| {
        db.read(|c| {
            Ok(
                c.query_row("SELECT fp FROM editions WHERE rel_path=''", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })?,
            )
        })
        .unwrap()
    };
    let saved_fp = fingerprint(&source);
    let saved_mtime = number(&source, "SELECT mtime_ns FROM editions WHERE rel_path=''");
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    scan(&source, &root, ScanMode::Incremental);
    assert_ne!(
        number(&source, "SELECT mtime_ns FROM dirs WHERE rel_path=''"),
        saved_mtime
    );
    assert_eq!(
        number(&source, "SELECT fp_at FROM editions WHERE rel_path=''"),
        42
    );
    assert_eq!(
        number(
            &source,
            "SELECT count(*) FROM jobs WHERE kind='fingerprint'"
        ),
        0
    );
    assert_eq!(fingerprint(&source), saved_fp);

    drop(source);
    fs::remove_dir_all(&data).unwrap();
    let db = db_at(&data);
    let copy = index_copy::load(&root).unwrap().unwrap();
    db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
        .unwrap();
    scan(&db, &root, ScanMode::Full);
    assert_ne!(
        number(&db, "SELECT mtime_ns FROM editions WHERE rel_path=''"),
        saved_mtime
    );
    assert_eq!(number(&db, "SELECT count(fp) FROM editions"), 0);
    assert_eq!(
        db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
            .unwrap(),
        (1, 1)
    );
    assert_eq!(fingerprint(&db), saved_fp);
    assert_eq!(
        number(&db, "SELECT count(*) FROM jobs WHERE kind='fingerprint'"),
        0
    );
    assert_eq!(
        number(&db, "SELECT rating FROM works WHERE rating_source='manual'"),
        8
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM work_tags JOIN tags ON tags.id=tag_id
        WHERE tags.name='合成标签' AND source='manual' AND confirmed=1"
        ),
        1
    );
}

fn page(root: &Path, book: &str, bytes: &[u8]) {
    let path = root.join(book);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("01.jpg"), bytes).unwrap();
}
fn files(root: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    fn visit(base: &Path, dir: &Path, list: &mut BTreeMap<PathBuf, (u64, SystemTime)>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            if meta.is_dir() {
                visit(base, &e.path(), list)
            } else {
                list.insert(
                    e.path().strip_prefix(base).unwrap().into(),
                    (meta.len(), meta.modified().unwrap()),
                );
            }
        }
    }
    let mut list = BTreeMap::new();
    visit(root, root, &mut list);
    list
}

#[test]
fn restore_prunes_pending_alias_and_veto_but_keeps_other_suggestions() {
    use benzi_core::db::repo::{suggestions, tag_aliases, tags::TagNamespace as Ns, WorkId};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("合成根");
    page(&root, "[合成作者] 合成标题 (合成旧原作) [AI生成]", b"one");
    let source = db_at(&temp.path().join("source"));
    scan(&source, &root, ScanMode::Full);
    sql(&source, "INSERT INTO tags(namespace,name,name_norm,created_at)
        VALUES('ip','合成旧原作','合成旧原作',0),('author','合成作者','合成作者',0);
        INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(1,1,'filename',1,0);
        INSERT INTO tag_vetoes VALUES(1,2,0)");
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    let copy = index_copy::load(&root).unwrap().unwrap();

    let db = db_at(&temp.path().join("target"));
    db.write(|tx| {
        tag_aliases::upsert(tx, None, "合成旧原作", Some((Ns::Ip, "合成新原作")), 1)?;
        index_copy::hold_registration(tx, ROOT, COPY_SUMMARY)
    })
    .unwrap();
    scan(&db, &root, ScanMode::Full);
    benzi_core::suggestions::generate(&db, &[], || false, |_| {}).unwrap();
    let pending = || {
        db.read(|conn| suggestions::for_work(conn, WorkId(1)))
            .unwrap()
    };
    let mut expected = pending();
    assert!(expected
        .iter()
        .any(|s| s.namespace == Ns::Ip && s.name == "合成新原作"));
    assert!(expected
        .iter()
        .any(|s| s.namespace == Ns::Author && s.name == "合成作者"));
    expected.retain(|s| !matches!(s.namespace, Ns::Ip | Ns::Author));
    assert!(!expected.is_empty());
    db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
        .unwrap();
    assert_eq!(pending(), expected);
}

#[test]
fn synthetic_round_trip_and_merge() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("合成根");
    page(&root, "合成甲", b"one");
    page(&root, "合成乙", b"two");
    let before = files(&root);
    let data = temp.path().join("data");
    let db = db_at(&data);
    assert!(index_copy::load(&root).unwrap().is_none());
    scan(&db, &root, ScanMode::Full);
    sql(&db,"UPDATE works SET rating=8,rating_source='manual',title='合成标题';
      UPDATE editions SET fp=zeroblob(16),fp_algo=1;
      INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('ip','甲','甲',0),('ip','乙','乙',0),('ip','丙','丙',0);
      INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(1,1,'filename',1,0),(1,2,'filename',0,0);
      INSERT INTO tag_vetoes VALUES(1,3,0);
      INSERT INTO page_favorites VALUES(1,1,1,'synthetic.jpg',0,81);
      INSERT INTO progress VALUES(1,0,1,80);
      INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned) VALUES(1,1,10001,0,0,0,1,2);
      INSERT INTO series(name,name_norm,source,created_at) VALUES('系列','系列','manual',0);
      INSERT INTO work_series VALUES(1,1,2.5,'manual');
      INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at) VALUES(1,'示例','ignore',NULL,'manual',5)");
    index_copy::save(&db, ROOT, &root).unwrap();
    assert_eq!(before, files(&root));
    assert!(!root.join(".benzi").exists());
    set_enabled(&db, true);
    assert!(db
        .write(|tx| index_copy::tracking::claim_due(tx, ROOT, 0))
        .unwrap());
    index_copy::save(&db, ROOT, &root).unwrap();
    let mut after = files(&root);
    assert!(after.remove(Path::new(".benzi/index.json.gz")).is_some());
    assert_eq!(after, before);
    set_enabled(&db, false);
    let frozen = files(&root);
    index_copy::save(&db, ROOT, &root).unwrap();
    assert_eq!(frozen, files(&root));
    drop(db);
    fs::remove_dir_all(&data).unwrap();
    let db = db_at(&data);
    let copy = index_copy::load(&root).unwrap().unwrap();
    assert_eq!(copy.counts(), (2, 2));
    db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
        .unwrap();
    page(&root, "合成新增", b"three");
    page(&root, ".benzi/模拟干扰", b"ignored");
    scan(&db, &root, ScanMode::Full);
    scan(&db, &root, ScanMode::Incremental);
    assert_eq!(number(&db, "SELECT count(*) FROM editions"), 3);
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM dirs WHERE rel_path LIKE '.benzi%'"
        ),
        0
    );
    assert_eq!(
        number(&db, "SELECT count(*) FROM jobs WHERE kind='fingerprint'"),
        0
    );
    let outcome = db
        .write(move |tx| index_copy::restore(tx, ROOT, &copy))
        .unwrap();
    assert_eq!(outcome, (2, 2));
    assert_eq!(
        number(&db, "SELECT count(*) FROM editions WHERE fp=zeroblob(16)"),
        2
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM jobs j JOIN editions e ON e.id=j.target_id
             WHERE j.kind='cover' AND j.state='queued' AND e.fp=zeroblob(16)"
        ),
        2
    );
    assert_eq!(
        number(&db, "SELECT count(*) FROM jobs WHERE kind='fingerprint'"),
        1
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM works WHERE rating=8 AND rating_source='manual'"
        ),
        2
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM work_tags WHERE confirmed=1 AND source='filename'"
        ),
        1
    );
    assert_eq!(
        number(&db, "SELECT count(*) FROM work_tags WHERE confirmed=0"),
        0
    );
    assert_eq!(
        number(
            &db,
            "SELECT created_at FROM page_favorites WHERE page_name='synthetic.jpg'"
        ),
        81
    );
    assert_eq!(number(&db, "SELECT updated_at FROM progress"), 80);
    assert_eq!(number(&db, "SELECT pages_turned FROM reading_sessions"), 2);
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM work_series WHERE ordinal=2.5 AND source='manual'"
        ),
        1
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM folder_rules WHERE rel_path='示例'"
        ),
        1
    );
    sql(&db,"UPDATE works SET rating=4,rating_source='manual';
        UPDATE page_favorites SET created_at=151;
        UPDATE progress SET updated_at=150;
        INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('ip','新','新',1);
        INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) SELECT work_id,(SELECT max(id) FROM tags),'manual',1,0 FROM work_tags;
        INSERT INTO tag_vetoes SELECT work_id,(SELECT max(id) FROM tags),0 FROM tag_vetoes;
        UPDATE folder_rules SET rel_path='保留'");
    let copy = index_copy::load(&root).unwrap().unwrap();
    db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
        .unwrap();
    assert_eq!(number(&db, "SELECT count(*) FROM works WHERE rating=4"), 3);
    assert_eq!(
        number(&db, "SELECT sum(created_at) FROM page_favorites"),
        151
    );
    assert_eq!(number(&db, "SELECT updated_at FROM progress"), 150);
    assert_eq!(number(&db, "SELECT count(*) FROM reading_sessions"), 1);
    assert_eq!(number(&db, "SELECT count(*) FROM work_tags"), 2);
    assert_eq!(number(&db, "SELECT count(*) FROM tag_vetoes"), 2);
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM folder_rules WHERE rel_path='保留'"
        ),
        1
    );
}
#[test]
fn only_identical_files_reuse_fingerprints_and_siblings_rejoin_one_work() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    for n in 1..=5 {
        page(&root, &format!("book{n}"), b"page");
    }
    let source = db_at(&temp.path().join("source"));
    scan(&source, &root, ScanMode::Full);
    sql(&source,"UPDATE editions SET work_id=1 WHERE rel_path='book2';
        DELETE FROM works WHERE NOT EXISTS(SELECT 1 FROM editions WHERE work_id=works.id);
        UPDATE editions SET fp=zeroblob(16),fp_algo=1;
        UPDATE editions SET size_bytes=size_bytes+1 WHERE rel_path='book3';
        UPDATE editions SET mtime_ns=mtime_ns-1 WHERE rel_path='book4';
        UPDATE editions SET format='cbz' WHERE rel_path='book5';
        INSERT INTO roots(volume_id,rel_path,display_name,added_at) VALUES(1,'sibling','合成另根',0);
        INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        VALUES(1,2,'private-to-second','合成另根版本','folder',4,0,1,0,0,1);
        INSERT INTO progress SELECT id,0,1,100 FROM editions WHERE root_id=2");
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    let copy = index_copy::load(&root).unwrap().unwrap();
    assert_eq!(copy.counts(), (4, 5));
    let db = db_at(&temp.path().join("target"));
    db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
        .unwrap();
    scan(&db, &root, ScanMode::Full);
    assert_eq!(
        db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
            .unwrap(),
        (2, 1)
    );
    assert_eq!(
        number(
            &db,
            "SELECT count(DISTINCT work_id) FROM editions WHERE rel_path IN ('book1','book2')"
        ),
        1
    );
    assert_eq!(
        number(&db, "SELECT count(*) FROM jobs WHERE kind='fingerprint'"),
        3
    );
    assert_eq!(number(&db, "SELECT count(*) FROM progress"), 0);
}

#[test]
fn restores_work_favorite_when_original_edition_is_missing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    for book in ["a", "b"] {
        page(&root, book, b"synthetic");
    }
    let source = db_at(&temp.path().join("source"));
    scan(&source, &root, ScanMode::Full);
    sql(&source, "UPDATE editions SET work_id=1; DELETE FROM works WHERE id<>1;
        INSERT INTO page_favorites SELECT 1,work_id,id,'01.jpg',0,81 FROM editions WHERE rel_path='a'");
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    let copy = index_copy::load(&root).unwrap().unwrap();
    fs::rename(root.join("a"), temp.path().join("removed")).unwrap();
    let db = db_at(&temp.path().join("target"));
    db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
        .unwrap();
    scan(&db, &root, ScanMode::Full);
    db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
        .unwrap();
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM page_favorites f JOIN editions e USING(work_id)
        WHERE e.rel_path='b' AND f.edition_id IS NULL AND f.page_name='01.jpg' AND f.created_at=81"
        ),
        1
    );
}

#[test]
fn legacy_copy_keeps_separate_work_with_favorites() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    for book in ["a", "b"] {
        page(&root, book, b"synthetic");
    }
    let source = db_at(&temp.path().join("source"));
    scan(&source, &root, ScanMode::Full);
    sql(&source,"UPDATE editions SET work_id=1; DELETE FROM works WHERE id<>1; UPDATE works SET rating=6,rating_source='manual'");
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    let file = root.join(".benzi/index.json.gz");
    let mut json: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(fs::File::open(&file).unwrap()))
            .unwrap();
    json["format"] = 1.into();
    json["works"][0]["rating"] = 17.into();
    json["folderRules"] = serde_json::json!([
        {"relPath":"synthetic","meaning":"rating","value":"9","source":"manual","updatedAt":1},
        {"relPath":"local","meaning":"rating","value":"17","source":"manual","updatedAt":1}
    ]);
    json["works"][0]
        .as_object_mut()
        .unwrap()
        .remove("favorites")
        .unwrap();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(json.to_string().as_bytes()).unwrap();
    let original = gzip.finish().unwrap();
    fs::write(&file, &original).unwrap();
    let copy = index_copy::load(&root).unwrap().unwrap();
    let db = db_at(&temp.path().join("target"));
    set_enabled(&db, true);
    assert!(index_copy::save(&db, ROOT, &root).is_err());
    assert_eq!(fs::read(&file).unwrap(), original);
    db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
        .unwrap();
    scan(&db, &root, ScanMode::Full);
    sql(
        &db,
        "INSERT INTO folder_rules(root_id,rel_path,meaning,value,source,updated_at)
         VALUES(1,'local','rating','7','manual',2)",
    );
    sql(&db,"INSERT INTO page_favorites SELECT 1,work_id,id,'synthetic.jpg',0,1 FROM editions WHERE work_id=2");
    db.write(move |tx| index_copy::restore(tx, ROOT, &copy))
        .unwrap();
    assert_eq!(
        number(
            &db,
            "SELECT count(*) FROM works WHERE rating=9 AND rating_source='manual'"
        ),
        2
    );
    assert_eq!(
        number(
            &db,
            "SELECT value+0 FROM folder_rules WHERE rel_path='synthetic'"
        ),
        5
    );
    assert_eq!(
        number(
            &db,
            "SELECT value+0 FROM folder_rules WHERE rel_path='local'"
        ),
        7
    );
    assert_eq!(fs::read(&file).unwrap(), original);
    // 完整恢复后若另一份旧副本替换了原件，之前的恢复记录不可放行。
    json["works"][0]["rating"] = 9.into();
    let mut other = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    other.write_all(json.to_string().as_bytes()).unwrap();
    let changed = other.finish().unwrap();
    fs::write(&file, &changed).unwrap();
    assert!(index_copy::save(&db, ROOT, &root).is_err());
    assert_eq!(fs::read(&file).unwrap(), changed);
    fs::write(&file, original).unwrap();
    index_copy::save(&db, ROOT, &root).unwrap();
    let upgraded: serde_json::Value =
        serde_json::from_reader(flate2::read::GzDecoder::new(fs::File::open(file).unwrap()))
            .unwrap();
    assert_eq!(upgraded["format"], 2);
    assert_eq!(upgraded["works"][0]["rating"], 9);
    assert_eq!(number(&db, "SELECT work_id FROM page_favorites"), 2);
}

#[test]
fn corrupt_and_future_copies_are_rejected() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join(".benzi");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("index.json.gz");
    let db = db_at(&temp.path().join("db"));
    set_enabled(&db, true);
    let unchanged = || {
        let old = fs::read(&file).unwrap();
        assert!(index_copy::save(&db, ROOT, temp.path()).is_err());
        assert_eq!(fs::read(&file).unwrap(), old);
    };
    fs::write(&file, b"broken").unwrap();
    unchanged();
    assert!(index_copy::load(temp.path()).is_err());
    let rule = serde_json::json!({"relPath":"synthetic","meaning":"ignore","value":null,
        "source":"manual","updatedAt":0});
    for (format, rules) in [(0, vec![]), (2, vec![rule.clone(), rule]), (3, vec![])] {
        let copy = serde_json::json!({"format":format,"appVersion":"test","writtenAt":0,
            "editions":[],"works":[],"folderRules":rules});
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(copy.to_string().as_bytes()).unwrap();
        fs::write(&file, gzip.finish().unwrap()).unwrap();
        unchanged();
        assert_eq!(
            index_copy::load(temp.path()).err().unwrap().kind(),
            std::io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn incomplete_registration_preserves_original() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    page(&root, "synthetic", b"page");
    let source = db_at(&temp.path().join("source"));
    scan(&source, &root, ScanMode::Full);
    set_enabled(&source, true);
    index_copy::save(&source, ROOT, &root).unwrap();
    let file = root.join(".benzi/index.json.gz");
    let old = fs::read(&file).unwrap();
    for restore in [true, false] {
        let db = db_at(&temp.path().join(format!("db-{restore}")));
        set_enabled(&db, true);
        db.write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
            .unwrap();
        index_copy::save(&db, ROOT, &root).unwrap();
        assert_eq!(fs::read(&file).unwrap(), old);
        let copy = index_copy::load(&root).unwrap().unwrap();
        db.write(move |tx| {
            if restore {
                index_copy::restore(tx, ROOT, &copy)?;
            } else {
                index_copy::finish_registration(tx, ROOT)?;
            }
            Ok(())
        })
        .unwrap();
        index_copy::save(&db, ROOT, &root).unwrap();
        assert_eq!(fs::read(&file).unwrap(), old);
    }
}

#[test]
fn deadline_tracks_last_committed_change() {
    let temp = tempfile::tempdir().unwrap();
    let db = db_at(&temp.path().join("data"));
    let root = temp.path().join("root");
    page(&root, "合成", b"x");
    scan(&db, &root, ScanMode::Full);
    set_enabled(&db, true);
    db.write(|tx| index_copy::tracking::claim_due(tx, ROOT, 0))
        .unwrap();
    for n in 1..=3 {
        db.write(move |tx| {
            tx.execute("UPDATE works SET rating=?1", [n])?;
            let changed: i64 = tx.query_row("SELECT changed FROM copy_dirty", [], |r| r.get(0))?;
            assert!(changed > 30_001);
            if n < 3 {
                // 模拟上一条变化已经接近截止时间，下一条必须推迟领取。
                tx.execute("UPDATE copy_dirty SET changed=1", [])?;
            }
            Ok(())
        })
        .unwrap();
        assert!(db
            .write(|tx| index_copy::tracking::due_roots(tx, 0))
            .unwrap()
            .is_empty());
    }
    db.write(|tx| {
        let changed: i64 = tx.query_row("SELECT changed FROM copy_dirty", [], |r| r.get(0))?;
        assert!(!index_copy::tracking::claim_due(tx, ROOT, changed - 1)?);
        assert!(index_copy::tracking::claim_due(tx, ROOT, changed)?);
        assert!(index_copy::tracking::due_roots(tx, i64::MAX)?.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn backlogged_roots_recheck_the_debounce_deadline_before_snapshot() {
    use index_copy::tracking::{claim_due, due_roots};

    let temp = tempfile::tempdir().unwrap();
    let db = db_at(temp.path());
    let second = RootId(2);
    sql(
        &db,
        "INSERT INTO roots(volume_id,rel_path,display_name,added_at) VALUES(1,'second','合成根乙',0)",
    );
    set_enabled(&db, true);
    sql(&db, "UPDATE copy_dirty SET changed=1");
    let due = db.write(|tx| due_roots(tx, 1)).unwrap();
    assert_eq!(due, [ROOT, second]);
    assert!(db.write(move |tx| claim_due(tx, due[0], 1)).unwrap());

    // 第一个根在写副本时，第二个根有了新变化。
    sql(
        &db,
        "UPDATE roots SET display_name='合成根乙改名' WHERE id=2",
    );
    db.write(move |tx| {
        let changed: i64 = tx.query_row(
            "SELECT changed FROM copy_dirty WHERE root=?1",
            [second],
            |r| r.get(0),
        )?;
        assert!(changed > 1);
        assert!(!claim_due(tx, second, changed - 1)?);
        assert_eq!(due_roots(tx, changed)?, [second]);
        assert!(claim_due(tx, second, changed)?);
        assert!(due_roots(tx, i64::MAX)?.is_empty());
        Ok(())
    })
    .unwrap();
}

// 基准复用扫描入口、真实文件夹指纹及数据库发布；省去两个分支的封面和调度等待。
fn finish_fingerprints(db: &LibraryDb, root: &Path) {
    let rows = db
        .read(|c| {
            let mut q = c.prepare("SELECT id,rel_path FROM editions WHERE fp IS NULL")?;
            let rows = q
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .unwrap();
    let values = rows
        .into_iter()
        .map(|(id, path)| (id, folder_fp(&root.join(path)).unwrap()));
    db.write_batches(values, |tx, batch| {
        let mut stmt = tx.prepare_cached("UPDATE editions SET fp=?2,fp_algo=?3 WHERE id=?1")?;
        for (id, fp) in batch {
            stmt.execute(params![id, fp.as_slice(), FP_ALGO])?;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "Release 性能验证，使用临时合成资料库"]
fn benchmark_2500() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    for n in 0u32..2500 {
        page(&root, &format!("样本{n:04}"), &n.to_le_bytes());
    }
    for n in 0..5 {
        let db = db_at(&temp.path().join(format!("plain{n}")));
        let start = Instant::now();
        scan(&db, &root, ScanMode::Full);
        finish_fingerprints(&db, &root);
        let plain = start.elapsed().as_millis();
        set_enabled(&db, true);
        let start = Instant::now();
        index_copy::save(&db, ROOT, &root).unwrap();
        let save = start.elapsed().as_millis();
        let restore_db = db_at(&temp.path().join(format!("restore{n}")));
        let start = Instant::now();
        let copy = index_copy::load(&root).unwrap().unwrap();
        restore_db
            .write(|tx| index_copy::hold_registration(tx, ROOT, COPY_SUMMARY))
            .unwrap();
        scan(&restore_db, &root, ScanMode::Full);
        let counts = restore_db
            .write(move |tx| index_copy::restore(tx, ROOT, &copy))
            .unwrap();
        let restored = start.elapsed().as_millis();
        assert_eq!(counts, (2500, 2500));
        assert_eq!(
            number(
                &restore_db,
                "SELECT count(*) FROM jobs WHERE kind='fingerprint'"
            ),
            0
        );
        println!(
            "BENCH run={} save_ms={save} restore_ms={restored} plain_ms={plain}",
            n + 1
        );
        assert!(save < 1000);
    }
}

#[test]
fn requeued_root_waits_and_keeps_newer_change() {
    use index_copy::tracking::{claim_due, due_roots, requeue};

    let temp = tempfile::tempdir().unwrap();
    let db = db_at(temp.path());
    set_enabled(&db, true);
    assert!(db.write(|tx| claim_due(tx, ROOT, i64::MAX)).unwrap());
    // 写入遇到共享冲突：放回标记，到期前不领取。
    db.write(|tx| {
        requeue(tx, ROOT, 1_000)?;
        assert!(due_roots(tx, 999)?.is_empty());
        assert_eq!(due_roots(tx, 1_000)?, [ROOT]);
        Ok(())
    })
    .unwrap();
    // 期间已有新变化时保留那条标记。
    sql(&db, "UPDATE copy_dirty SET changed=5");
    db.write(|tx| {
        requeue(tx, ROOT, 1_000)?;
        assert_eq!(due_roots(tx, 5)?, [ROOT]);
        Ok(())
    })
    .unwrap();
}

// 资源管理器、搜索索引和杀毒软件会打开 .benzi 列目录，写入不能因此失败。
#[cfg(windows)]
#[test]
fn save_succeeds_while_copy_folder_is_open_for_listing() {
    use std::os::windows::fs::OpenOptionsExt;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("合成根");
    page(&root, "合成", b"x");
    let db = db_at(&temp.path().join("data"));
    scan(&db, &root, ScanMode::Full);
    set_enabled(&db, true);
    index_copy::save(&db, ROOT, &root).unwrap();
    // FILE_LIST_DIRECTORY，共享读写删除，和资源管理器一样。
    let listing = fs::OpenOptions::new()
        .access_mode(0x1)
        .custom_flags(0x02000000)
        .open(root.join(".benzi"))
        .unwrap();
    sql(&db, "UPDATE works SET rating=8");
    index_copy::save(&db, ROOT, &root).unwrap();
    drop(listing);
    assert!(index_copy::load(&root).unwrap().is_some());
}
