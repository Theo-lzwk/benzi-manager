#![forbid(unsafe_code)]

mod codecs;
mod dataset;
mod measurements;
mod report;
mod storage;

use std::env;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;

use crate::codecs::{Encoding, Method, THUMB_EDGE};
use crate::dataset::{Format, Input, Sample};
use crate::measurements::{selected_method, SelectedMethods};
use crate::report::{Dataset, Machine, Report, StorageReport};

const TASK: &str = "T-P0-004";
const PREVIEW: &str = "preview";
const HELP: &str = "+用法：benzi-decode-bench [--quick] [--rounds N] [--samples N] [--seed N]
                        [--min-large N] [--storage-items N] [--random-reads N]

正式默认值：5 轮、1000 张（至少 30 张 >16 MP）、25000 份存储、2000 次随机读取。
--quick 默认值：1 轮、16 张（至少 2 张 >16 MP）、1100 份存储、100 次随机读取。
默认种子：4004。各数字参数可覆盖对应模式的默认值。
读取 BENZI_LIBRARY，向 BENZI_DATA_DIR/bench/T-P0-004 写入结果。";

#[derive(Serialize)]
struct Config {
    quick: bool,
    rounds: usize,
    samples: usize,
    seed: u64,
    min_large: usize,
    storage_items: usize,
    random_reads: usize,
}

impl Config {
    fn parse(args: &[String]) -> Result<Self> {
        let quick = args.iter().any(|arg| arg == "--quick");
        let mut config = if quick {
            Self {
                quick,
                rounds: 1,
                samples: 16,
                seed: 4004,
                min_large: 2,
                storage_items: 1100,
                random_reads: 100,
            }
        } else {
            Self {
                quick,
                rounds: 5,
                samples: 1000,
                seed: 4004,
                min_large: 30,
                storage_items: 25_000,
                random_reads: 2000,
            }
        };
        let mut args = args.iter();
        while let Some(option) = args.next() {
            if option == "--quick" {
                continue;
            }
            let number = args.next().with_context(|| format!("{option} 需要数值"))?;
            if option == "--seed" {
                config.seed = number.parse().context("种子必须是非负整数")?;
                continue;
            }
            let parameter = match option.as_str() {
                "--rounds" => &mut config.rounds,
                "--samples" => &mut config.samples,
                "--min-large" => &mut config.min_large,
                "--storage-items" => &mut config.storage_items,
                "--random-reads" => &mut config.random_reads,
                _ => bail!("未知选项 {option}"),
            };
            *parameter = number
                .parse()
                .with_context(|| format!("{option} 必须是非负整数"))?;
        }
        ensure!(
            config.rounds > 0 && config.samples > 0,
            "轮数和样本数须大于零"
        );
        ensure!(config.min_large <= config.samples, "大图下限不能超过样本数");
        ensure!(
            config.random_reads > 0 && config.random_reads <= config.storage_items,
            "随机读取数须在 1 到存储条目数之间"
        );
        Ok(config)
    }
}

fn env_directory(key: &str) -> Result<PathBuf> {
    let path = env::var_os(key)
        .filter(|path| !path.is_empty())
        .with_context(|| format!("需要设置 {key}"))?;
    let path = fs::canonicalize(path).with_context(|| format!("{key} 必须指向存在的目录"))?;
    ensure!(path.is_dir(), "{key} 必须指向目录");
    Ok(path)
}

fn checked_output(library: &Path, data: &Path) -> Result<PathBuf> {
    ensure!(
        !data.starts_with(library) && !library.starts_with(data),
        "资料库与数据目录必须互不包含"
    );
    let mut current = data.to_owned();
    for part in ["bench", TASK] {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => ensure!(
                metadata.is_dir() && !dataset::is_link(&metadata),
                "输出路径须为普通目录"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&current)?,
            Err(error) => return Err(error.into()),
        }
        let canonical = fs::canonicalize(&current)?;
        ensure!(
            canonical.starts_with(data) && !canonical.starts_with(library),
            "输出路径须在数据目录以内"
        );
    }
    Ok(current)
}

fn make_thumbs(inputs: &[Input], selected: &SelectedMethods) -> Result<Vec<Vec<u8>>> {
    inputs
        .iter()
        .map(|input| {
            let method = selected_method(selected, input.sample.format);
            make_thumb(method, input)
        })
        .collect()
}

fn make_thumb(method: Method, input: &Input) -> Result<Vec<u8>> {
    let pixels = codecs::thumbnail_pixels(method, &input.sample, &input.bytes, THUMB_EDGE)
        .with_context(|| format!("无法生成样本 {} 的 {} 像素", input.sample.id, method.name()))?;
    codecs::encode(Encoding::THUMB, &pixels)
}

fn previews(directory: &Path, inputs: &[Input], pairs: usize) -> Result<Vec<usize>> {
    fs::create_dir(directory)?;
    let mut ids = Vec::new();
    for input in inputs
        .iter()
        .filter(|input| input.sample.format == Format::Jpeg)
    {
        let id = input.sample.id;
        #[cfg(feature = "native-codecs")]
        {
            let Ok(turbo) = make_thumb(Method::M3, input) else {
                continue;
            };
            fs::write(directory.join(format!("{id:04}-M3.webp")), turbo)?;
        }
        fs::write(
            directory.join(format!("{id:04}-M2.webp")),
            make_thumb(Method::M2, input)?,
        )?;
        ids.push(id);
        if ids.len() == pairs {
            break;
        }
    }
    Ok(ids)
}

fn publish(output: &Path, staged: &Path, storage: &Path, timestamp: &str) -> Result<()> {
    let names = [storage::DB_NAME, storage::FS_NAME, PREVIEW];
    let archive = output.join(format!("previous-{timestamp}"));
    let mut existing = Vec::new();
    for name in names {
        let path = output.join(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                ensure!(!dataset::is_link(&metadata), "输出目录含有链接");
                existing.push((name, path));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    if !existing.is_empty() {
        fs::create_dir(&archive)?;
        for (name, path) in existing {
            fs::rename(path, archive.join(name))?;
        }
    }
    for name in [storage::DB_NAME, storage::FS_NAME] {
        fs::rename(storage.join(name), output.join(name))?;
    }
    for name in [
        PREVIEW.to_owned(),
        format!("{timestamp}.json"),
        format!("{timestamp}.md"),
    ] {
        fs::rename(staged.join(&name), output.join(&name))?;
    }
    Ok(())
}

fn run(config: Config) -> Result<()> {
    let started = Instant::now();
    let library = env_directory("BENZI_LIBRARY")?;
    let data = env_directory("BENZI_DATA_DIR")?;
    let output = checked_output(&library, &data)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .to_string();
    let staging = tempfile::Builder::new()
        .prefix(".run-")
        .tempdir_in(&output)?;
    let staging = staging.path();
    println!("枚举资料库并按固定种子抽样");
    let (before, candidates) = dataset::inventory(&library, true)?;
    let (inputs, rejected) = dataset::select(
        candidates,
        config.samples,
        config.min_large,
        config.seed,
        config.quick,
    )?;
    let samples: Vec<&Sample> = inputs.iter().map(|input| &input.sample).collect();
    println!(
        "阶段计时与 WebP 对比，{} 张 × {} 轮",
        samples.len(),
        config.rounds
    );
    let (pipelines, selected) = measurements::methods(&inputs, config.rounds)?;
    let encoders = measurements::encoders(&inputs, config.rounds)?;
    println!("线程吞吐与大图缩放");
    let throughput = measurements::throughput(&inputs, config.rounds, &selected)?;
    let huge = measurements::huge(&inputs, config.rounds, &selected);
    let thumbs = make_thumbs(&inputs, &selected)?;
    let preview_ids = previews(
        &staging.join(PREVIEW),
        &inputs,
        if config.quick { 2 } else { 10 },
    )?;
    let mut storage_runs = Vec::with_capacity(config.rounds);
    let last_storage = staging.join("storage");
    for round in 0..config.rounds {
        println!("存储测试第 {}/{} 轮", round + 1, config.rounds);
        let work = tempfile::Builder::new()
            .prefix("storage-")
            .tempdir_in(staging)?;
        storage_runs.push(storage::run_round(
            work.path(),
            &thumbs,
            config.storage_items,
            config.random_reads,
            config.seed,
            round,
        )?);
        if round + 1 == config.rounds {
            fs::rename(work.path(), &last_storage)?;
        }
    }
    let (after, _) = dataset::inventory(&library, false)?;
    ensure!(before == after, "资料库前后清点结果发生变化");

    let report = Report {
        timestamp: &timestamp,
        machine: Machine::current(),
        cache: "warm",
        config: &config,
        dataset: Dataset {
            source: "library",
            format_order: Format::ALL,
            before,
            after,
            samples,
            rejected,
        },
        pipelines,
        encoders,
        selected: selected.map(|method| method.map(Method::name)),
        throughput,
        huge,
        storage: StorageReport::new(storage_runs),
        preview_ids,
        elapsed_s: started.elapsed().as_secs_f64(),
    };
    let mut json = BufWriter::new(fs::File::create(staging.join(format!("{timestamp}.json")))?);
    serde_json::to_writer(&mut json, &report)?;
    json.write_all(b"\n")?;
    json.flush()?;
    drop(json);
    fs::write(staging.join(format!("{timestamp}.md")), report.markdown())?;
    publish(&output, staging, &last_storage, &timestamp)?;
    println!("结果 {timestamp} 已生成，资料库文件数和总字节数核对一致");
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h"))
    {
        println!("{HELP}");
        return Ok(());
    }
    run(Config::parse(&args)?)
}
