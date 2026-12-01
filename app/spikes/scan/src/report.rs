use crate::fingerprint;
use crate::incremental::{Correctness, Metrics};
use crate::monitor;
use crate::walk::{Classes, Counts, Method, Variant};
use crate::win::{Machine, Volume};
use crate::{variant_label, Stats, TASK};
use anyhow::Result;
use serde::Serialize;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

#[derive(Serialize)]
pub struct WalkMetric {
    method: Method,
    threads: usize,
    cache: &'static str,
    counts: Counts,
    pub elapsed: Stats,
}

impl WalkMetric {
    /// 构造热缓存遍历指标。
    pub fn hot(variant: Variant, counts: Counts, elapsed: Vec<f64>) -> Self {
        Self::new(variant, counts, "hot", elapsed)
    }

    /// 构造冷缓存单次探测指标。
    pub fn cold(variant: Variant, counts: Counts, elapsed: f64) -> Self {
        Self::new(variant, counts, "cold", vec![elapsed])
    }

    fn new(variant: Variant, counts: Counts, cache: &'static str, elapsed: Vec<f64>) -> Self {
        Self {
            method: variant.method,
            threads: variant.threads,
            cache,
            counts,
            elapsed: Stats::new(elapsed),
        }
    }

    fn label(&self) -> String {
        variant_label(Variant {
            method: self.method,
            threads: self.threads,
        })
    }
}

#[derive(Serialize)]
pub struct Generation {
    pub books: usize,
    pages: usize,
    files: usize,
    bytes: u64,
    elapsed_ms: f64,
}

impl From<synthlib::Generated> for Generation {
    fn from(data: synthlib::Generated) -> Self {
        Self {
            books: data.books,
            pages: data.pages,
            files: data.files,
            bytes: data.bytes,
            elapsed_ms: data.elapsed_ms,
        }
    }
}

#[derive(Serialize)]
pub struct Dataset {
    id: &'static str,
    pub counts: Counts,
    fastest_hot_method: String,
    generation: Option<Generation>,
    traversals: Vec<WalkMetric>,
    classes: Classes,
    incremental_unchanged_ms: Stats,
    incremental_unchanged_runs: Vec<Metrics>,
    fingerprint_total_ms: Stats,
    fingerprint_runs: Vec<fingerprint::Run>,
    incremental_changed_ms: Stats,
    correctness: Vec<Correctness>,
    notification_latency_ms: Stats,
    notification_runs: Vec<monitor::Run>,
}

impl Dataset {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &'static str,
        counts: Counts,
        fastest: Variant,
        generation: Option<Generation>,
        traversals: Vec<WalkMetric>,
        classes: Classes,
        incremental_unchanged_runs: Vec<Metrics>,
        fingerprint_runs: Vec<fingerprint::Run>,

        correctness: Vec<Correctness>,
        notification_runs: Vec<monitor::Run>,
    ) -> Self {
        let incremental_unchanged_ms = Stats::new(
            incremental_unchanged_runs
                .iter()
                .map(Metrics::elapsed_ms)
                .collect(),
        );
        let incremental_changed_ms = Stats::new(
            correctness
                .iter()
                .map(|run| run.incremental.elapsed_ms())
                .collect(),
        );
        let fingerprint_total_ms =
            Stats::new(fingerprint_runs.iter().map(|run| run.total_ms).collect());
        let notification_latency_ms = Stats::new(
            notification_runs
                .iter()
                .filter_map(|run| run.first_event_minus_copy_completion_ms)
                .collect(),
        );
        Self {
            id,
            counts,
            fastest_hot_method: variant_label(fastest),
            generation,
            traversals,
            classes,
            incremental_unchanged_ms,
            incremental_unchanged_runs,
            fingerprint_total_ms,
            fingerprint_runs,
            incremental_changed_ms,
            correctness,
            notification_latency_ms,
            notification_runs,
        }
    }

    /// 验证目录变更、内容修改与指纹稳定性的预期结果。
    pub fn correctness_passed(&self) -> bool {
        self.incremental_unchanged_runs
            .iter()
            .all(Metrics::is_unchanged)
            && self.correctness.iter().all(|run| {
                run.additions_detected == run.changes_per_operation
                    && run.deletions_detected == run.changes_per_operation
                    && run.renames_detected == run.changes_per_operation
                    && run.content_edit_changed_fingerprint
                    && run.content_edit_detected != run.content_edit_kept_directory_mtime
                    && run.renamed_fingerprint_unchanged
                    && run.moved_fingerprint_unchanged
            })
    }
}

#[derive(Serialize)]
pub struct Audit {
    pub before: Counts,
    pub after: Counts,
    pub before_root_mtime_ntfs_ticks: u64,
    pub after_root_mtime_ntfs_ticks: u64,
    pub unchanged: bool,
}

#[derive(Serialize)]
pub struct Report {
    pub task: &'static str,
    pub quick: bool,
    pub rounds: usize,
    pub seed: u64,
    pub pages_median: usize,
    pub machine: Machine,
    pub library_volume: Volume,
    pub data_volume: Volume,
    pub real_audit: Audit,
    pub datasets: Vec<Dataset>,
}

/// 写入完整基准的 JSON 数据和 Markdown 汇总。
pub fn write_full(out: &Path, stamp: &str, report: &Report) -> Result<()> {
    let mut json = create(out, stamp, "json")?;
    serde_json::to_writer_pretty(&mut json, report)?;
    writeln!(json)?;
    json.flush()?;

    let mut md = create(out, stamp, "md")?;
    writeln!(md, "# T-P0-005 扫描基准\n")?;
    if report.quick {
        writeln!(
            md,
            "试运行，仅供参考。真实库的计时范围为固定小子树，运行前后审计使用完整真实库。\n"
        )?;
    }
    writeln!(
        md,
        "轮数 {}，随机种子 {}，页数中位数参数 {}。\n",
        report.rounds, report.seed, report.pages_median
    )?;
    writeln!(md, "## 遍历\n\n| 数据集 | 方法 | 线程 | 缓存 | 轮数 | 文件 | 目录 | 字节 | p50 ms | p95 ms | 最大 ms |\n|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        for metric in &dataset.traversals {
            walk_row(&mut md, dataset.id, metric)?;
        }
    }
    writeln!(md, "\n未列出的冷缓存组合没有测量。每轮按循环次序轮换热缓存方法。目录计数不含扫描根，重解析点不计入。\n")?;

    writeln!(md, "## 目录分类\n\n| 数据集 | 最快热缓存方法 | 分类 | 数量 | 中位页数 | p90 页数 | 最大页数 |\n|---|---|---|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        for (class, pages) in dataset.classes.rows() {
            writeln!(
                md,
                "| {} | {} | {} | {} | {:.1} | {} | {} |",
                dataset.id,
                dataset.fastest_hot_method,
                class,
                pages.count,
                pages.median_pages,
                pages.p90_pages,
                pages.max_pages
            )?;
        }
    }
    writeln!(
        md,
        "\n分类含扫描根。多卷统计包含后代图像页数，分类目录和其他目录的页数记为 0。\n"
    )?;

    writeln!(md, "## 生成\n\n| 数据集 | 本数 | 页数 | 文件数 | 逻辑字节 | 生成 ms |\n|---|---:|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        if let Some(generation) = &dataset.generation {
            writeln!(
                md,
                "| {} | {} | {} | {} | {} | {:.3} |",
                dataset.id,
                generation.books,
                generation.pages,
                generation.files,
                generation.bytes,
                generation.elapsed_ms
            )?;
        }
    }

    writeln!(md, "\n## 增量检查、指纹与监控延迟\n\n| 数据集 | 指标 | 轮数 | p50 ms | p95 ms | 最大 ms |\n|---|---|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        for (label, stats) in [
            ("无变化增量", &dataset.incremental_unchanged_ms),
            ("有变化增量", &dataset.incremental_changed_ms),
            ("全部局部指纹", &dataset.fingerprint_total_ms),
            ("首次监控事件 − 复制完成", &dataset.notification_latency_ms),
        ] {
            if stats.n == 0 && dataset.generation.is_none() {
                continue;
            }
            writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} |",
                dataset.id,
                label,
                stats.n,
                number(stats.p50),
                number(stats.p95),
                number(stats.max)
            )?;
        }
    }
    writeln!(md, "\n| 数据集 | 指纹轮次 | 图片目录 | 压缩包 | 读取字节 | 单本 p95 ms |\n|---|---:|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        for (index, run) in dataset.fingerprint_runs.iter().enumerate() {
            writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} |",
                dataset.id,
                index + 1,
                run.image_directories,
                run.archives,
                run.bytes_read,
                number(run.per_book_ms.p95)
            )?;
        }
    }

    writeln!(md, "\n| 数据集 | 变更轮次 | 每类预计 | 新增 | 删除 | 改名 | 增量 ms | 内容修改检出 | 目录时间不变 | 指纹检出内容变化 | 同时间盲区重现 | 改名指纹一致 | 移动指纹一致 |\n|---|---:|---:|---:|---:|---:|---:|---|---|---|---|---|---|")?;
    for dataset in &report.datasets {
        for (index, run) in dataset.correctness.iter().enumerate() {
            writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {:.3} | {} | {} | {} | {} | {} | {} |",
                dataset.id,
                index + 1,
                run.changes_per_operation,
                run.additions_detected,
                run.deletions_detected,
                run.renames_detected,
                run.incremental.elapsed_ms(),
                run.content_edit_detected,
                run.content_edit_kept_directory_mtime,
                run.content_edit_changed_fingerprint,
                run.same_mtime_content_edit_missed,
                run.renamed_fingerprint_unchanged,
                run.moved_fingerprint_unchanged
            )?;
        }
    }
    writeln!(md, "\n| 数据集 | 监控轮次 | 模板页数 | 首次事件 − 复制完成 ms | 观测本数 | 丢失本数 | 监控错误 |\n|---|---:|---:|---:|---:|---:|---:|")?;
    for dataset in &report.datasets {
        for (index, run) in dataset.notification_runs.iter().enumerate() {
            writeln!(
                md,
                "| {} | {} | {} | {} | {} / {} | {} | {} |",
                dataset.id,
                index + 1,
                run.template_pages,
                number(run.first_event_minus_copy_completion_ms),
                run.burst_observed,
                run.burst_books,
                run.burst_missing,
                run.watcher_errors
            )?;
        }
    }
    writeln!(
        md,
        "\n负延迟表示首次书目录通知在整本复制完成之前到达。连续创建结束后最多等待 5 秒。\n"
    )?;
    writeln!(md, "## 卷信息\n\n| 用途 | 序列号 | 卷 GUID 路径 | 文件系统 | 寻道惩罚 | 总线 |\n|---|---:|---|---|---|---|")?;
    volume_row(&mut md, "真实库", &report.library_volume)?;
    volume_row(&mut md, "数据目录", &report.data_volume)?;
    write_audit(&mut md, &report.real_audit)?;
    md.flush()?;
    Ok(())
}

#[derive(Serialize)]
struct ColdReport<'a> {
    task: &'static str,
    dataset: &'static str,
    machine: Machine,
    traversal: &'a WalkMetric,
    read_only_audit: &'a Audit,
}

/// 写入单次冷缓存探测的两种报告。
pub fn write_cold(
    out: &Path,
    stamp: &str,
    label: &'static str,
    metric: WalkMetric,
    audit: Audit,
) -> Result<()> {
    let mut json = create(out, stamp, "json")?;
    serde_json::to_writer_pretty(
        &mut json,
        &ColdReport {
            task: TASK,
            dataset: label,
            machine: crate::win::machine()?,
            traversal: &metric,
            read_only_audit: &audit,
        },
    )?;
    writeln!(json)?;
    json.flush()?;
    let mut md = create(out, stamp, "md")?;
    writeln!(md, "# T-P0-005 冷缓存单次探测\n\n| 数据集 | 方法 | 线程 | 缓存 | 轮数 | 文件 | 目录 | 字节 | p50 ms | p95 ms | 最大 ms |\n|---|---|---:|---|---:|---:|---:|---:|---:|---:|---:|")?;
    walk_row(&mut md, label, &metric)?;
    write_audit(&mut md, &audit)?;
    md.flush()?;
    anyhow::ensure!(audit.unchanged, "冷缓存探测前后审计数据不一致");
    Ok(())
}

fn create(out: &Path, stamp: &str, extension: &str) -> Result<BufWriter<File>> {
    Ok(BufWriter::new(File::create_new(
        out.join(format!("{stamp}.{extension}")),
    )?))
}

fn walk_row(md: &mut impl Write, dataset: &str, metric: &WalkMetric) -> Result<()> {
    let counts = metric.counts;
    writeln!(
        md,
        "| {dataset} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
        metric.label(),
        metric.threads,
        metric.cache,
        metric.elapsed.n,
        counts.files,
        counts.directories,
        counts.bytes,
        number(metric.elapsed.p50),
        number(metric.elapsed.p95),
        number(metric.elapsed.max)
    )?;
    Ok(())
}

fn volume_row(md: &mut impl Write, label: &str, volume: &Volume) -> Result<()> {
    writeln!(
        md,
        "| {label} | {:08X} |`{}` | {} | {} | {} |",
        volume.serial,
        volume.volume_guid_path,
        volume.file_system,
        volume
            .incurs_seek_penalty
            .map_or("未知", |value| if value { "是" } else { "否" }),
        volume.bus_type.as_deref().unwrap_or("未知")
    )?;
    Ok(())
}

fn write_audit(md: &mut impl Write, audit: &Audit) -> Result<()> {
    writeln!(md, "\n## 只读审计\n\n| 阶段 | 文件 | 目录 | 字节 | 根目录修改时间（NTFS ticks） |\n|---|---:|---:|---:|---:|")?;
    for (label, counts, time) in [
        ("运行前", audit.before, audit.before_root_mtime_ntfs_ticks),
        ("运行后", audit.after, audit.after_root_mtime_ntfs_ticks),
    ] {
        writeln!(
            md,
            "| {label} | {} | {} | {} | {time} |",
            counts.files, counts.directories, counts.bytes
        )?;
    }
    writeln!(md, "\n一致：{}。", audit.unchanged)?;
    Ok(())
}

fn number(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |value| format!("{value:.3}"))
}
