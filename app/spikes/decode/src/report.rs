use std::fmt::Write;

use serde::Serialize;
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

use crate::codecs::Encoding;
use crate::dataset::{Format, Inventory, Rejected, Sample};
use crate::measurements::{EncoderResult, Pipeline, Stats, Throughput};
use crate::storage::{StorageRound, StorageTiming};
use crate::Config;

#[derive(Serialize)]
pub(crate) struct Machine {
    cpu: String,
    logical_cpus: usize,
    memory_bytes: u64,
    os: String,
}

impl Machine {
    pub(crate) fn current() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::everything()),
        );
        Self {
            cpu: system
                .cpus()
                .first()
                .map(|cpu| cpu.brand().trim().to_owned())
                .unwrap_or_default(),
            logical_cpus: system.cpus().len(),
            memory_bytes: system.total_memory(),
            os: System::long_os_version().unwrap_or_else(|| std::env::consts::OS.to_owned()),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Dataset<'a> {
    pub(crate) source: &'static str,
    pub(crate) format_order: [Format; 3],
    pub(crate) before: Inventory,
    pub(crate) after: Inventory,
    pub(crate) samples: Vec<&'a Sample>,
    pub(crate) rejected: Rejected,
}

#[derive(Serialize)]
struct StorageSummary {
    write: Stats,
    read: Stats,
    allocated: Stats,
}

#[derive(Serialize)]
pub(crate) struct StorageReport {
    db: StorageSummary,
    fs: StorageSummary,
    runs: Vec<StorageRound>,
}

impl StorageReport {
    pub(crate) fn new(runs: Vec<StorageRound>) -> Self {
        let summary = |select: fn(&StorageRound) -> &StorageTiming| StorageSummary {
            write: Stats::from_values("ms", runs.iter().map(|run| select(run).write_ms))
                .expect("至少执行一轮存储"),
            read: Stats::from_values(
                "ms",
                runs.iter()
                    .flat_map(|run| select(run).read_ms.iter().copied()),
            )
            .expect("至少一次读取"),
            allocated: Stats::from_values(
                "bytes",
                runs.iter().map(|run| select(run).allocated_bytes as f64),
            )
            .expect("至少执行一轮存储"),
        };
        Self {
            db: summary(|run| &run.db),
            fs: summary(|run| &run.fs),
            runs,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Report<'a> {
    pub(crate) timestamp: &'a str,
    pub(crate) machine: Machine,
    pub(crate) cache: &'static str,
    pub(crate) config: &'a Config,
    pub(crate) dataset: Dataset<'a>,
    pub(crate) pipelines: Vec<Pipeline>,
    pub(crate) encoders: Vec<EncoderResult>,
    pub(crate) selected: [Option<&'static str>; 3],
    pub(crate) throughput: Vec<Throughput>,
    pub(crate) huge: Vec<Pipeline>,
    pub(crate) storage: StorageReport,
    pub(crate) preview_ids: Vec<usize>,
    pub(crate) elapsed_s: f64,
}

const HEADER: &str =
    "\n| 指标 | 单位 | 观测数 | 均值 | p50 | p95 | max |\n|---|---|---:|---:|---:|---:|---:|\n";

fn pipeline_table(text: &mut String, pipelines: &[Pipeline]) -> std::fmt::Result {
    text.push_str(HEADER);
    for pipeline in pipelines {
        let name = format!(
            "{} {} {}",
            pipeline.method,
            pipeline.format.label(),
            pipeline.encoding
        );
        if let Some(stats) = &pipeline.summary {
            for (label, stat) in [
                ("解码", &stats.decode),
                ("缩放", &stats.resize),
                ("编码", &stats.encode),
                ("总耗时", &stats.total),
                ("体积", &stats.encoded_size),
            ] {
                stat.row(&format!("{name} {label}"), text);
            }
        }
    }
    for pipeline in pipelines.iter().filter(|pipeline| pipeline.failures > 0) {
        writeln!(
            text,
            "\n{} {} 失败 {} 次。",
            pipeline.method,
            pipeline.format.label(),
            pipeline.failures
        )?;
    }
    Ok(())
}

impl Report<'_> {
    pub(crate) fn markdown(&self) -> String {
        let mut text = String::new();
        self.write_markdown(&mut text).expect("String 写入不会失败");
        text
    }

    fn write_markdown(&self, text: &mut String) -> std::fmt::Result {
        let mode = if self.config.quick {
            "试运行，仅供参考"
        } else {
            "基准运行"
        };
        writeln!(text, "# T-P0-004 性能验证 B\n\n{mode}，热缓存。")?;
        writeln!(
            text,
            "\n{}，{} 逻辑核，{:.2} GiB RAM，{}。",
            self.machine.cpu,
            self.machine.logical_cpus,
            self.machine.memory_bytes as f64 / 1024f64.powi(3),
            self.machine.os,
        )?;
        let large = self
            .dataset
            .samples
            .iter()
            .filter(|sample| sample.is_large())
            .count();
        writeln!(
            text,
            "\n资料库前后均为 {} 个文件、{} 字节。抽样 {} 张，其中 {} 张 >16 MP。种子 {}，{} 轮，全程 {:.2} 秒。",
            self.dataset.before.files, self.dataset.before.bytes,
            self.dataset.samples.len(), large, self.config.seed, self.config.rounds, self.elapsed_s,
        )?;
        writeln!(text, "\n| 格式 | 资料库 | 样本 |\n|---|---:|---:|")?;
        for format in Format::ALL {
            let count = self
                .dataset
                .samples
                .iter()
                .filter(|sample| sample.format == format)
                .count();
            writeln!(
                text,
                "| {} | {} | {count} |",
                format.label(),
                self.dataset.before.format_counts[format.index()]
            )?;
        }
        writeln!(
            text,
            "\n跳过无法读取或解码的候选共 {} 张。p50 与 p95 采用最近秩。",
            self.dataset.rejected.count()
        )?;

        writeln!(text, "\n## 400 px 缩略图分段计时")?;
        pipeline_table(text, &self.pipelines)?;
        writeln!(
            text,
            "\n## WebP 编码对比\n\n每对编码器使用同一份 M2 缩放后的 RGBA 像素。"
        )?;
        text.push_str(HEADER);
        for result in &self.encoders {
            result
                .encode
                .row(&format!("{} 编码", result.encoding), text);
            result.size.row(&format!("{} 体积", result.encoding), text);
        }
        for result in self.encoders.iter().filter(|result| result.failures > 0) {
            writeln!(text, "\n{} 失败 {} 次。", result.encoding, result.failures)?;
        }
        writeln!(text, "\n## 线程吞吐量")?;
        text.push_str(HEADER);
        for result in &self.throughput {
            result
                .summary
                .row(&format!("{} 线程 {}", result.threads, result.mode), text);
        }
        writeln!(text, "\n## >16 MP 图片缩放至长边最多 2560 px")?;
        pipeline_table(text, &self.huge)?;

        writeln!(
            text,
            "\n## 缩略图存储\n\n每方案每轮写入 {} 张，随机读 {} 张。DB 使用 WAL，每 1000 张一个事务，写入计时包含最终 checkpoint。FS 写入计时至文件关闭。簇占用统计文件数据流。",
            self.config.storage_items, self.config.random_reads,
        )?;
        text.push_str(HEADER);
        for (name, summary) in [("DB", &self.storage.db), ("FS", &self.storage.fs)] {
            summary.write.row(&format!("{name} 全部写入"), text);
            summary.read.row(&format!("{name} 随机读取"), text);
            summary.allocated.row(&format!("{name} 簇占用"), text);
        }
        writeln!(
            text,
            "\n## 质量抽查\n\nM2 样本数 {}，M3 样本数 {}。",
            self.preview_ids.len(),
            if cfg!(feature = "native-codecs") {
                self.preview_ids.len()
            } else {
                0
            }
        )?;
        writeln!(text, "\n## 组合与外推")?;
        for format in Format::ALL {
            if let Some(method) = self.selected[format.index()] {
                writeln!(
                    text,
                    "\n- {} 使用 {} + {}。",
                    format.label(),
                    method,
                    Encoding::THUMB.name()
                )?;
            }
        }
        let serial = &self.throughput[0];
        let best = self
            .throughput
            .iter()
            .filter(|result| result.mode == "端到端")
            .max_by(|left, right| left.summary.p50.total_cmp(&right.summary.p50))
            .expect("固定测量端到端吞吐");
        writeln!(
            text,
            "- 单线程 CPU p50 等效 {:.2} ms/张。端到端 p50 最高为 {} 线程，{:.2} 张/秒，按该吞吐推算 25,000 张为 {:.2} 分钟。",
            1000.0 / serial.summary.p50, best.threads, best.summary.p50,
            25_000.0 / best.summary.p50 / 60.0,
        )?;
        writeln!(
            text,
            "- 按簇占用 p50 线性估算 25,000 张，DB {:.3} GB，FS {:.3} GB。",
            self.storage.db.allocated.p50 * 25_000.0 / self.config.storage_items as f64 / 1.0e9,
            self.storage.fs.allocated.p50 * 25_000.0 / self.config.storage_items as f64 / 1.0e9,
        )
    }
}
