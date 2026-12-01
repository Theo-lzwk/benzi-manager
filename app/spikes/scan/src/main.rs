mod fingerprint;
mod incremental;
mod monitor;
mod report;
mod walk;
mod win;

use anyhow::{bail, ensure, Context, Result};
use report::{Audit, Dataset, Generation, Report, WalkMetric};
use serde::Serialize;
use std::ffi::OsString;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use synthlib::{checked_output, generate};
use walk::{Counts, Directory, Variant, Walker, VARIANTS};

#[derive(Serialize)]
struct Stats {
    unit: &'static str,
    n: usize,
    runs: Option<Vec<f64>>,
    p50: Option<f64>,
    p95: Option<f64>,
    max: Option<f64>,
}

impl Stats {
    fn new(runs: Vec<f64>) -> Self {
        Self::summarize(runs, true)
    }

    fn compact(runs: Vec<f64>) -> Self {
        Self::summarize(runs, false)
    }

    fn summarize(runs: Vec<f64>, keep: bool) -> Self {
        let mut sorted = runs.clone();
        sorted.sort_unstable_by(f64::total_cmp);
        let n = sorted.len();
        let p50 = if n == 0 {
            None
        } else {
            Some((sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0)
        };
        let p95 = if n == 0 {
            None
        } else {
            Some(sorted[(n * 95).div_ceil(100) - 1])
        };
        let max = sorted.last().copied();
        Self {
            unit: "ms",
            n,
            runs: keep.then_some(runs),
            p50,
            p95,
            max,
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

struct Options {
    quick: bool,
    cold: bool,
    rounds: usize,
    books: [usize; 2],
    median: usize,
    seed: u64,
    cold_probe: Option<(usize, Option<PathBuf>)>,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Option<Self>> {
        let (mut quick, mut cold) = (false, false);
        let (mut rounds, mut books, mut large, mut cold_method, mut cold_root) =
            (None, None, None, None, None);
        let (mut median, mut seed) = (41, 42);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    println!("scan [--quick] [--rounds 5] [--books 2500] [--large-books 25000] [--pages-median 41] [--seed 42] [--cache hot|cold]\n\
                              scan --cache cold --cold-method W1|W2|W3-4|W3-8|W3-12|W4 [--cold-root <已生成的合成目录>]");
                    return Ok(None);
                }
                Some("--quick") => quick = true,
                Some("--rounds") => rounds = Some(number(args.next())?),
                Some("--books") => books = Some(number(args.next())?),
                Some("--large-books") => large = Some(number(args.next())?),
                Some("--pages-median") => median = number(args.next())?,
                Some("--seed") => seed = number(args.next())?,
                Some("--cache") => {
                    cold = match args.next().as_deref().and_then(|value| value.to_str()) {
                        Some("cold") => true,
                        Some("hot") => false,
                        _ => bail!("--cache 只接受 hot 或 cold"),
                    };
                }
                Some("--cold-method") => {
                    cold_method = Some(
                        match args.next().as_deref().and_then(|value| value.to_str()) {
                            Some("W1") => 0,
                            Some("W2") => 1,
                            Some("W3-4") => 2,
                            Some("W3-8") => 3,
                            Some("W3-12") => 4,
                            Some("W4") => 5,
                            _ => bail!("--cold-method 参数无效"),
                        },
                    );
                }
                Some("--cold-root") => {
                    cold_root = Some(PathBuf::from(args.next().context("--cold-root 缺少值")?))
                }
                _ => bail!("未知参数，请运行 --help"),
            }
        }
        let rounds = rounds.unwrap_or(if quick { 1 } else { 5 });
        let books = [
            books.unwrap_or(if quick { 50 } else { 2500 }),
            large.unwrap_or(if quick { 75 } else { 25000 }),
        ];
        ensure!(
            rounds > 0 && books.iter().all(|&count| count >= 5) && (1..=1600).contains(&median),
            "轮数必须大于 0，每档至少 5 本，页数中位数须在 1 到 1600 之间"
        );
        ensure!(
            cold_root.is_none() || cold_method.is_some(),
            "--cold-root 需要 --cold-method"
        );
        ensure!(
            cold_method.is_none() || (cold && !quick),
            "--cold-method 需要 --cache cold，且不能与 --quick 同用"
        );
        Ok(Some(Self {
            quick,
            cold,
            rounds,
            books,
            median,
            seed,
            cold_probe: cold_method.map(|index| (index, cold_root)),
        }))
    }
}

fn number<T: std::str::FromStr>(value: Option<OsString>) -> Result<T> {
    value
        .and_then(|value| value.into_string().ok())
        .and_then(|value| value.parse().ok())
        .context("数值参数无效或缺少值")
}

const TASK: &str = "T-P0-005";

fn environment(key: &str) -> Result<PathBuf> {
    let dir = std::env::var_os(key).with_context(|| format!("缺少 {key}"))?;
    ensure!(!dir.is_empty(), "{key} 不能为空");
    Ok(PathBuf::from(dir))
}

fn main() -> Result<()> {
    let Some(options) = Options::parse(std::env::args_os().skip(1))? else {
        return Ok(());
    };
    execute(options)
}

fn execute(options: Options) -> Result<()> {
    let library =
        fs::canonicalize(environment("BENZI_LIBRARY")?).context("无法解析 BENZI_LIBRARY")?;
    ensure!(library.is_dir(), "BENZI_LIBRARY 必须是目录");
    let data = checked_output(&environment("BENZI_DATA_DIR")?, &library)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    let out = checked_output(&data.join("bench").join(TASK), &library)?;
    fs::create_dir_all(&out)?;
    if let Some((index, root)) = &options.cold_probe {
        let label = if root.is_some() { "synthetic" } else { "real" };
        let root = match root {
            Some(root) => checked_output(root, &library)?,
            None => library,
        };
        ensure!(root.is_dir(), "冷缓存探测目标必须是现有目录");
        let walker = Walker::new(VARIANTS[*index])?;
        let initial_mtime = fs::metadata(&root)?.last_write_time();
        let start = Instant::now();
        let (_, counts) = walker.walk(&root)?;
        let result = WalkMetric::cold(VARIANTS[*index], counts, ms(start.elapsed()));
        let audit = audit(&root, initial_mtime, counts, &Walker::new(VARIANTS[1])?)?;
        report::write_cold(&out, &stamp, label, result, audit)?;
        println!("冷缓存探测完成，报告编号 {stamp}");
        return Ok(());
    }

    let work = checked_output(&out.join(format!("{stamp}-private")), &library)?;
    fs::create_dir(&work)?;
    let walkers = VARIANTS
        .iter()
        .copied()
        .map(Walker::new)
        .collect::<Result<Vec<_>>>()?;
    let real_initial_mtime = fs::metadata(&library)?.last_write_time();
    let quick_baseline = if options.quick {
        Some(walkers[1].walk(&library).context("真实库运行前审计失败")?)
    } else {
        None
    };
    let real_root = quick_baseline
        .as_ref()
        .map_or(library.as_path(), |(dirs, _)| {
            walk::quick_subtree(&library, dirs)
        });
    let real = benchmark("real", real_root, &work, &walkers, &options, None)?;
    let real_before = quick_baseline
        .as_ref()
        .map_or(real.counts, |(_, counts)| *counts);
    drop(quick_baseline);

    let synthetic = checked_output(&data.join("synthetic").join(&stamp), &library)?;
    fs::create_dir_all(synthetic.parent().context("合成目录缺少父目录")?)?;
    fs::create_dir(&synthetic)?;
    let mut datasets = vec![real];
    for (index, label) in ["synthetic-small", "synthetic-large"]
        .into_iter()
        .enumerate()
    {
        let root = synthetic.join(label);
        let generation = generate(
            &root,
            &library,
            options.books[index],
            options.median,
            options.seed,
        )
        .with_context(|| format!("{label} 生成失败"))?;
        let root = fs::canonicalize(root)?;
        datasets.push(benchmark(
            label,
            &root,
            &work,
            &walkers,
            &options,
            Some(Generation::from(generation)),
        )?);
    }
    let real_audit = audit(&library, real_initial_mtime, real_before, &walkers[1])?;
    let result = Report {
        task: TASK,
        quick: options.quick,
        rounds: options.rounds,
        seed: options.seed,
        pages_median: options.median,
        machine: win::machine()?,
        library_volume: win::volume(&library).context("无法识别真实库所在卷")?,
        data_volume: win::volume(&data).context("无法识别数据目录所在卷")?,
        real_audit,
        datasets,
    };
    report::write_full(&out, &stamp, &result)?;
    ensure!(result.real_audit.unchanged, "真实库运行前后审计数据不一致");
    ensure!(
        result.datasets.iter().all(Dataset::correctness_passed),
        "增量检测或指纹正确性检查失败，详见报告"
    );
    println!(
        "{}完成，报告编号 {stamp}",
        if options.quick {
            "试运行"
        } else {
            "正式运行"
        }
    );
    Ok(())
}

fn audit(root: &Path, before_mtime: u64, before: Counts, walker: &Walker) -> Result<Audit> {
    let (_, after) = walker.walk(root).context("运行后审计失败")?;
    let after_mtime = fs::metadata(root)?.last_write_time();
    Ok(Audit {
        before,
        after,
        before_root_mtime_ntfs_ticks: before_mtime,
        after_root_mtime_ntfs_ticks: after_mtime,
        unchanged: before == after && before_mtime == after_mtime,
    })
}

fn benchmark(
    label: &'static str,
    root: &Path,
    work: &Path,
    walkers: &[Walker],
    options: &Options,
    generation: Option<Generation>,
) -> Result<Dataset> {
    println!("开始 {label}（{} 轮）", options.rounds);
    let mut hot = vec![Vec::new(); VARIANTS.len()];
    let mut cold = Vec::new();
    let mut reference = None;
    let mut first_tree = None;
    let record_cold = label == "real" && options.cold && !options.quick;
    if record_cold {
        let (tree, counts, elapsed) = timed_walk(label, &walkers[0], root)?;
        first_tree = Some(tree);
        reference = Some(counts);
        cold.push(WalkMetric::cold(VARIANTS[0], counts, elapsed));
    } else if !options.quick {
        let (_, counts) = walkers[1].walk(root).context("热缓存预热失败")?;
        reference = Some(counts);
    }
    for round in 0..options.rounds {
        for offset in 0..VARIANTS.len() {
            let index = (offset + round) % VARIANTS.len();
            let (tree, counts, elapsed) = timed_walk(label, &walkers[index], root)?;
            walk::compare(*reference.get_or_insert(counts), counts)?;
            if first_tree.is_none() {
                first_tree = Some(tree);
            }
            hot[index].push(elapsed);
        }
    }
    let counts = reference.context("缺少遍历样本")?;
    let mut traversals: Vec<_> = VARIANTS
        .iter()
        .copied()
        .zip(hot)
        .map(|(variant, elapsed)| WalkMetric::hot(variant, counts, elapsed))
        .collect();
    let fastest = traversals
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            a.elapsed
                .p50
                .unwrap_or(f64::INFINITY)
                .total_cmp(&b.elapsed.p50.unwrap_or(f64::INFINITY))
        })
        .map(|(index, _)| index)
        .context("缺少最快遍历方法")?;
    traversals.extend(cold);
    let walker = &walkers[fastest];
    let tree = if fastest == 0 {
        first_tree.context("缺少第一次遍历的目录清单")?
    } else {
        drop(first_tree);
        let (tree, result) = walker.walk(root).context("最快方法复查失败")?;
        walk::compare(counts, result)?;
        tree
    };

    let classes = walk::classify(&tree);
    let baseline = incremental::Snapshot::capture(&tree).context("捕获目录快照失败")?;
    baseline
        .save(root, &work.join(format!("{label}-snapshot.bin")))
        .context("保存目录快照失败")?;
    let mut incremental = Vec::new();
    let mut fingerprint = Vec::new();
    let mut correctness = Vec::new();
    let mut notifications = Vec::new();
    for _ in 0..options.rounds {
        incremental.push(
            baseline
                .check(walker)
                .context("无变更增量检查失败")?
                .metrics,
        );
        fingerprint.push(fingerprint::measure(&tree)?);
    }
    if let Some(generated) = &generation {
        for round in 0..options.rounds {
            let staging = work.join(format!("{label}-changes-{round}"));
            fs::create_dir(&staging)?;
            let snapshot = incremental::Snapshot::capture(&tree)?;
            correctness.push(
                incremental::test_changes(
                    &tree,
                    &snapshot,
                    walker,
                    &staging,
                    generated.books,
                    options.seed.wrapping_add(round as u64),
                )
                .context("合成库变更验证失败")?,
            );
            notifications.push(
                monitor::measure(&tree, &work.join(format!("{label}-monitor-{round}")))
                    .context("合成库监控验证失败")?,
            );
        }
    }
    Ok(Dataset::new(
        label,
        counts,
        VARIANTS[fastest],
        generation,
        traversals,
        classes,
        incremental,
        fingerprint,
        correctness,
        notifications,
    ))
}

fn timed_walk(label: &str, walker: &Walker, root: &Path) -> Result<(Vec<Directory>, Counts, f64)> {
    let start = Instant::now();
    let (tree, counts) = walker
        .walk(root)
        .with_context(|| format!("{label} 遍历失败"))?;
    Ok((tree, counts, ms(start.elapsed())))
}

fn variant_label(variant: Variant) -> String {
    if variant.method == walk::Method::W3 {
        format!("W3-{}", variant.threads)
    } else {
        format!("{:?}", variant.method)
    }
}
