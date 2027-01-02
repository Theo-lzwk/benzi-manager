//! T-P3-085：只用独立临时库。普通搜索不能变成学习、补标、接受建议或远程笔记搜索。
mod scan_support;

use benzi_core::{
    db::{
        registration,
        repo::{
            tag_aliases,
            tags::{self, TagNamespace as Ns},
            works, RootId, TagId, WorkId,
        },
        LibraryDb,
    },
    error::DbError,
    local_import,
    local_metadata::{
        mapping::{self, Action, Rule},
        Mode, Rules,
    },
    online::Dictionary,
    query::{self, DesktopIndex, LibraryQuery, SortKey, StatusFilter},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
    time::SystemTime,
};
use tempfile::TempDir;

#[test]
fn more_than_one_term_batch_never_truncates_notes_titles_or_late_terms() {
    let shelf = Shelf::new("other:常用");
    shelf.notes(Some("本库随笔"));
    shelf.sql("WITH RECURSIVE ids(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM ids WHERE i<9)
        INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'合成','合成',0,0 FROM ids;
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT id,id,1,printf('%d.zip',id),'临时','zip',1,1,1,id,1,1 FROM works WHERE id>=4");
    for i in 4..=9 {
        let words = (1..=420)
            .map(|n| format!("other:样本{i}-{n:03}"))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(shelf.root().join(format!("{i}.zip")), archive(&words)).unwrap();
    }
    assert_eq!(shelf.ids("样本4-001"), [4]);
    assert_eq!(shelf.ids("样本9-420"), [9]);
    assert_eq!(shelf.ids("合成"), [4, 5, 6, 7, 8, 9]);
    assert_eq!(shelf.ids("本库随笔"), [1]);
    assert_eq!(shelf.ids("样本 -样本8"), [4, 5, 6, 7, 9]);
}

#[path = "desktop_search/bench.rs"]
mod bench;
#[path = "desktop_search/regressions.rs"]
mod regressions;

#[test]
fn unchanged_archive_stamp_refreshes_after_targeted_scan_replaces_fingerprint() {
    use benzi_core::{
        scan::{run_scan_with_volume_probe, ScanMode, ScanRequest},
        watch::{WatchBatch, WatchScope},
    };
    use std::{cell::Cell, sync::atomic::AtomicBool};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");
    let books = root.join("books");
    fs::create_dir_all(&books).unwrap();
    let pack = |page: u8, tag: &str| {
        scan_support::archive(
            &[(b"1.jpg", &[page]), (b"ComicInfo.xml", xml(tag).as_bytes())],
            false,
        )
    };
    let names = [("a.zip", b'a'), ("b.cbz", b'b')];
    for (name, page) in names {
        fs::write(books.join(name), pack(page, "other:美食")).unwrap();
    }
    let db = Arc::new(LibraryDb::open(tmp.path().join("db")).unwrap());
    let uid = db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,42,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'root','合成',0);"
        )?;
        registration::identity(tx)
    }).unwrap();
    local_import::save(&db, &uid, true, false, rules(), true).unwrap();
    let scan = |req: ScanRequest| {
        run_scan_with_volume_probe(&db, &req, &AtomicBool::new(false), &|_| {}, &|_| Ok(42))
            .unwrap()
    };
    scan(ScanRequest {
        root_id: RootId(1),
        root_path: root.clone(),
        mode: ScanMode::Full,
        threads: 1,
        subtree: None,
        expected_serial: Some(42),
    });
    let state = |name: &str| {
        db.read(|conn| {
            Ok(conn.query_row(
                "SELECT size_bytes,mtime_ns,fp FROM editions WHERE rel_path=?1 AND status='ok'",
                [format!("books/{name}")],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, [u8; 16]>(2)?,
                    ))
                },
            )?)
        })
        .unwrap()
    };
    let index = DesktopIndex::new(db.clone());
    let opens = Cell::new(0);
    let search = |text: &str| {
        index
            .read(
                [text],
                || vec![(42, tmp.path().into())],
                |p| {
                    assert_eq!(p, tmp.path());
                    opens.set(opens.get() + 1);
                    Some(42)
                },
                || false,
                |v| Ok(v.list(&query(text), true)?.len()),
            )
            .unwrap()
    };
    assert_eq!(search("美食"), 2);
    assert_eq!(search("小吃"), 0);
    assert_eq!(opens.get(), 2);
    for (i, (name, page)) in names.into_iter().enumerate() {
        let path = books.join(name);
        let original = fs::metadata(&path).unwrap();
        let old = state(name);
        fs::write(&path, pack(page, "other:小吃")).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(original.modified().unwrap())
            .unwrap();
        let now = fs::metadata(&path).unwrap();
        assert_eq!(original.len(), now.len());
        assert_eq!(original.modified().unwrap(), now.modified().unwrap());
        let event = WatchBatch {
            root_id: RootId(1),
            scope: WatchScope::Directories(vec!["books".into()]),
        };
        index.changed(&event);
        // 父目录通知本身不能定位具体包。不能为每个按键打开该目录下的所有包。
        let before_scan = search("小吃");
        assert_eq!(opens.get(), 2 + i);
        let req = event
            .into_scan_requests(root.clone(), 1, Some(42))
            .pop()
            .unwrap();
        scan(req);
        let new = state(name);
        assert_eq!((old.0, old.1), (new.0, new.1));
        assert_ne!(old.2, new.2);
        let after_scan = search("小吃");
        assert_eq!(after_scan, 1 + i);
        assert_eq!(search("美食"), 1 - i);
        assert_eq!(opens.get(), 3 + i);
        println!("stamp_unchanged={name}, new_hits_before_scan={before_scan}, new_hits_after_scan={after_scan}, total_opens={}", opens.get());
    }
}

#[test]
#[ignore = "合成超过 15 万版本的库，核对仍在线的另一根与本库字段"]
fn large_offline_root_does_not_truncate_another_root_notes_or_titles() {
    let shelf = Shelf::new("other:美食");
    shelf.notes(Some("随笔"));
    shelf.sql("INSERT INTO volumes(id,serial,last_seen_at) VALUES(2,22,0);
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(2,2,'离线根','离线',0);
        WITH RECURSIVE nums(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM nums WHERE i<150004)
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT i,1,2,printf('%d.zip',i),'仅离线','zip',1,1,1,i,1,1 FROM nums;");
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
    assert_eq!(shelf.ids("随笔"), [1]);
    assert_eq!(shelf.ids("甲"), [1]);
    assert!(shelf.ids("仅离线").is_empty());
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
        status: StatusFilter::Ok,
        sort: SortKey::Added,
        descending: false,
        seed: 0,
    }
}
fn xml(tags: &str) -> String {
    format!("<ComicInfo><Tags>{tags}</Tags><PageCount>1</PageCount></ComicInfo>")
}
fn archive(tags: &str) -> Vec<u8> {
    scan_support::archive(
        &[(b"1.jpg", b"x"), (b"ComicInfo.xml", xml(tags).as_bytes())],
        false,
    )
}
fn tree(path: &Path) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
    let mut out = Vec::new();
    for item in fs::read_dir(path).unwrap() {
        let path = item.unwrap().path();
        let bytes = if path.is_dir() {
            out.extend(tree(&path));
            vec![]
        } else {
            fs::read(&path).unwrap()
        };
        out.push((
            path.clone(),
            fs::metadata(path).unwrap().modified().unwrap(),
            bytes,
        ));
    }
    out.sort();
    out
}
fn rules() -> Rules {
    Rules {
        archives: true,
        ..Rules::default()
    }
}

struct Shelf {
    index: DesktopIndex,
    db: Arc<LibraryDb>,
    uid: String,
    tmp: TempDir,
}

impl Shelf {
    fn new(tags: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let db = Arc::new(LibraryDb::open(tmp.path().join("db")).unwrap());
        let uid=db.write(|tx|{
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'库','合成',0);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'甲','甲',1,1),(2,'乙','乙',1,1),(3,'丙','丙',1,1);
                 INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                 VALUES(1,1,1,'目录','仅文件名','folder',1,1,1,1,1,1),
                       (2,2,1,'乙.zip','乙.zip','zip',1,1,1,2,1,1),
                       (3,3,1,'丙.cbz','丙.cbz','cbz',1,1,1,3,1,1);")?;
            registration::identity(tx)
        }).unwrap();
        let root = tmp.path().join("库");
        fs::create_dir_all(root.join("目录")).unwrap();
        fs::write(root.join("目录/1.jpg"), b"x").unwrap();
        fs::write(root.join("目录/ComicInfo.xml"), xml(tags)).unwrap();
        for name in ["乙.zip", "丙.cbz"] {
            fs::write(root.join(name), archive(tags)).unwrap()
        }
        let index = DesktopIndex::new(db.clone());
        let this = Self {
            index,
            db,
            uid,
            tmp,
        };
        this.configure(true, rules());
        this
    }

    fn mount(&self) -> Vec<(u32, PathBuf)> {
        vec![(11, self.tmp.path().into())]
    }
    fn serial(&self, mount: &Path) -> Option<u32> {
        (mount == self.tmp.path()).then_some(11)
    }
    fn root(&self) -> PathBuf {
        self.tmp.path().join("库")
    }
    fn sidecar(&self) -> PathBuf {
        self.root().join("目录/ComicInfo.xml")
    }
    fn configure(&self, enabled: bool, rules: Rules) {
        local_import::save(&self.db, &self.uid, enabled, false, rules, true).unwrap();
    }
    fn sql(&self, text: &'static str) {
        self.db
            .write(move |tx| Ok(tx.execute_batch(text)?))
            .unwrap();
    }
    fn notes(&self, text: Option<&'static str>) {
        self.db
            .write(move |tx| works::set_notes(tx, WorkId(1), text, 10))
            .unwrap();
    }
    fn map(&self, action: Action, name: Option<&str>) {
        mapping::save(
            &self.db,
            &self.uid,
            vec![Rule {
                raw_tag: "other:美食".into(),
                action,
                namespace: name.map(|_| Ns::Content),
                name: name.map(Into::into),
            }],
        )
        .unwrap();
    }
    fn ids(&self, text: &str) -> Vec<i64> {
        self.search(query(text), true)
    }
    fn search(&self, q: LibraryQuery<'_>, expand: bool) -> Vec<i64> {
        self.index
            .read(
                q.text,
                || self.mount(),
                |path| self.serial(path),
                || false,
                |v| {
                    let ids: Vec<_> = v.list(&q, expand)?.into_iter().map(|id| id.0).collect();
                    assert_eq!(v.facets(&q, expand)?.total, ids.len() as u64);
                    let (count, covers) = v.collection(&q, expand)?;
                    assert_eq!(count, ids.len() as u64);
                    assert_eq!(
                        covers.iter().map(|p| p.edition_id.0).collect::<Vec<_>>(),
                        ids.iter().copied().take(4).collect::<Vec<_>>()
                    );
                    Ok(ids)
                },
            )
            .unwrap()
    }
}

#[test]
fn unopened_three_sources_are_read_only_and_all_public_queries_stay_private() {
    let shelf = Shelf::new("other:美食");
    shelf.notes(Some("ＡＢ１２　カタカナ\r\n 私藏"));
    let before = tree(&shelf.root());
    let witness =
        Connection::open_with_flags(shelf.db.path(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let version = || {
        witness
            .query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let initial = version();
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
    assert_eq!(shelf.ids("美 食"), [1, 2, 3]);
    assert_eq!(shelf.ids("美食 私藏 title:甲"), [1]);
    assert_eq!(shelf.ids("美食 -私藏"), [2, 3]);
    assert_eq!(shelf.ids("-美食"), Vec::<i64>::new());
    assert_eq!(shelf.ids("\"ab12 かたかな 私藏\""), [1]);
    for text in [
        "title:美食",
        "tag:美食",
        "content:美食",
        "series:美食",
        "author:私藏",
        "tag:私藏",
        "仅文件名",
        "乙.zip",
    ] {
        assert!(shelf.ids(text).is_empty(), "{text}");
    }
    assert_eq!(shelf.ids("美食 -tag:美食"), [1, 2, 3]);
    for text in ["美食", "私藏"] {
        shelf
            .db
            .read(|c| {
                let q = query(text);
                assert!(query::library_query(c, &q)?.is_empty());
                assert_eq!(query::library_count(c, &q, true)?, 0);
                assert_eq!(query::library_facets(c, &q)?.total, 0);
                assert!(query::collection_preview(c, &q, true)?.is_empty());
                assert!(query::search_assist(c, text, 10)?.suggestions.is_empty());
                Ok(())
            })
            .unwrap()
    }
    assert_eq!(tree(&shelf.root()), before);
    assert_eq!(version(), initial, "搜索不得产生任何主库提交");
    shelf.notes(Some("补记美食"));
    assert!(shelf.ids("私藏").is_empty());
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
    assert_eq!(shelf.ids("补记"), [1]);
    shelf.notes(None);
    assert!(shelf.ids("补记").is_empty());
}

#[test]
fn precise_ids_explicit_scopes_aliases_mappings_and_raw_mode_are_separate() {
    let shelf = Shelf::new("other:美食");
    let tag=shelf.db.write(|tx|{
        let tag=tags::get_or_create(tx,Ns::Content,"餐桌",1)?;
        tag_aliases::upsert(tx,None,"美味",Some((Ns::Content,"餐桌")),2)?;
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,?1,'manual',1)",[tag])?;
        tx.execute_batch("INSERT INTO series(id,name,name_norm,source,created_at) VALUES(1,'周末','周末','folder',1);
           INSERT INTO work_series(work_id,series_id,source) VALUES(1,1,'folder');")?;
        Ok(tag)
    }).unwrap();
    shelf.map(Action::Map, Some("餐桌"));
    shelf.notes(Some("市集"));
    // 桌面默认路径只看已入库内容。以下显式旧索引调用另测离线来源逻辑。
    query::DesktopView::read_saved(&shelf.db, |view| {
        for (text, expand, expected) in [
            ("美味", true, vec![WorkId(2)]),
            ("美味", false, vec![]),
            ("餐桌", false, vec![WorkId(2)]),
            ("美食", false, vec![]),
            ("甲 周末 市集", true, vec![WorkId(1)]),
            ("周末 -市集", false, vec![]),
            ("title:市集", true, vec![]),
        ] {
            let q = query(text);
            let count = expected.len() as u64;
            assert_eq!(view.list(&q, expand)?, expected, "{text}");
            assert_eq!(view.facets(&q, expand)?.total, count);
            assert_eq!(view.collection(&q, expand)?.0, count);
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(shelf.ids("美味"), [1, 2, 3]);
    assert_eq!(shelf.ids("-美味"), Vec::<i64>::new());
    assert_eq!(shelf.ids("餐桌 周末 市集"), [1]);
    assert_eq!(shelf.ids("tag:美味"), [2]);
    assert_eq!(shelf.ids("content:餐桌"), [2]);
    assert_eq!(shelf.search(query("餐桌"), false), [2]);
    assert_eq!(shelf.search(query("美食"), false), [1, 2, 3]);
    assert!(shelf.search(query("美味"), false).is_empty());
    assert_eq!(
        shelf.search(
            LibraryQuery {
                include: &[tag],
                ..query("美食")
            },
            true
        ),
        [2]
    );
    assert_eq!(
        shelf.search(
            LibraryQuery {
                exclude: &[tag],
                ..query("美食")
            },
            true
        ),
        [1, 3]
    );
    assert!(shelf
        .search(
            LibraryQuery {
                include: &[TagId(999)],
                ..query("美食")
            },
            true
        )
        .is_empty());
    shelf.map(Action::Map, Some("新译名"));
    assert_eq!(shelf.ids("新译名"), [1, 2, 3]);
    assert_eq!(shelf.ids("餐桌"), [2]);
    shelf.map(Action::Block, None);
    assert!(shelf.ids("新译名").is_empty());
    assert!(shelf.ids("美食").is_empty());
    assert_eq!(shelf.ids("餐桌"), [2]);
    shelf.map(Action::Clear, None);
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
}

#[test]
fn switch_off_skip_missing_offline_unavailable_and_recovery_do_not_use_stale_terms() {
    let shelf = Shelf::new("other:美食, artist:合成作者");
    let ids = || shelf.ids("美食");
    assert_eq!(ids(), [1, 2, 3]);
    let no_io = |text| {
        shelf
            .index
            .read(
                [text],
                || panic!("不应探测挂载"),
                |_| panic!("不应核验卷"),
                || false,
                |v| v.list(&query(text), true),
            )
            .unwrap()
    };
    for text in [
        "",
        "　",
        "author:",
        "title:乙",
        "tag:美食",
        "author:合成作者",
    ] {
        no_io(text);
    }
    shelf.configure(true, Rules::default());
    assert_eq!(ids(), [1]);
    shelf.configure(
        true,
        Rules {
            content: Mode::Skip,
            ..rules()
        },
    );
    assert!(ids().is_empty());
    assert_eq!(shelf.ids("合成作者"), [1, 2, 3]);
    shelf.notes(Some("随笔"));
    shelf.configure(false, rules());
    assert!(no_io("美食").is_empty());
    assert_eq!(no_io("随笔"), [WorkId(1)]);
    shelf.configure(true, rules());
    assert_eq!(ids(), [1, 2, 3]);
    for volumes in [
        vec![],
        vec![(22, shelf.tmp.path().into())],
        vec![(11, shelf.tmp.path().into()), (11, shelf.tmp.path().into())],
    ] {
        assert!(shelf
            .index
            .read(
                ["美食"],
                || volumes.clone(),
                |_| panic!("挂载缺失或歧义，不准读源"),
                || false,
                |v| v.list(&query("美食"), true)
            )
            .unwrap()
            .is_empty());
        assert_eq!(ids(), [1, 2, 3]);
    }
    shelf.sql("UPDATE editions SET status='missing' WHERE id=2");
    assert_eq!(ids(), [1, 3]);
    shelf.sql("UPDATE roots SET enabled=0");
    assert!(no_io("美食").is_empty());
    shelf.sql("UPDATE roots SET enabled=1;UPDATE editions SET status='ok'");
    assert_eq!(ids(), [1, 2, 3]);
    shelf.sql("UPDATE editions SET rel_path='../非法' WHERE id=1");
    assert_eq!(ids(), [2, 3]);
    shelf.sql("UPDATE editions SET rel_path='目录' WHERE id=1");
    assert_eq!(ids(), [1, 2, 3]);
}

#[test]
#[cfg(any(windows, unix))]
fn a_warm_folder_replaced_by_a_link_cannot_lend_its_previous_terms() {
    let shelf = Shelf::new("other:美食");
    let root = shelf.root();
    let folder = root.join("book");
    fs::rename(root.join("目录"), &folder).unwrap();
    shelf.sql("UPDATE editions SET rel_path='book' WHERE id=1");
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
    let other = shelf.tmp.path().join("other");
    fs::rename(&folder, &other).unwrap();
    #[cfg(windows)]
    {
        let result = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/j", "book", r"..\other"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, &folder).unwrap();
    assert_eq!(
        fs::canonicalize(&folder).unwrap(),
        fs::canonicalize(&other).unwrap()
    );
    assert_eq!(shelf.ids("美食"), [2, 3]);
    fs::write(other.join("ComicInfo.xml"), xml("other:外部")).unwrap();
    assert!(shelf.ids("外部").is_empty());
}

#[test]
fn changed_sidecar_same_directory_archives_limits_and_conflicts() {
    let shelf = Shelf::new("other:美食");
    assert_eq!(shelf.ids("美食"), [1, 2, 3]);
    let stamp = fs::metadata(shelf.sidecar()).unwrap().modified().unwrap();
    fs::write(shelf.sidecar(), xml("other:小吃")).unwrap();
    fs::File::options()
        .write(true)
        .open(shelf.sidecar())
        .unwrap()
        .set_modified(stamp)
        .unwrap();
    shelf.index.changed(&benzi_core::watch::WatchBatch {
        root_id: RootId(1),
        scope: benzi_core::watch::WatchScope::Directories(vec!["目录".into()]),
    });
    assert_eq!(shelf.ids("小吃"), [1]);
    assert_eq!(shelf.ids("美食"), [2, 3]);
    fs::write(shelf.sidecar(), xml("other:新食谱")).unwrap();
    assert_eq!(shelf.ids("新食谱"), [1]);
    assert_eq!(shelf.ids("美食"), [2, 3]);
    fs::write(shelf.root().join("乙.zip"), b"broken").unwrap();
    fs::write(shelf.root().join("丙.cbz"), archive("other:野餐")).unwrap();
    assert!(shelf.ids("美食").is_empty());
    assert_eq!(shelf.ids("野餐"), [3]);
    fs::write(shelf.sidecar(), vec![b'x'; 1024 * 1024 + 1]).unwrap();
    assert!(shelf.ids("新食谱").is_empty());
    fs::write(shelf.sidecar(), xml("other:美食")).unwrap();
    assert_eq!(shelf.ids("美食"), [1]);
    fs::write(shelf.root().join("乙.zip"), archive("other:美食")).unwrap();
    assert_eq!(shelf.ids("美食"), [1, 2]);
    shelf.sql("UPDATE editions SET work_id=1 WHERE id=3");
    assert_eq!(shelf.ids("美食"), [2]);
    assert!(shelf.ids("野餐").is_empty());
    shelf.sql(
        "UPDATE editions SET work_id=3 WHERE id=3;UPDATE editions SET page_count=2 WHERE id=2",
    );
    assert_eq!(shelf.ids("美食"), [1]);
    fs::write(
        shelf.root().join("目录/metadata.json"),
        r#"{"gmetadata":[{"gid":17,"filecount":"1","tags":["other:美食"]}]}"#,
    )
    .unwrap();
    shelf.sql("INSERT INTO work_online_refs(work_id,provider,external_id,fetched_at) VALUES(1,'eh','18',0)");
    assert!(shelf.ids("美食").is_empty());
    shelf.sql("DELETE FROM work_online_refs");
    assert_eq!(shelf.ids("美食"), [1]);
}

#[test]
fn late_revocation_shutdown_concurrent_first_reads_and_same_id_other_library() {
    let a = Shelf::new("other:美食");
    let b = Shelf::new("other:餐具");
    let gate = Barrier::new(10);
    std::thread::scope(|scope| {
        let workers = (0..9)
            .map(|_| {
                scope.spawn(|| {
                    gate.wait();
                    assert_eq!(a.ids("美食"), [1, 2, 3]);
                })
            })
            .collect::<Vec<_>>();
        gate.wait();
        for worker in workers {
            worker.join().unwrap()
        }
    });
    assert!(b.ids("美食").is_empty());
    assert_eq!(b.ids("餐具"), [1, 2, 3]);
    assert_eq!(a.ids("美食"), [1, 2, 3]);
    let stale = a.index.read(
        ["美食"],
        || a.mount(),
        |path| a.serial(path),
        || false,
        |v| {
            a.configure(false, rules());
            v.list(&query("美食"), true)
        },
    );
    assert!(matches!(stale, Err(DbError::Conflict(_))));
    assert!(a.ids("美食").is_empty());
    a.configure(true, rules());
    let late_root = a.index.read(
        ["美食"],
        || a.mount(),
        |path| a.serial(path),
        || false,
        |v| {
            a.sql("UPDATE roots SET enabled=0");
            v.list(&query("美食"), true)
        },
    );
    assert!(matches!(late_root, Err(DbError::Conflict(_))));
    assert!(a.ids("美食").is_empty());
    a.sql("UPDATE roots SET enabled=1");
    let late_unmount = a.index.read(
        ["美食"],
        || a.mount(),
        |path| a.serial(path),
        || false,
        |v| {
            a.index.volume_changed(benzi_core::db::repo::VolumeId(1));
            v.list(&query("美食"), true)
        },
    );
    assert!(matches!(late_unmount, Err(DbError::Conflict(_))));
    assert!(matches!(
        a.index.read(
            ["美食"],
            || a.mount(),
            |path| a.serial(path),
            || true,
            |_| Ok(())
        ),
        Err(DbError::Closed)
    ));
    assert_eq!(a.ids("美食"), [1, 2, 3]);
    let old_uid = a.uid.clone();
    let tmp = a.tmp;
    drop(a.index);
    drop(a.db);
    let db = Arc::new(LibraryDb::open(tmp.path().join("db")).unwrap());
    assert_eq!(db.read(registration::identity).unwrap(), old_uid);
    let index = DesktopIndex::new(db);
    assert_eq!(
        index
            .read(
                ["美食"],
                || vec![(11, tmp.path().into())],
                |mount| (mount == tmp.path()).then_some(11),
                || false,
                |v| v.list(&query("美食"), true)
            )
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn previous_local_target_veto_and_rejected_suggestion_follow_only_their_work() {
    let shelf = Shelf::new("other:美食");
    shelf.sql("INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
        SELECT 1,uid,1,'{}','full','completed',0,2,'{}' FROM local_options;
        INSERT INTO local_items(batch,work,state) VALUES(1,1,'done'),(1,2,'done');
        INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
          VALUES(1,1,1,'test',1,'xml','other:美食','content','旧译名'),
                (1,2,2,'test',1,'xml','other:美食','content','旧译名');
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'content','旧译名','旧译名',1);
        INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,1,1);
        INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
        VALUES(12,2,'content','旧译名','旧译名',1,'local','rejected',1,1),
        (13,3,'content','新译名','新译名',1,'local','pending',1,1);");
    shelf.map(Action::Map, Some("新译名"));
    assert_eq!(shelf.ids("美食"), [3]);
    assert_eq!(shelf.ids("新译名"), [3]);
    shelf.sql("DELETE FROM tag_vetoes");
    assert_eq!(shelf.ids("新译名"), [1, 3]);
    shelf.sql("DELETE FROM tag_suggestions WHERE id=12");
    assert_eq!(shelf.ids("新译名"), [1, 2, 3]);
    assert_eq!(
        shelf
            .db
            .read(|c| Ok(c.query_row(
                "SELECT count(*) FROM tag_suggestions WHERE id=13 AND state='pending'",
                [],
                |r| r.get::<_, i64>(0)
            )?))
            .unwrap(),
        1
    );
}

#[test]
fn dictionary_replacement_and_reading_decisions_are_not_shared_or_cached_forever() {
    let shelf = Shelf::new("other:synthetic-match");
    let install = |name: &str| {
        let terms = serde_json::json!({"version":5,"data":[{"namespace":"other","data":{"synthetic-match":{"name":name}}}]});
        shelf.db.set_search_dictionary(Arc::new(
            Dictionary::parse(terms.to_string().as_bytes()).unwrap(),
        ));
    };
    assert!(shelf.ids("甲译名").is_empty());
    install("甲译名");
    assert_eq!(shelf.ids("甲译名"), [1, 2, 3]);
    install("乙译名");
    assert!(shelf.ids("甲译名").is_empty());
    assert_eq!(shelf.ids("乙译名"), [1, 2, 3]);
    shelf.sql(
        "INSERT INTO reading_denials(work_id,namespace,key) VALUES(1,'other','synthetic-match')",
    );
    assert_eq!(shelf.ids("乙译名"), [2, 3]);
    shelf.sql(
        "INSERT INTO reading_blocks(id,namespace,key) VALUES(1,'other','synthetic-match');
        INSERT INTO reading_block_keys(block_id,namespace,key) VALUES(1,'other','synthetic-match')",
    );
    assert!(shelf.ids("乙译名").is_empty());
    assert!(shelf.ids("synthetic-match").is_empty());
    shelf.sql("DELETE FROM reading_blocks;DELETE FROM reading_denials;");
    assert_eq!(shelf.ids("乙译名"), [1, 2, 3]);
}
