use super::*;
use std::time::{Duration, Instant};

// 只有合成目录，核验确实走所属卷的系统探测，不以固定返回值估算实际读取成本。
fn real_volume(shelf: &Shelf) -> (u32, PathBuf) {
    let (mount, rel) =
        benzi_platform::split_volume_path(&shelf.root().canonicalize().unwrap()).unwrap();
    let serial = benzi_platform::volume_of(&mount).unwrap().serial;
    shelf
        .db
        .write(move |tx| {
            tx.execute("UPDATE volumes SET serial=?1 WHERE id=1", [serial])?;
            tx.execute("UPDATE roots SET rel_path=?1 WHERE id=1", [rel])?;
            Ok(())
        })
        .unwrap();
    (serial, mount)
}
fn serial_of(mount: &Path) -> Option<u32> {
    benzi_platform::volume_of(mount).ok().map(|v| v.serial)
}

// 文件系统为热缓存。独立于常规测试，按 S001 要求分别保留五次原值。
#[test]
#[ignore = "仅性能复核；合成 1200 个真实版本"]
fn desktop_search_benchmark() {
    let shelf = Shelf::new("other:美食");
    let volume = real_volume(&shelf);
    let mut metrics = std::collections::BTreeMap::<&str, Vec<f64>>::new();
    let mut measure =
        |kind: &'static str, index: &DesktopIndex, text: &str, expected: usize, facets: bool| {
            let now = Instant::now();
            let count = index
                .read(
                    [text],
                    || vec![volume.clone()],
                    serial_of,
                    || false,
                    |v| {
                        if facets {
                            Ok(v.facets(&query(text), true)?.total as usize)
                        } else {
                            Ok(v.list(&query(text), true)?.len())
                        }
                    },
                )
                .unwrap();
            let elapsed = now.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(count, expected, "{kind}");
            metrics.entry(kind).or_default().push(elapsed);
        };
    println!("BENCH_PID={}", std::process::id());
    shelf.sql("WITH RECURSIVE ids(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM ids WHERE i<1200)
        INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'合成','合成',0,0 FROM ids;
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT id,id,1,printf('%d',id)||CASE WHEN id%3=1 THEN '' ELSE '.zip' END,'合成',
            CASE WHEN id%3=1 THEN 'folder' ELSE 'zip' END,1,1,1,id,1,1 FROM works WHERE id>=4;");
    let words = "other:美食,other:旅行,other:山水,artist:画家";
    let zip = archive(words);
    for i in 4..=1200 {
        if i % 3 == 1 {
            let dir = shelf.root().join(i.to_string());
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("ComicInfo.xml"), xml(words)).unwrap();
            fs::write(dir.join("001.jpg"), b"x").unwrap();
        } else {
            fs::write(shelf.root().join(format!("{i}.zip")), &zip).unwrap();
        }
    }
    for _ in 0..5 {
        measure(
            "first",
            &DesktopIndex::new(shelf.db.clone()),
            "美食",
            1200,
            false,
        );
    }
    assert_eq!(
        shelf
            .index
            .read(
                ["美食"],
                || vec![volume.clone()],
                serial_of,
                || false,
                |view| view.list(&query("美食"), true)
            )
            .unwrap()
            .len(),
        1200
    );
    for _ in 0..5 {
        measure("hot", &shelf.index, "美食", 1200, false);
        measure("hot_facets", &shelf.index, "美食", 1200, true);
        std::thread::sleep(Duration::from_millis(3100));
        measure("interval", &shelf.index, "美食", 1200, false);
    }
    for run in 1..=5 {
        let tag = format!("变化{run}{}", "字".repeat(run));
        fs::write(shelf.sidecar(), xml(&format!("other:{tag}"))).unwrap();
        shelf.index.changed(&benzi_core::watch::WatchBatch {
            root_id: benzi_core::db::repo::RootId(1),
            scope: benzi_core::watch::WatchScope::Directories(vec!["目录".into()]),
        });
        measure("one_change", &shelf.index, &tag, 1, false);
    }
    println!("BENCH_METRICS={}", serde_json::to_string(&metrics).unwrap());
}

#[test]
#[ignore = "同规模下校验作品 ID 与词序号联合查找，复核三词和分面"]
fn desktop_search_benchmark_logical() {
    let shelf = Shelf::new("other:美食");
    shelf.configure(false, rules());
    shelf.sql("WITH RECURSIVE ids(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM ids WHERE i<25000)
        INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'合成','合成',0,0 FROM ids;
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT id,id,1,printf('模拟%d',id),'合成','zip',1,1,1,id,1,1 FROM works WHERE id>3;
        WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<8)
        INSERT INTO tags(id,namespace,name,name_norm,created_at) SELECT i,'personal',printf('标签%d',i),printf('标签%d',i),0 FROM ids;
        INSERT INTO work_tags(work_id,tag_id,source,created_at) SELECT w.id,t.id,'manual',0 FROM works w CROSS JOIN tags t;
        UPDATE works SET notes='保存的文字' WHERE id%20=0;");
    let mut metrics = std::collections::BTreeMap::<String, Vec<f64>>::new();
    let mut measure =
        |label: &str, q: &LibraryQuery<'_>, facets: bool, legacy: u64, desktop: u64| {
            for public in [true, false] {
                for run in 0..6 {
                    let now = Instant::now();
                    let count = if public {
                        shelf
                            .db
                            .read(|conn| {
                                if facets {
                                    Ok(query::library_facets(conn, q)?.total)
                                } else {
                                    Ok(query::library_query(conn, q)?.len() as u64)
                                }
                            })
                            .unwrap()
                    } else {
                        shelf
                            .index
                            .read(
                                q.text,
                                || panic!("关闭来源不探测卷"),
                                |_| panic!("关闭来源不核验卷"),
                                || false,
                                |view| {
                                    if facets {
                                        Ok(view.facets(q, true)?.total)
                                    } else {
                                        Ok(view.list(q, true)?.len() as u64)
                                    }
                                },
                            )
                            .unwrap()
                    };
                    let elapsed = now.elapsed().as_secs_f64() * 1000.;
                    assert_eq!(count, if public { legacy } else { desktop }, "{label}");
                    if run > 0 {
                        let route = if public { "public" } else { "desktop" };
                        metrics
                            .entry(format!("{label}_{route}"))
                            .or_default()
                            .push(elapsed);
                    }
                }
            }
        };
    let q = query("文字 合成 -无关");
    measure("logical_list", &q, false, 0, 1250);
    measure("logical_facets", &q, true, 0, 1250);
    // 对齐 cli/src/query_bench.rs 的词、筛选和分布，只计已打开库的查询。
    shelf.sql("DELETE FROM work_tags; DELETE FROM tags;
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES (2,1,'库乙','合成乙',0);
        UPDATE works SET title=printf('%s ＡＢＣ カタカナ %05d', CASE WHEN id%3=0 THEN 'Journal' ELSE 'Atlas' END,id),
            rating=CASE WHEN id%7<>0 THEN 1+id%10 END, notes=NULL;
        UPDATE works SET title_norm=lower(title),search_key=replace(lower(title),'ＡＢＣ カタカナ','abc かたかな');
        UPDATE editions SET root_id=CASE WHEN id%4=0 THEN 2 ELSE 1 END,
            format=CASE id%3 WHEN 0 THEN 'folder' WHEN 1 THEN 'zip' ELSE 'cbz' END,
            page_count=25,status=CASE WHEN id%5=0 THEN 'missing' ELSE 'ok' END;
        INSERT INTO tags(id,namespace,name,name_norm,search_key,created_at)
        SELECT id,CASE WHEN id<=256 THEN 'author' ELSE 'content' END,t,lower(t),lower(t),0 FROM (
         SELECT id, printf('%s %04d', CASE WHEN id>256 THEN 'Topic' WHEN id%4=0 THEN 'Writer' ELSE 'Maker' END,id) AS t
         FROM works WHERE id<=2048);
        WITH RECURSIVE offsets(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM offsets WHERE n<7)
        INSERT INTO work_tags(work_id,tag_id,source,created_at)
        SELECT id,1+256*n+((id*17+n*13)%256),'filename',0 FROM works CROSS JOIN offsets;
        INSERT INTO series(id,name,name_norm,search_key,source,created_at)
        SELECT id,t,lower(t),lower(t),'folder',0 FROM (
          SELECT id,printf('%s %04d',CASE WHEN id%5=0 THEN 'Retired' ELSE 'Active' END,id) AS t
          FROM works WHERE id<=1000);
        INSERT INTO work_series(work_id,series_id,source)
        SELECT id,1+(id%1000),'folder' FROM works;");
    let s003 = LibraryQuery {
        status: StatusFilter::All,
        descending: true,
        ..query("atlas author:maker -series:retired")
    };
    let expected = (1..=25000)
        .filter(|id| id % 3 != 0 && (1 + (id * 17) % 256) % 4 != 0 && (1 + id % 1000) % 5 != 0)
        .count() as u64;
    measure("s003_list", &s003, false, expected, expected);
    let facets = LibraryQuery {
        text: None,
        root: Some(RootId(1)),
        descending: true,
        ..query("")
    };
    measure("s003_facets", &facets, true, 15000, 15000);
    shelf.sql("UPDATE works SET notes='保存的文字' WHERE id%20=0;");
    let mixed = LibraryQuery {
        text: Some("文字 author:maker -series:retired"),
        ..s003
    };
    measure("mixed_list", &mixed, false, 0, 1250);
    measure("mixed_facets", &mixed, true, 0, 1250);
    println!("BENCH_METRICS={}", serde_json::to_string(&metrics).unwrap());
}

// 大批真实短包，首次与常驻分开计时，另测初建中的普通只读请求和停止响应。
#[test]
#[ignore = "合成 25000 份短 ZIP；仅在隔离临时目录进行性能复核"]
fn desktop_search_benchmark_archives() {
    use std::{
        cell::Cell,
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
    };
    println!("BENCH_PID={}", std::process::id());
    let shelf = Shelf::new("other:美食");
    let volume = real_volume(&shelf);
    shelf.sql("WITH RECURSIVE ids(i) AS (VALUES(4) UNION ALL SELECT i+1 FROM ids WHERE i<25000)
        INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT i,'合成','合成',0,0 FROM ids;
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        SELECT id,id,1,printf('合成%d.zip',id),'合成','zip',1,1,1,id,1,1 FROM works WHERE id>3;
        UPDATE editions SET rel_path=printf('合成%d.zip',id),format='zip' WHERE id<=3;
        WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<8)
        INSERT INTO tags(id,namespace,name,name_norm,created_at) SELECT i,'personal',printf('标签%d',i),printf('标签%d',i),0 FROM ids;
        INSERT INTO work_tags(work_id,tag_id,source,created_at) SELECT w.id,t.id,'manual',0 FROM works w CROSS JOIN tags t;
        UPDATE works SET notes='保存的文字' WHERE id%20=0;");
    let archive = archive("other:美食,other:山水,other:旅行,artist:画家");
    for i in 1..=25000 {
        fs::write(shelf.root().join(format!("合成{i}.zip")), &archive).unwrap();
    }
    let mut metrics = std::collections::BTreeMap::<&str, Vec<f64>>::new();
    for _ in 0..5 {
        let index = DesktopIndex::new(shelf.db.clone());
        let abort = AtomicBool::new(false);
        let (tx, rx) = mpsc::sync_channel(1);
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let checks = Cell::new(0_usize);
                index.read(
                    ["美食"],
                    || vec![volume.clone()],
                    serial_of,
                    || {
                        checks.set(checks.get() + 1);
                        if checks.get() == 64 {
                            tx.send(()).unwrap();
                        }
                        abort.load(Ordering::Acquire)
                    },
                    |v| v.list(&query("美食"), true),
                )
            });
            rx.recv_timeout(Duration::from_secs(20)).unwrap();
            let now = Instant::now();
            let result = index
                .read(
                    ["title:甲"],
                    || panic!("限定标题不能探测卷"),
                    |_| panic!("限定标题不能核验卷"),
                    || false,
                    |v| v.list(&query("title:甲"), true),
                )
                .unwrap();
            metrics
                .entry("concurrent_title")
                .or_default()
                .push(now.elapsed().as_secs_f64() * 1000.);
            assert_eq!(result, [WorkId(1)]);
            let now = Instant::now();
            abort.store(true, Ordering::Release);
            assert!(matches!(worker.join().unwrap(), Err(DbError::Closed)));
            metrics
                .entry("cancel")
                .or_default()
                .push(now.elapsed().as_secs_f64() * 1000.);
        })
    }
    let mut measure = |key: &'static str, index: &DesktopIndex, facets: bool| {
        let q = query("文字 美食 -无关");
        let now = Instant::now();
        let count = index
            .read(
                q.text,
                || vec![volume.clone()],
                serial_of,
                || false,
                |view| {
                    if facets {
                        Ok(view.facets(&q, true)?.total as usize)
                    } else {
                        Ok(view.list(&q, true)?.len())
                    }
                },
            )
            .unwrap();
        let elapsed = now.elapsed().as_secs_f64() * 1000.;
        metrics.entry(key).or_default().push(elapsed);
        assert_eq!(count, 1250);
    };
    for _ in 0..5 {
        let index = DesktopIndex::new(shelf.db.clone());
        measure("zip_first", &index, false);
        measure("zip_second", &index, false);
        measure("zip_facets", &index, true);
        measure("zip_hot", &index, false);
    }
    println!("BENCH_METRICS={}", serde_json::to_string(&metrics).unwrap());
}
