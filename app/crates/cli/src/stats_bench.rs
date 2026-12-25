use crate::{bench::machine, env_path, safe_output, Args};
use anyhow::{ensure, Result};
use benzi_core::db::{repo::stats, LibraryDb};
use serde_json::json;
use std::{
    env, fs,
    io::Write,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const BOOKS: i64 = 25_000;
const TAGS_PER_BOOK: i64 = 8;
const SESSIONS_PER_BOOK: i64 = 4;
const ROUNDS: usize = 10;
const DAY_MS: i64 = 86_400_000;

const RATED_WORKS: &str = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
             INSERT INTO works(id,title,title_norm,rating,created_at,updated_at)
             SELECT i,printf('Synthetic book %05d',i),printf('synthetic book %05d',i),
                    CASE WHEN i%5<>0 THEN 1+(i-1)/5%10 END,?2-(i%1100)*?3,?2 FROM n";

#[test]
fn stats_bench_ratings() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let db = LibraryDb::open(temp.path())?;
    db.write(|tx| {
        tx.execute(RATED_WORKS, (50, 100 * DAY_MS, DAY_MS))?;
        let counts: (i64, i64) = tx.query_row(
            "SELECT count(DISTINCT rating),count(rating) FROM works",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(counts, (10, 40));
        Ok(())
    })?;
    Ok(())
}

pub(super) fn run(opts: Args) -> Result<()> {
    opts.finish()?;
    let protected = env::var_os("BENZI_LIBRARY")
        .map(Into::into)
        .into_iter()
        .collect::<Vec<_>>();
    let out = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P2-010"),
        &protected,
    )?;
    fs::create_dir_all(&out)?;
    let temp = tempfile::tempdir_in(&out)?;
    let db = LibraryDb::open(temp.path())?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    db.write(move |tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic','Synthetic',0);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<800)
             INSERT INTO tags(id,namespace,name,name_norm,created_at)
             SELECT i,CASE WHEN i%2=0 THEN 'author' ELSE 'language' END,
                    printf('Synthetic tag %03d',i),printf('synthetic tag %03d',i),0 FROM n;",
        )?;
        tx.execute(RATED_WORKS, (BOOKS, now, DAY_MS))?;
        tx.execute_batch(
            "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             SELECT id,id,1,printf('book-%05d',id),title,
                    CASE id%3 WHEN 0 THEN 'folder' WHEN 1 THEN 'zip' ELSE 'cbz' END,
                    id,0,25,CASE WHEN id%10=0 THEN 'missing' ELSE 'ok' END,created_at,updated_at,1
             FROM works;",
        )?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i+1<?1)
             INSERT INTO work_tags(work_id,tag_id,source,created_at)
             SELECT w.id,1+(w.id+n.i*97)%800,'manual',w.created_at FROM works w CROSS JOIN n",
            [TAGS_PER_BOOK],
        )?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i+1<?1),
             finished AS (SELECT e.id AS edition_id,?2-((e.id+n.i*13)%180)*?3 AS ended_at
                          FROM editions e CROSS JOIN n)
             INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,
                                          max_page,page_count,pages_turned)
             SELECT edition_id,ended_at-CASE WHEN edition_id%10=0 THEN 1000 ELSE 30000 END,
                    ended_at,0,10,10,25,10 FROM finished",
            (SESSIONS_PER_BOOK, now, DAY_MS),
        )?;
        Ok(())
    })?;

    db.read(|conn| stats::overview(conn, 0, now))?;
    let mut runs = Vec::with_capacity(ROUNDS);
    for _ in 0..ROUNDS {
        let start = Instant::now();
        let overview = db.read(|conn| stats::overview(conn, 0, now))?;
        runs.push(start.elapsed().as_secs_f64() * 1_000.0);
        ensure!(
            overview
                .ratings
                .iter()
                .all(|bucket| bucket.score.is_none_or(|score| (1..=10).contains(&score))),
            "统计基准出现非法评分"
        );
        ensure!(
            overview.editions == 22_500 && overview.reading.sessions == 90_000,
            "合成库统计异常"
        );
    }
    let mut sorted = runs.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    let (p50, p95, max) = (percentile(50), percentile(95), percentile(100));
    let report = json!({
        "machine": machine(),
        "dataset": {
            "type": "synthetic",
            "books": BOOKS,
            "tags_per_book": TAGS_PER_BOOK,
            "sessions": BOOKS * SESSIONS_PER_BOOK,
        },
        "cache": "hot",
        "runs": runs,
        "p50": p50,
        "p95": p95,
        "max": max,
        "unit": "ms",
    });
    let path = out.join(format!("{now}.json"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    serde_json::to_writer_pretty(&mut file, &report)?;
    writeln!(file)?;
    println!("stats_overview: p50={p50:.3} ms, p95={p95:.3} ms, max={max:.3} ms");
    println!("raw: {}", path.display());
    Ok(())
}
