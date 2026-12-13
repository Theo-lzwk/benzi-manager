use benzi_core::{
    db::{
        repo::duplicates::{self, Group, Kind},
        LibraryDb, ThumbsDb,
    },
    thumbs::{cover_rev, render_cover},
};
use image::{DynamicImage, ImageOutputFormat, Rgb, RgbImage};
use std::{io::Cursor, time::Instant};

struct Fixture {
    db: LibraryDb,
    thumbs: ThumbsDb,
    _dir: tempfile::TempDir,
}
impl Fixture {
    fn new(n: i64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = LibraryDb::open(dir.path()).unwrap();
        let thumbs = ThumbsDb::open(dir.path()).unwrap();
        db.write(move |tx| {
            tx.execute_batch(
                "INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,1,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                 VALUES(1,1,'mock','合成',0);",
            )?;
            for id in 1..=n {
                tx.execute(
                    "INSERT INTO works(id,title,title_norm,created_at,updated_at)
                     VALUES(?1,'合成'||?1,'x',0,0)",
                    [id],
                )?;
                tx.execute(
                    "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,
                        mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                     VALUES(?1,?1,1,'book'||?1,'x','zip',100,0,10,?1,0,1)",
                    [id],
                )?;
            }
            Ok(())
        })
        .unwrap();
        Self {
            db,
            thumbs,
            _dir: dir,
        }
    }
    fn sql(&self, sql: &'static str) {
        self.db.write(move |tx| Ok(tx.execute_batch(sql)?)).unwrap()
    }
    fn list(&self) -> Vec<Group> {
        duplicates::list(&self.db, &self.thumbs, None, false).unwrap()
    }
    fn hashes(&self, values: Vec<i64>) {
        self.thumbs
            .write(move |tx| {
                let rev = cover_rev(None, 100, 0, 400, 80);
                for (index, h) in values.into_iter().enumerate() {
                    tx.execute(
                        "INSERT INTO covers VALUES(?1,?2,0,1,1,x'00',0,?3)",
                        rusqlite::params![index as i64 + 1, rev, h],
                    )?;
                }
                Ok(())
            })
            .unwrap()
    }
}
fn ids(g: &Group) -> Vec<i64> {
    g.members.iter().map(|m| m.id.0).collect()
}

#[test]
fn exact_format_algorithm_and_priority() {
    let f = Fixture::new(7);
    f.sql(
        "UPDATE editions SET fp=zeroblob(16),fp_algo=1 WHERE id<=4;
    UPDATE editions SET format='cbz' WHERE id=3;
    UPDATE editions SET fp_algo=2 WHERE id=4;
    UPDATE editions SET work_id=1 WHERE id IN(2,5,6);
    UPDATE works SET title='合成1' WHERE id=7;",
    );
    let groups = f.list();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].kind, Kind::Exact);
    assert_eq!(ids(&groups[0]), [1, 2]);
    assert_eq!(groups[1].kind, Kind::Versions);
    assert_eq!(ids(&groups[1]), [5, 6]);
    assert!(
        duplicates::list(&f.db, &f.thumbs, Some(Kind::Suspected), true)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn normalized_titles_transitive_page_boundary_and_limit() {
    let f = Fixture::new(4);
    f.sql("UPDATE works SET title='[展会] [社团] Ａカナ （原作） [DL版][中国翻訳][无修正][Digital]' WHERE id=1;
    UPDATE works SET title='aかな' WHERE id>1;
    UPDATE editions SET page_count=CASE id WHEN 1 THEN 10 WHEN 2 THEN 12 WHEN 3 THEN 14 ELSE 17 END;");
    let groups = f.list();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].kind, Kind::Suspected);
    assert_eq!(ids(&groups[0]), [1, 2, 3]);
    assert_eq!(groups[0].suggested.0, 3);
    let f = Fixture::new(21);
    f.sql("UPDATE works SET title='合成'; UPDATE editions SET page_count=12 WHERE id=1;");
    let groups = f.list();
    assert_eq!(groups.len(), 1);
    assert_eq!(ids(&groups[0]), (2..=21).collect::<Vec<_>>());
}

#[test]
fn suspected_ignore_tracks_hidden_additions_and_missing_anchor() {
    let f = Fixture::new(22);
    f.sql("UPDATE works SET title='相同' WHERE id<=21;");
    let group = f.list().pop().unwrap();
    assert_eq!(group.members.len(), 20);
    assert_eq!(group.member_ids.len(), 21);
    f.db.write(move |tx| duplicates::ignore(tx, group.kind, &group.key, group.member_ids, 0))
        .unwrap();
    f.sql("UPDATE editions SET status='missing' WHERE id=1;");
    assert!(f.list().is_empty());
    f.sql("UPDATE editions SET status='ok' WHERE id=1;UPDATE works SET title='相同' WHERE id=22;");
    assert_eq!(f.list()[0].member_ids.len(), 22);
}

#[test]
fn hash_distance_page_boundary_and_stale_cache() {
    let f = Fixture::new(4);
    f.hashes(vec![0, 63, 127 << 8, 0]);
    f.sql("UPDATE editions SET page_count=13 WHERE id=4;");
    assert_eq!(ids(&f.list()[0]), [1, 2]);
    f.sql("UPDATE editions SET mtime_ns=1 WHERE id=2;");
    assert!(f.list().is_empty());
}

#[test]
fn ignore_growth_undo_and_missing() {
    let f = Fixture::new(3);
    f.sql("UPDATE editions SET work_id=1 WHERE id=2;");
    let ignore = || {
        f.db.write(|tx| duplicates::ignore(tx, Kind::Versions, "1", vec![2, 1], 123))
            .unwrap()
    };
    ignore();
    assert!(f.list().is_empty());
    assert!(duplicates::list(&f.db, &f.thumbs, None, true).unwrap()[0].ignored);
    f.db.write(|tx| duplicates::unignore(tx, Kind::Versions, "1", &[1, 2]))
        .unwrap();
    assert_eq!(ids(&f.list()[0]), [1, 2]);
    ignore();
    f.sql("UPDATE editions SET work_id=1 WHERE id=3;");
    assert_eq!(ids(&f.list()[0]), [1, 2, 3]);
    f.sql("UPDATE editions SET status='missing' WHERE id=1;");
    assert_eq!(ids(&f.list()[0]), [2, 3]);
    f.sql("UPDATE editions SET status='unreadable' WHERE id=2;");
    assert!(f.list().is_empty());
}

#[test]
fn recommendation_prefers_chinese_then_size_then_age() {
    let f = Fixture::new(4);
    f.sql("UPDATE works SET title='相同';
    INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(1,'language','中文','中文',0);
    INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,1,'manual',0),(3,1,'manual',0),(4,1,'manual',0);
    UPDATE editions SET size_bytes=CASE id WHEN 1 THEN 500 WHEN 2 THEN 10 ELSE 100 END;");
    assert_eq!(f.list()[0].suggested.0, 3);
}

#[test]
fn brightness_and_reversed_gradient() {
    let gradient = |reverse: bool, offset: u8| {
        let image = RgbImage::from_fn(90, 80, |x, _| {
            let value = if reverse { 89 - x } else { x };
            Rgb([value as u8 * 2 + offset; 3])
        });
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image)
            .write_to(&mut bytes, ImageOutputFormat::Png)
            .unwrap();
        render_cover(bytes.get_ref(), 400, 80).unwrap().dhash
    };
    let original = gradient(false, 0);
    assert!((original ^ gradient(false, 10)).count_ones() <= 6);
    assert!((original ^ gradient(true, 0)).count_ones() > 50);
}

#[test]
#[ignore = "合成库热缓存计时"]
fn benchmark_duplicates_2500() {
    let f = Fixture::new(2500);
    f.hashes(
        (0..2500i64)
            .map(|i| i.wrapping_mul(-7046029254386353131))
            .collect(),
    );
    f.sql("UPDATE works SET title='合成'||((id-1)/2);");
    let mut runs = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let groups = f.list();
        runs.push(start.elapsed().as_micros());
        assert!(!groups.is_empty());
    }
    println!("runs_us={runs:?}");
    assert!(runs.iter().all(|&v| v < 1_000_000));
}

#[test]
fn undo_split_suspected_group_only_restores_that_card() {
    let f = Fixture::new(5);
    f.sql(
        "UPDATE works SET title='相同';
         UPDATE editions SET page_count=10+2*id;",
    );
    let all = f.list();
    assert_eq!(all.len(), 1);
    let group = &all[0];
    let (kind, key, members) = (group.kind, group.key.clone(), group.member_ids.clone());
    f.db.write(move |tx| duplicates::ignore(tx, kind, &key, members, 0))
        .unwrap();
    // 中间的版本失效后，原组拆成两张卡片，都仍按原记录忽略。
    f.sql("UPDATE editions SET status='missing' WHERE id=3;");
    assert!(f.list().is_empty());
    let split = duplicates::list(&f.db, &f.thumbs, None, true).unwrap();
    assert_eq!(split.len(), 2);
    assert!(split.iter().all(|g| g.ignored));
    let first = &split[0];
    let (kind, key, members) = (first.kind, first.key.clone(), first.member_ids.clone());
    let undone = members.clone();
    f.db.write(move |tx| duplicates::unignore(tx, kind, &key, &members))
        .unwrap();
    let pending = f.list();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].member_ids, undone);
    let rest = duplicates::list(&f.db, &f.thumbs, None, true).unwrap();
    assert_eq!(rest.iter().filter(|g| g.ignored).count(), 1);
    let second = rest.into_iter().find(|g| g.ignored).unwrap();
    f.db.write(move |tx| duplicates::unignore(tx, second.kind, &second.key, &second.member_ids))
        .unwrap();
    assert_eq!(f.list().len(), 2);
}

#[test]
fn chapter_titles_alone_are_not_suspected() {
    let f = Fixture::new(6);
    f.sql(
        "UPDATE works SET title='第2话' WHERE id IN (1,2);
         UPDATE works SET title='[社团] Vol.3' WHERE id IN (3,4);
         UPDATE works SET title='催眠' WHERE id IN (5,6);",
    );
    let groups = f.list();
    assert_eq!(groups.len(), 1);
    assert_eq!(ids(&groups[0]), [5, 6]);
}

#[test]
fn trailing_volume_numbers_are_kept() {
    let f = Fixture::new(6);
    f.sql(
        "UPDATE works SET title='[作者] 合成故事 (7)' WHERE id=1;
         UPDATE works SET title='[作者] 合成故事 (9)' WHERE id=2;
         UPDATE works SET title='[作者] 合成另一篇 (原作甲)' WHERE id=3;
         UPDATE works SET title='[汉化组] 合成另一篇 (原作甲) [中国翻訳]' WHERE id=4;
         UPDATE works SET title='合成第三篇 (上)' WHERE id=5;
         UPDATE works SET title='合成第三篇 (下)' WHERE id=6;",
    );
    let groups = f.list();
    assert_eq!(groups.len(), 1);
    assert_eq!(ids(&groups[0]), [3, 4]);
}

mod recycling {
    use super::*;
    use benzi_core::{
        db::repo::{recycle, EditionId, WorkId},
        error::{DbError, ErrorCode},
    };
    use benzi_platform::recycle::Recycle;
    use std::{
        fs, io,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    struct Bin(Arc<Mutex<Vec<PathBuf>>>, bool);
    impl Recycle for Bin {
        fn recycle(&self, path: &Path) -> io::Result<()> {
            self.0.lock().unwrap().push(path.to_owned());
            if self.1 {
                Err(io::ErrorKind::ResourceBusy.into())
            } else {
                Ok(())
            }
        }
    }
    fn fixture() -> Fixture {
        let f = Fixture::new(3);
        let root = f._dir.path().join("mock");
        fs::create_dir(&root).unwrap();
        for n in 1..=3 {
            fs::write(root.join(format!("book{n}")), b"test").unwrap();
        }
        f.sql("UPDATE editions SET fp=zeroblob(16),fp_algo=1; UPDATE editions SET work_id=2 WHERE id=3");
        f
    }
    fn run(f: &Fixture, id: i64, online: bool, bin: &Bin) -> Result<(WorkId, bool), DbError> {
        let path = f._dir.path().to_owned();
        let bin = bin.clone();
        f.db.write(move |tx| {
            recycle::trash(
                tx,
                EditionId(id),
                |serial| {
                    assert_eq!(serial, 1);
                    online.then_some(path)
                },
                &bin,
            )
        })
    }
    fn counts(f: &Fixture) -> (i64, i64) {
        f.db.read(|db| {
            Ok(db.query_row(
                "SELECT (SELECT count(*) FROM editions),(SELECT count(*) FROM works)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap()
    }
    #[test]
    fn recycle_updates_groups_and_keeps_shared_work() {
        let f = fixture();
        let bin = Bin::default();
        assert_eq!(f.list()[0].members.len(), 3);
        assert_eq!(run(&f, 1, true, &bin).unwrap(), (WorkId(1), true));
        assert_eq!(
            bin.0.lock().unwrap().as_slice(),
            [f._dir.path().join("mock/book1").canonicalize().unwrap()]
        );
        assert_eq!(counts(&f), (2, 2));
        assert_eq!(ids(&f.list()[0]), [2, 3]);
        assert_eq!(run(&f, 2, true, &bin).unwrap(), (WorkId(2), false));
        assert_eq!(counts(&f), (1, 2));
        assert!(f.list().is_empty());
    }
    #[test]
    fn failed_status_after_move_commits() {
        struct Moved;
        impl Recycle for Moved {
            fn recycle(&self, path: &Path) -> io::Result<()> {
                fs::rename(path, path.with_extension("moved"))?;
                Err(io::Error::from_raw_os_error(0x80004004u32 as i32))
            }
        }
        let f = fixture();
        let path = f._dir.path().to_owned();
        f.db.write(move |tx| recycle::trash(tx, EditionId(1), |_| Some(path), &Moved))
            .unwrap();
        assert_eq!(counts(&f), (2, 2));
    }
    #[test]
    fn busy_rolls_back() {
        let f = fixture();
        let bin = Bin(Default::default(), true);
        assert_eq!(run(&f, 1, true, &bin).unwrap_err().code(), ErrorCode::Busy);
        assert_eq!(counts(&f), (3, 3));
        assert_eq!(f.list()[0].members.len(), 3);
    }
    #[test]
    fn rejects_unsafe_targets_without_calling_bin() {
        let f = fixture();
        let bin = Bin::default();
        assert_eq!(
            run(&f, 1, false, &bin).unwrap_err().code(),
            ErrorCode::RootOffline
        );
        fs::create_dir(f._dir.path().join("mock/nested")).unwrap();
        fs::write(f._dir.path().join("outside"), b"x").unwrap();
        for sql in [
           "UPDATE editions SET status='unreadable' WHERE id=1",
           "UPDATE editions SET status='ok',rel_path='../outside' WHERE id=1",
           "UPDATE editions SET format='folder',rel_path='' WHERE id=1",
           "UPDATE editions SET rel_path='nested' WHERE id=1;UPDATE editions SET rel_path='nested/other' WHERE id=2",
        ] {
            f.sql(sql);
            assert_eq!(run(&f,1,true,&bin).unwrap_err().code(),ErrorCode::InvalidArgument);
            assert_eq!(counts(&f),(3,3));
        }
        assert!(bin.0.lock().unwrap().is_empty());
    }
    #[test]
    fn accepts_long_unicode_folder_and_ignores_sibling_prefix() {
        let f = fixture();
        let rel = "長い名前/".repeat(60) + "作品";
        let path = benzi_platform::volume_path(&f._dir.path().join("mock"), &rel).unwrap();
        fs::create_dir_all(&path).unwrap();
        f.db.write(move |tx| {
            tx.execute(
                "UPDATE editions SET format='folder',rel_path=?1 WHERE id=1",
                [&rel],
            )?;
            tx.execute(
                "UPDATE editions SET rel_path=?1 WHERE id=2",
                [format!("{rel}集/其他")],
            )?;
            Ok(())
        })
        .unwrap();
        let bin = Bin::default();
        assert_eq!(run(&f, 1, true, &bin).unwrap(), (WorkId(1), true));
        assert_eq!(
            bin.0.lock().unwrap().as_slice(),
            [path.canonicalize().unwrap()]
        );
    }

    #[test]
    fn protects_registered_roots_even_without_editions() {
        for registered in ["mock/作品", "mock/作品/空目录"] {
            let f = fixture();
            fs::create_dir_all(f._dir.path().join("mock/作品/空目录")).unwrap();
            f.sql("UPDATE editions SET format='folder',rel_path='作品' WHERE id=1");
            f.db.write(move |tx| {
                tx.execute(
                    "INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                     VALUES(2,1,?1,'合成',0)",
                    [registered],
                )?;
                Ok(())
            })
            .unwrap();
            let bin = Bin::default();
            assert_eq!(
                run(&f, 1, true, &bin).unwrap_err().code(),
                ErrorCode::InvalidArgument
            );
            assert!(bin.0.lock().unwrap().is_empty());
            assert_eq!(counts(&f), (3, 3));
        }
    }

    #[test]
    fn refuses_link_outside_root() {
        let f = fixture();
        let outside = f._dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        #[cfg(unix)]
        let link = f._dir.path().join("mock/link");
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd")
            .current_dir(f._dir.path())
            .args(["/D", "/C", "mklink", "/J", r"mock\link", "outside"])
            .output()
            .unwrap()
            .status
            .success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        f.sql("UPDATE editions SET format='folder',rel_path='link' WHERE id=1");
        let bin = Bin::default();
        assert_eq!(
            run(&f, 1, true, &bin).unwrap_err().code(),
            ErrorCode::InvalidArgument
        );
        assert!(bin.0.lock().unwrap().is_empty());
        assert_eq!(counts(&f), (3, 3));
    }
}
