use crate::{bench::machine, env_path, safe_output, Args};
use anyhow::{ensure, Result};
use benzi_core::{
    db::{
        migrate::{apply_library, library_migrations},
        repo::{tags::TagNamespace, works, RootId, WorkId},
        LibraryDb,
    },
    query::{self, LibraryQuery, SortKey, StatusFilter},
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{env, fs, hint::black_box, io::Write, path::Path, time::Instant};

const BOOKS: i64 = 25_000;
const TAGS_PER_BOOK: i64 = 8;

fn seed(data: &Path) -> Result<()> {
    let path = data.join("library.db");
    #[cfg(windows)]
    let mut conn = Connection::open_with_flags_and_vfs(
        &path,
        rusqlite::OpenFlags::default(),
        "win32-longpath",
    )?;
    #[cfg(not(windows))]
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;
    apply_library(&mut conn, data, &library_migrations()[..1])?;
    let tx = conn.transaction()?;
    tx.execute_batch(
        "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
         VALUES (1,1,'synthetic-a','Synthetic A',0),(2,1,'synthetic-b','Synthetic B',0);
         CREATE TEMP TABLE synthetic_ids(id INTEGER PRIMARY KEY);
         CREATE TEMP TABLE synthetic_offsets(n INTEGER PRIMARY KEY);",
    )?;
    tx.execute(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
         INSERT INTO synthetic_ids SELECT i FROM n",
        [BOOKS],
    )?;
    tx.execute(
        "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i+1<?1)
         INSERT INTO synthetic_offsets SELECT i FROM n",
        [TAGS_PER_BOOK],
    )?;
    tx.execute_batch(
        "INSERT INTO works(id,title,title_norm,rating,created_at,updated_at)
         SELECT id, title, lower(title), NULL, 0, 0 FROM (
           SELECT id, printf('%s ＡＢＣ カタカナ %05d', CASE WHEN id%3=0 THEN 'Journal' ELSE 'Atlas' END,id) AS title
           FROM synthetic_ids);
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                              page_count,status,added_at,updated_at,seen_scan_id)
         SELECT id,id,CASE WHEN id%4=0 THEN 2 ELSE 1 END,printf('book-%05d',id),title,
                CASE id%3 WHEN 0 THEN 'folder' WHEN 1 THEN 'zip' ELSE 'cbz' END,
                100,0,25,CASE WHEN id%5=0 THEN 'missing' ELSE 'ok' END,id,0,1 FROM works;
         INSERT INTO tags(id,namespace,name,name_norm,created_at)
         SELECT id,CASE WHEN id<=256 THEN 'author' ELSE 'content' END,name,lower(name),0 FROM (
           SELECT id, printf('%s %04d', CASE
             WHEN id>256 THEN 'Topic' WHEN id%4=0 THEN 'Writer' ELSE 'Maker' END,id) AS name
           FROM synthetic_ids WHERE id<=2048);
         INSERT INTO work_tags(work_id,tag_id,source,created_at)
         SELECT id,1+256*n+((id*17+n*13)%256),'filename',0
         FROM synthetic_ids CROSS JOIN synthetic_offsets;
         INSERT INTO series(id,name,name_norm,source,created_at)
         SELECT id,name,lower(name),'folder',0 FROM (
           SELECT id,printf('%s %04d',CASE WHEN id%5=0 THEN 'Retired' ELSE 'Active' END,id) AS name
           FROM synthetic_ids WHERE id<=1000);
         INSERT INTO work_series(work_id,series_id,source)
         SELECT id,1+(id%1000),'folder' FROM synthetic_ids;",
    )?;
    tx.commit()?;
    // 单独应用 DDL，后续各轮打开同一版本的副本，测量包含回填的打开耗时。
    apply_library(&mut conn, data, library_migrations())?;
    // 初始版本使用旧评分单位，升级后再填充十档整数分，避免被迁移折半。
    conn.execute("UPDATE works SET rating=1+id%10 WHERE id%7<>0", [])?;
    ensure!(
        conn.query_row(
            "SELECT count(*) FROM works WHERE rating NOT BETWEEN 1 AND 10",
            [],
            |r| r.get::<_, i64>(0)
        )? == 0,
        "查询基准出现非法评分"
    );
    Ok(())
}

#[test]
fn query_bench_ratings() -> Result<()> {
    let temp = tempfile::tempdir()?;
    seed(temp.path())?;
    let conn = Connection::open(temp.path().join("library.db"))?;
    let counts: (i64, i64, i64) = conn.query_row(
        "SELECT count(rating),count(*),count(DISTINCT rating) FROM works",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(counts, (BOOKS - BOOKS / 7, BOOKS, 10));
    Ok(())
}

fn record(times: Vec<f64>) -> Value {
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    json!({"runs":times,"p50":percentile(50),"p95":percentile(95),"max":percentile(100),"unit":"ms"})
}

fn timed<T>(runs: &mut Vec<f64>, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let start = Instant::now();
    let value = f()?;
    runs.push(start.elapsed().as_secs_f64() * 1000.0);
    Ok(value)
}

pub(super) fn run(mut opts: Args) -> Result<()> {
    let rounds: usize = opts.string("--rounds", "5")?.parse()?;
    opts.finish()?;
    ensure!(rounds >= 5, "基准至少运行 5 轮");
    let protected = env::var_os("BENZI_LIBRARY")
        .map(Into::into)
        .into_iter()
        .collect::<Vec<_>>();
    let out = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P2-003"),
        &protected,
    )?;
    fs::create_dir_all(&out)?;
    let seed_dir = tempfile::tempdir_in(&out)?;
    seed(seed_dir.path())?;

    let mut backfill = Vec::new();
    let mut search = Vec::new();
    let mut facets = Vec::new();
    let mut add_tag = Vec::new();
    let mut query = LibraryQuery {
        text: Some("atlas author:maker -series:retired"),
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
        descending: true,
        seed: 0,
    };

    for _ in 0..rounds {
        let trial = tempfile::tempdir_in(&out)?;
        fs::copy(
            seed_dir.path().join("library.db"),
            trial.path().join("library.db"),
        )?;
        let db = timed(&mut backfill, || Ok(LibraryDb::open(trial.path())?))?;
        query.text = Some("atlas author:maker -series:retired");
        query.root = None;
        query.status = StatusFilter::All;
        let find = || Ok(db.read(|conn| query::library_query(conn, &query))?);
        black_box(find()?);
        let found = timed(&mut search, find)?;
        ensure!(!found.is_empty(), "搜索基准必须命中作品");

        query.text = None;
        query.root = Some(RootId(1));
        query.status = StatusFilter::Ok;
        let count = || Ok(db.read(|conn| query::library_facets(conn, &query))?);
        black_box(count()?);
        let counted = timed(&mut facets, count)?;
        ensure!(counted.total > 0, "筛选基准必须命中作品");

        let (tag, changed) = timed(&mut add_tag, || {
            let selection = works::WorkSelection::new((1..=BOOKS).map(WorkId).collect())?;
            Ok(db.write(move |tx| {
                works::add_tag(
                    tx,
                    &selection,
                    TagNamespace::Personal,
                    "Synthetic bulk tag",
                    1,
                )
            })?)
        })?;
        ensure!(
            tag.work_count == BOOKS && changed.len() == BOOKS as usize,
            "批量打标数量不符"
        );
    }

    let report = json!({
        "machine": machine(),
        "dataset": {"type":"synthetic","works":BOOKS,"tags_per_work":TAGS_PER_BOOK},
        "cache":"hot",
        "search": record(search),
        "facets": record(facets),
        "add_tag": record(add_tag),
        "backfill": record(backfill),
    });
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out.join(format!("{timestamp}.json")))?;
    serde_json::to_writer_pretty(&mut file, &report)?;
    writeln!(file)?;
    for name in ["search", "facets", "add_tag", "backfill"] {
        println!(
            "{name}: p50={} ms, p95={} ms, max={} ms",
            report[name]["p50"], report[name]["p95"], report[name]["max"]
        );
    }
    Ok(())
}
