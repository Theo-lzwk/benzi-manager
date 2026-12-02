use super::{env_path, safe_output, Args};
use anyhow::{ensure, Context, Result};
use benzi_core::{
    db::{
        repo::{
            roots::{self, BusType, NewRoot, VolumeInfo},
            RootId,
        },
        LibraryDb,
    },
    scan::{run_scan, ScanMode, ScanOutcome, ScanRequest, ScanSummary},
};
use serde_json::{json, Value};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

fn fresh(dir: &Path) -> Result<(LibraryDb, RootId)> {
    fs::create_dir(dir)?;
    let db = LibraryDb::open(dir)?;
    let root = db.write(|tx| {
        let volume = roots::upsert_volume(
            tx,
            &VolumeInfo {
                serial: 1,
                guid_path: None,
                label: None,
                fs_name: None,
                bus_type: BusType::Unknown,
                seek_penalty: None,
                last_mount: None,
                last_seen_at: 0,
            },
        )?;
        roots::insert(
            tx,
            &NewRoot {
                volume_id: volume,
                rel_path: String::new(),
                display_name: "基准资料库".into(),
                enabled: true,
                added_at: 0,
            },
        )
    })?;
    Ok((db, root))
}
fn scan(
    db: &LibraryDb,
    id: RootId,
    path: &Path,
    mode: ScanMode,
    threads: usize,
) -> Result<(ScanSummary, f64)> {
    let begin = Instant::now();
    let s = run_scan(
        db,
        &ScanRequest {
            root_id: id,
            root_path: path.into(),
            mode,
            threads,
            subtree: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )?;
    Ok((s, begin.elapsed().as_secs_f64() * 1000.))
}

fn saved(base: &Path, key: &str) -> Result<Option<PathBuf>> {
    let mut dirs = fs::read_dir(base)?.collect::<std::io::Result<Vec<_>>>()?;
    dirs.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
    for entry in dirs {
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let dir = entry.path();
        if fs::read_to_string(dir.join("dataset.key")).is_ok_and(|s| s == key) {
            let db = dir.join("baseline/library.db");
            if db.is_file() {
                return Ok(Some(db));
            }
        }
    }
    Ok(None)
}
fn snapshot(db: &Path, dir: &Path) -> Result<PathBuf> {
    fs::create_dir(dir)?;
    let copy = dir.join("library.db");
    // 源库已关闭，WAL 已归并。每个被测增量轮次使用同一基线的独立副本。
    fs::copy(db, &copy)?;
    Ok(copy)
}
fn machine() -> Value {
    #[cfg(windows)]
    {
        let result=std::process::Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
            r#"$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); Add-Type -AssemblyName Microsoft.VisualBasic; @{cpu=(Get-ItemProperty -LiteralPath 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0').ProcessorNameString.Trim();memory_bytes=[Microsoft.VisualBasic.Devices.ComputerInfo]::new().TotalPhysicalMemory;os=[Environment]::OSVersion.VersionString}|ConvertTo-Json -Compress"#]).output();
        if let Ok(out) = result {
            if out.status.success() {
                if let Ok(v) = serde_json::from_slice(&out.stdout) {
                    return v;
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let info = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
        let mem = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let cpu = info.lines().find_map(|s| {
            s.strip_prefix("model name")
                .and_then(|v| v.split_once(':'))
                .map(|(_, v)| v.trim())
        });
        let ram = mem
            .lines()
            .find_map(|s| s.strip_prefix("MemTotal:"))
            .and_then(|s| s.split_whitespace().next())
            .and_then(|s| s.parse::<u64>().ok());
        return json!({"cpu":cpu,"memory_bytes":ram.map(|n|n*1024),"os":"linux"});
    }
    #[cfg(not(target_os = "linux"))]
    json!({"cpu":std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_|std::env::consts::ARCH.into()),"memory_bytes":Value::Null,"os":std::env::consts::OS})
}
fn report(mode: ScanMode, threads: usize, runs: Vec<Value>, mut times: Vec<f64>) -> Value {
    times.sort_by(f64::total_cmp);
    let percentile = |p: usize| times[(times.len() * p).div_ceil(100) - 1];
    json!({"mode":mode.as_str(),"threads":threads,"runs":runs,"p50":percentile(50),"p95":percentile(95),"max":times.last(),"unit":"ms"})
}
fn record(s: &ScanSummary, ms: f64) -> Value {
    json!({"ms":ms,"status":s.status.as_str(),"checked":s.stats.dirs_checked,"changed":s.stats.dirs_changed,"added":s.stats.editions_added,"updated":s.stats.editions_updated,"missing":s.stats.editions_missing,"relinked":s.stats.editions_relinked,"issues":s.stats.issues,"unsupported_archives":s.unsupported_archives})
}

pub(super) fn run(path: PathBuf, mut opts: Args) -> Result<()> {
    let mut threads = opts
        .string("--threads", "1,8,12")?
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<usize>, _>>()?;
    ensure!(
        !threads.is_empty() && threads.iter().all(|&n| n > 0),
        "线程数须为正整数"
    );
    let mut rounds = opts.string("--rounds", "5")?.parse::<usize>()?;
    ensure!(rounds > 0, "轮数须为正整数");
    let mode = opts.string("--mode", "both")?;
    let cache = opts.string("--cache", "hot")?;
    ensure!(
        matches!(mode.as_str(), "both" | "full" | "incremental")
            && matches!(cache.as_str(), "hot" | "cold"),
        "模式或缓存选项无效"
    );
    let fresh_db = opts.0.remove("--fresh-db").is_some();
    let fingerprints = opts.0.remove("--prepare-fingerprints").is_some();
    let output = opts.path("--out");
    opts.finish()?;
    if cache == "cold" {
        eprintln!("请在安全弹出并重新插上外置盘后、不要打开该盘的情况下运行");
        threads.truncate(1);
        rounds = 1;
    }
    let path = fs::canonicalize(path)?;
    let mut protected = vec![path.clone()];
    if let Some(p) = std::env::var_os("BENZI_LIBRARY") {
        protected.push(p.into());
    }
    let base = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P1-002"),
        &protected,
    )?;
    fs::create_dir_all(&base)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    let out = if let Some(p) = output {
        safe_output(&p, &protected)?
    } else {
        base.join(format!("{stamp}.json"))
    };
    ensure!(!out.try_exists()?, "输出 JSON 已存在");
    let dir = base.join(stamp);
    fs::create_dir(&dir)?;
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    let key = format!("{:016x}", hash.finish());
    let mut baseline = if fresh_db { None } else { saved(&base, &key)? };
    let mut dataset = Value::Null;
    let mut metrics = Vec::new();
    if cache == "hot" && mode != "incremental" {
        let (db, id) = fresh(&dir.join("warmup"))?;
        scan(&db, id, &path, ScanMode::Full, threads[0])?;
    }
    for &n in &threads {
        if mode != "incremental" {
            let mut runs = Vec::new();
            let mut times = Vec::new();
            for i in 0..rounds {
                let location = dir.join(format!("full-{n}-{i}-{}", metrics.len()));
                let (db, id) = fresh(&location)?;
                let (s, ms) = scan(&db, id, &path, ScanMode::Full, n)?;
                dataset = json!({"files":s.files_listed,"directories":s.stats.dirs_checked,"books":s.stats.editions_added});
                if fingerprints && i + 1 == rounds {
                    scan(&db, id, &path, ScanMode::Verify, n)?;
                }
                if s.status == ScanOutcome::Ok || s.status == ScanOutcome::Partial {
                    baseline = Some(location.join("library.db"));
                }
                runs.push(record(&s, ms));
                times.push(ms);
            }
            metrics.push(report(ScanMode::Full, n, runs, times));
        }
        if mode == "full" || (cache == "cold" && mode == "both") {
            continue;
        }
        if baseline.is_none() {
            ensure!(cache != "cold", "冷增量需先在拔插前完成一次 full 基准");
            let location = dir.join("setup");
            let (db, id) = fresh(&location)?;
            let (s, _) = scan(&db, id, &path, ScanMode::Full, n)?;
            dataset = json!({"files":s.files_listed,"directories":s.stats.dirs_checked,"books":s.stats.editions_added});
            if fingerprints {
                scan(&db, id, &path, ScanMode::Verify, n)?;
            }
            baseline = Some(location.join("library.db"));
        }
        let source = baseline.as_deref().context("缺少基线")?;
        if dataset.is_null() {
            dataset =
                serde_json::from_reader(fs::File::open(source.with_file_name("dataset.json"))?)?;
        }
        if cache == "hot" && mode == "incremental" && metrics.is_empty() {
            let warm = dir.join("warmup");
            snapshot(source, &warm)?;
            let db = LibraryDb::open(&warm)?;
            scan(&db, RootId(1), &path, ScanMode::Incremental, n)?;
        }
        let mut runs = Vec::new();
        let mut times = Vec::new();
        for i in 0..rounds {
            let location = dir.join(format!("inc-{n}-{i}-{}", metrics.len()));
            snapshot(source, &location)?;
            let db = LibraryDb::open(&location)?;
            let (s, ms) = scan(&db, RootId(1), &path, ScanMode::Incremental, n)?;
            runs.push(record(&s, ms));
            times.push(ms);
        }
        metrics.push(report(ScanMode::Incremental, n, runs, times));
    }
    dataset["kind"] = json!(if protected
        .iter()
        .skip(1)
        .any(|p| same_file::is_same_file(p, &path).unwrap_or(false))
    {
        "library"
    } else {
        "synthetic"
    });
    if let Some(source) = baseline {
        let dest = snapshot(&source, &dir.join("baseline"))?;
        serde_json::to_writer(
            fs::File::create_new(dest.with_file_name("dataset.json"))?,
            &dataset,
        )?;
        fs::write(dir.join("dataset.key"), key)?;
    }
    let data =
        json!({"machine":machine(),"dataset":dataset,"cache":cache,"unit":"ms","runs":metrics});
    let mut file = fs::File::create_new(out)?;
    serde_json::to_writer_pretty(&mut file, &data)?;
    file.write_all(b"\n")?;
    let cells = metrics
        .iter()
        .map(|v| {
            format!(
                "{} / {} 线程 / p50 {:.2} ms",
                v["mode"].as_str().unwrap_or(""),
                v["threads"],
                v["p50"].as_f64().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>();
    println!("| {cache} | {} 轮 | {} |", rounds, cells.join(" | "));
    Ok(())
}
