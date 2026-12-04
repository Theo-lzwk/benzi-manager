use super::{env_path, safe_output, Args};
use anyhow::{ensure, Context, Result};
use benzi_core::{
    db::repo::RootId,
    watch::{RootWatcher, WatchScope},
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    sync::mpsc,
    time::{Duration, Instant},
};

pub(super) fn run(mut args: Args) -> Result<()> {
    let dir = args.path("--dir").context("缺少 --dir")?;
    let books = args.string("--books", "100")?.parse::<usize>()?;
    let quiet_ms = args.string("--quiet-ms", "3000")?.parse::<u64>()?;
    args.finish()?;
    ensure!(books > 0 && quiet_ms > 0, "本数和静默时间必须大于零");
    let quiet = Duration::from_millis(quiet_ms);
    let max_wait = quiet
        .checked_add(Duration::from_secs(10))
        .context("静默时间过长")?;
    let dir = safe_output(&dir, &[env_path("BENZI_LIBRARY")?])?;
    let data = fs::canonicalize(env_path("BENZI_DATA_DIR")?)?;
    ensure!(
        dir != data && dir.starts_with(&data),
        "测试目录必须在数据目录下"
    );
    ensure!(fs::read_dir(&dir)?.next().is_none(), "测试目录必须为空");

    let (tx, rx) = mpsc::channel();
    let mut watch = RootWatcher::start(
        RootId(1),
        dir.clone(),
        quiet,
        Box::new(move |batch| {
            let _ = tx.send((Instant::now(), batch.scope));
        }),
    )?;
    let mut written = write_books(&dir, books)?;
    let mut latencies = Vec::new();
    let start = Instant::now();
    while !written.is_empty() {
        let Ok((received, scope)) = rx.recv_timeout(max_wait.saturating_sub(start.elapsed()))
        else {
            break;
        };
        if let WatchScope::Directories(paths) = scope {
            for path in paths {
                if let Some(latency) = written
                    .remove(&path)
                    .and_then(|at| received.checked_duration_since(at))
                    .filter(|latency| *latency >= quiet)
                {
                    latencies.push(latency);
                }
            }
        }
    }
    watch.stop();
    latencies.sort_unstable();
    if !latencies.is_empty() {
        let n = latencies.len();
        println!(
            "p50={:.2} ms  p95={:.2} ms  max={:.2} ms",
            latencies[n.div_ceil(2) - 1].as_secs_f64() * 1000.,
            latencies[n - n / 20 - 1].as_secs_f64() * 1000.,
            latencies[n - 1].as_secs_f64() * 1000.
        );
    }
    let early = books - written.len() - latencies.len();
    println!(
        "books={books}  quiet_ms={quiet_ms}  missing={}  early={early}",
        written.len()
    );
    ensure!(written.is_empty() && early == 0, "监控存在遗漏或提前回调");
    Ok(())
}

fn write_books(dir: &Path, count: usize) -> io::Result<BTreeMap<String, Instant>> {
    let mut written = BTreeMap::new();
    let page = [0_u8; 4096];
    for book in 0..count {
        let name = format!("book-{book:05}");
        let target = dir.join(&name);
        fs::create_dir(&target)?;
        for i in 0..10 {
            fs::write(target.join(format!("{i:03}.jpg")), page)?;
        }
        written.insert(name, Instant::now());
    }
    Ok(written)
}
