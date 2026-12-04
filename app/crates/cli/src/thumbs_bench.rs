use super::{bench, env_path, safe_output, Args};
use anyhow::{ensure, Context, Result};
use benzi_core::{
    db::{
        repo::{
            editions::{self, Edition},
            settings::Settings,
            thumbs::{self, Cover, NewCover},
            VolumeId,
        },
        ThumbsDb,
    },
    error::ErrorCode,
    pages::{read_page, EditionSource},
    scan::{run_scan, ScanMode, ScanRequest},
    thumbs::{cover_rev, render_cover},
};
use rayon::{prelude::*, ThreadPool};
use serde_json::{json, Value};
use std::{
    collections::{hash_map::DefaultHasher, BTreeMap},
    fs::{self, OpenOptions},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const ROUNDS: usize = 5;

pub(super) fn run(library: PathBuf, mut opts: Args) -> Result<()> {
    let books: usize = opts.string("--books", "500")?.parse()?;
    let threads = opts
        .string("--threads", "1,10")?
        .split(',')
        .map(str::parse)
        .collect::<Result<Vec<usize>, _>>()?;
    let seed: u64 = opts.string("--seed", "42")?.parse()?;
    opts.finish()?;
    ensure!(books > 0, "样本数须为正整数");
    let max_threads = rayon::max_num_threads();
    ensure!(
        threads.iter().all(|n| (1..=max_threads).contains(n)),
        "线程数须在 1 到 {max_threads} 之间"
    );

    let library = fs::canonicalize(library)?;
    let mut protected = vec![library.clone()];
    if let Some(path) = std::env::var_os("BENZI_LIBRARY") {
        protected.push(path.into());
    }
    let base = safe_output(
        &env_path("BENZI_DATA_DIR")?.join("bench/T-P1-004"),
        &protected,
    )?;
    fs::create_dir_all(&base)?;
    let temp = tempfile::tempdir_in(&base)?;
    let (inventory, root_id) = bench::fresh(&temp.path().join("inventory"))?;
    let scan = run_scan(
        &inventory,
        &ScanRequest {
            root_id,
            root_path: library.clone(),
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: None,
        },
        &AtomicBool::new(false),
        &|_| {},
    )?;
    let mut ids = inventory.read(editions::list_ids)?;
    let candidates = ids.len();
    ids.sort_unstable_by_key(|id| {
        let mut hash = DefaultHasher::new();
        (seed, id.0).hash(&mut hash);
        (hash.finish(), id.0)
    });
    ids.truncate(books);
    let sample = inventory.read(|conn| {
        ids.into_iter()
            .filter_map(|id| editions::get(conn, id).transpose())
            .collect::<Result<Vec<_>, _>>()
    })?;
    ensure!(!sample.is_empty(), "资料库没有可抽样的版本");
    drop(inventory);

    let mut results = Vec::new();
    for (i, threads) in threads.into_iter().enumerate() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()?;
        let mut runs = Vec::with_capacity(ROUNDS);
        for round in 0..ROUNDS {
            let dir = temp.path().join(format!("run-{i}-{round}"));
            runs.push(run_round(&pool, &dir, &library, &sample)?);
        }
        results.push(json!({"threads":threads,"runs":runs}));
    }
    temp.close()?;

    let report = json!({
        "machine":bench::machine(),
        "dataset":{
            "kind":"library", "candidates":candidates, "sample_count":sample.len(), "seed":seed,
            "scan_status":scan.status.as_str(), "scan_issues":scan.stats.issues,
        },
        "cache":"hot",
        "latency_unit":"ms",
        "throughput_unit":"covers/s",
        "db_size_unit":"bytes",
        "results":results,
    });
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(base.join(format!("{stamp}.json")))?;
    serde_json::to_writer_pretty(output, &report)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn run_round(pool: &ThreadPool, dir: &Path, library: &Path, sample: &[Edition]) -> Result<Value> {
    let db = ThumbsDb::open(dir)?;
    let opts = Settings::default();
    let quality = u8::try_from(opts.thumb_quality)?;
    let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis())?;
    let start = Instant::now();
    let results = pool.install(|| {
        sample
            .par_iter()
            .map(|edition| {
                let start = Instant::now();
                generate(&db, library, edition, opts.thumb_size, quality, now)?;
                Ok(start.elapsed().as_secs_f64() * 1000.0)
            })
            .collect::<Vec<Result<f64, ErrorCode>>>()
    });
    let seconds = start.elapsed().as_secs_f64();
    drop(db);
    let mut elapsed = Vec::with_capacity(sample.len());
    let mut failures = BTreeMap::new();
    for result in results {
        match result {
            Ok(ms) => elapsed.push(ms),
            Err(code) => *failures.entry(code.as_str()).or_insert(0) += 1,
        }
    }
    elapsed.sort_unstable_by(f64::total_cmp);
    let percentile = |p: usize| {
        elapsed
            .len()
            .checked_mul(p)?
            .div_ceil(100)
            .checked_sub(1)
            .and_then(|i| elapsed.get(i).copied())
    };
    Ok(json!({
        "success":elapsed.len(),
        "failures":failures,
        "p50":percentile(50),
        "p95":percentile(95),
        "max":elapsed.last(),
        "throughput":elapsed.len() as f64 / seconds,
        "db_bytes":fs::metadata(dir.join("thumbs.db")).context("无法统计缩略图库大小")?.len(),
    }))
}

fn generate(
    db: &ThumbsDb,
    library: &Path,
    edition: &Edition,
    size: u32,
    quality: u8,
    now: i64,
) -> Result<(), ErrorCode> {
    let source = EditionSource {
        volume_id: VolumeId(1),
        root_rel_path: String::new(),
        edition_rel_path: edition.location.rel_path.clone(),
        format: edition.format,
    };
    let location = source.resolve(library).map_err(|e| e.code())?;
    let page = read_page(&location, 0).map_err(|e| e.code())?;
    let rendered = render_cover(&page.bytes, size, quality).map_err(|e| e.code())?;
    let cover = NewCover {
        edition_id: edition.id,
        cover: Cover {
            rev: cover_rev(
                edition.fingerprint,
                edition.file.size_bytes,
                edition.file.mtime_ns,
                size,
                quality,
            ),
            bytes: rendered.bytes,
        },
        page_index: 0,
        width: i64::from(rendered.width),
        height: i64::from(rendered.height),
        created_at: now,
    };
    db.write(move |tx| thumbs::put(tx, &cover))
        .map_err(|e| e.code())
}
