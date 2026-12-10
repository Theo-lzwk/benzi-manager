use crate::{bench::machine, env_path, safe_output, Args};
use anyhow::{ensure, Result};
use benzi_core::{
    db::{repo::suggestions, LibraryDb},
    naming,
    suggestions::generate,
};
use serde_json::{json, Value};
use std::{
    env, fs,
    hint::black_box,
    io::Write,
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const BOOKS: i64 = 25_000;

fn synthetic_name(id: i64) -> String {
    let event = id % 120 + 1;
    let author = id % 500;
    let ip = id % 300;
    match id % 5 {
        0 => format!(
            "(C{event}) [合成社 (字模{author})] エルフと天使 {id} (试制图{ip}) [English] [Digital]"
        ),
        1 => format!("(阅毕) 【试制汉化组】 [轮廓社 (测绘{author})] 合成稿 {id} (试制图{ip})"),
        2 => format!("(C{event}) [轮廓社(测绘{author})] エルフ {id} [English]"),
        3 => format!("[样稿{author}] 合成稿 {id} (COMIC 合成刊 第2号)"),
        _ => format!("合成稿 {id}"),
    }
}

fn seed(path: &Path, books: i64) -> Result<LibraryDb> {
    let db = LibraryDb::open(path)?;
    db.write(move |tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic','合成根目录',0);",
        )?;
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<?1)
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             SELECT i,printf('Synthetic %d',i),printf('synthetic %d',i),0,0 FROM n",
            [books],
        )?;
        let mut insert = tx.prepare(
            "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,added_at,updated_at,seen_scan_id)
             VALUES (?1,1,printf('book-%d',?1),?2,'zip',?1,0,25,0,0,1)",
        )?;
        for id in 1..=books {
            insert.execute((id, synthetic_name(id)))?;
        }
        Ok(())
    })?;
    Ok(db)
}

fn report(name: &str, runs: Vec<f64>, unit: &str) -> Value {
    let mut sorted = runs.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: usize| sorted[(sorted.len() * p).div_ceil(100) - 1];
    let (p50, p95, max) = (percentile(50), percentile(95), percentile(100));
    let mean = runs.iter().sum::<f64>() / runs.len() as f64;
    println!("{name}: p50={p50:.3} {unit}, p95={p95:.3} {unit}, max={max:.3} {unit}, mean={mean:.3} {unit}");
    json!({"runs": runs, "p50": p50, "p95": p95, "max": max, "mean": mean, "unit": unit})
}

pub(super) fn run(mut opts: Args) -> Result<()> {
    let sample_count: i64 = opts.string("--sample-count", "0")?.parse()?;
    opts.finish()?;
    ensure!(sample_count >= 0, "合成样本数量不能为负数");
    let protected = env::var_os("BENZI_LIBRARY")
        .map(Into::into)
        .into_iter()
        .collect::<Vec<_>>();
    let out = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P2-015"),
        &protected,
    )?;
    fs::create_dir_all(&out)?;
    let temp = tempfile::tempdir_in(&out)?;
    let db = seed(temp.path(), BOOKS)?;
    let mut rebuild = Vec::new();
    for _ in 0..5 {
        db.write(|tx| {
            tx.execute("DELETE FROM tag_suggestions", [])?;
            Ok(())
        })?;
        let start = Instant::now();
        generate(&db, &[], || false, |_| {})?;
        rebuild.push(start.elapsed().as_secs_f64() * 1_000.0);
    }

    let mut list = Vec::new();
    let mut summary = Vec::new();
    let mut cursor = None;
    let filter = suggestions::Filter::default();
    db.read(|conn| suggestions::list(conn, filter, None, 100))?;
    db.read(suggestions::summary)?;
    for _ in 0..20 {
        let start = Instant::now();
        let page = db.read(|conn| suggestions::list(conn, filter, cursor, 100))?;
        list.push(start.elapsed().as_secs_f64() * 1_000.0);
        ensure!(
            page.works.len() == 100 && page.next.is_some(),
            "合成建议分页不足"
        );
        cursor = page.next;
        let start = Instant::now();
        db.read(suggestions::summary)?;
        summary.push(start.elapsed().as_secs_f64() * 1_000.0);
    }
    let mut parse = Vec::new();
    for id in 1..=BOOKS {
        let name = synthetic_name(id);
        let start = Instant::now();
        black_box(naming::suggest(black_box(&name)));
        parse.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }

    let mut namespaces = Vec::new();
    if sample_count > 0 {
        let sample = tempfile::tempdir_in(&out)?;
        let db = seed(sample.path(), sample_count)?;
        generate(&db, &[], || false, |_| {})?;
        let stats = db.read(suggestions::summary)?;
        for namespace in [
            "author",
            "circle",
            "ip",
            "character",
            "content",
            "language",
            "group",
            "attribute",
            "source",
            "type",
            "personal",
        ] {
            let (count, high) = stats
                .by_namespace
                .iter()
                .find(|row| row.namespace.as_str() == namespace)
                .map_or((0, 0), |row| (row.count, row.high));
            println!("{namespace}: {count} {high}");
            namespaces.push(json!({"namespace": namespace, "count": count, "high": high}));
        }
    }
    let raw = json!({
        "machine": machine(),
        "dataset": {"type": "synthetic", "books": BOOKS, "sample_books": sample_count},
        "cache": "hot",
        "rebuild": report("rebuild", rebuild, "ms"),
        "list": report("suggestions_list", list, "ms"),
        "summary": report("suggestions_summary", summary, "ms"),
        "parse": report("suggest", parse, "us"),
        "sample_namespaces": namespaces,
    });
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let path = out.join(format!("{timestamp}.json"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    serde_json::to_writer_pretty(&mut file, &raw)?;
    writeln!(file)?;
    Ok(())
}
