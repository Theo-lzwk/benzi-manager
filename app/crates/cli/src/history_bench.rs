use crate::{bench::machine, env_path, safe_output, Args};
use anyhow::{ensure, Result};
use benzi_core::db::{repo::history, LibraryDb};
use serde_json::json;
use std::{
    env, fs,
    io::Write,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const BOOKS: i64 = 25_000;
const SESSIONS_PER_BOOK: i64 = 4;
const PAGE_SIZE: i64 = 50;
const PAGES: usize = 20;

pub(super) fn run(opts: Args) -> Result<()> {
    opts.finish()?;
    let protected = env::var_os("BENZI_LIBRARY")
        .map(Into::into)
        .into_iter()
        .collect::<Vec<_>>();
    let out = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P2-007"),
        &protected,
    )?;
    fs::create_dir_all(&out)?;
    let temp = tempfile::tempdir_in(&out)?;
    let db = LibraryDb::open(temp.path())?;
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic','Synthetic',0);",
        )?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             SELECT i,printf('Synthetic book %05d',i),printf('synthetic book %05d',i),0,0 FROM n",
            [BOOKS],
        )?;
        tx.execute_batch(
            "INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             SELECT id,id,1,printf('book-%05d',id),title,'folder',id,0,25,
                    CASE WHEN id%10=0 THEN 'missing' ELSE 'ok' END,0,0,1 FROM works;",
        )?;
        tx.execute(
            "WITH RECURSIVE rounds(n) AS (SELECT 0 UNION ALL SELECT n+1 FROM rounds WHERE n+1<?1),
             finished AS (SELECT editions.id AS edition_id, 100000 + (editions.id/4)*100
                          + rounds.n*1000000 AS ended_at FROM editions CROSS JOIN rounds)
             INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,
                                          max_page,page_count,pages_turned)
             SELECT edition_id,ended_at-CASE WHEN edition_id%10=0 THEN 1000 ELSE 30000 END,
                    ended_at,0,10,10,25,10 FROM finished",
            [SESSIONS_PER_BOOK],
        )?;
        Ok(())
    })?;

    // 预热首屏；正式计时逐页使用上一页的游标。
    db.read(|conn| history::list(conn, None, PAGE_SIZE, |_| true))?;
    let mut before = None;
    let mut runs = Vec::with_capacity(PAGES);
    for _ in 0..PAGES {
        let start = Instant::now();
        let page = db.read(|conn| history::list(conn, before, PAGE_SIZE, |_| true))?;
        runs.push(start.elapsed().as_secs_f64() * 1_000.0);
        ensure!(
            page.entries.len() == PAGE_SIZE as usize && page.next.is_some(),
            "合成历史分页不足"
        );
        before = page.next;
    }
    let mut sorted = runs.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    let (p50, p95, max) = (percentile(50), percentile(95), percentile(100));
    let report = json!({
        "machine": machine(),
        "dataset": {"type": "synthetic", "books": BOOKS, "sessions": BOOKS * SESSIONS_PER_BOOK},
        "cache": "hot",
        "limit": PAGE_SIZE,
        "pages": PAGES,
        "runs": runs,
        "p50": p50,
        "p95": p95,
        "max": max,
        "unit": "ms",
    });
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let path = out.join(format!("{timestamp}.json"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    serde_json::to_writer_pretty(&mut file, &report)?;
    writeln!(file)?;
    println!("history_list: p50={p50:.3} ms, p95={p95:.3} ms, max={max:.3} ms");
    println!("raw: {}", path.display());
    Ok(())
}
