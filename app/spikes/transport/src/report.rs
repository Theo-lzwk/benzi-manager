use crate::{dataset::Snapshot, options::Options, transport::Service};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{collections::BTreeMap, fmt::Write as _, fs::OpenOptions, io::Write, path::Path};
use sysinfo::{CpuRefreshKind, System};

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Arm {
    pub round: usize,
    pub scenario: &'static str,
    pub transport: &'static str,
    pub limit: usize,
}

pub(crate) fn schedule(rounds: usize) -> Vec<Arm> {
    let mut arms = Vec::new();
    for round in 1..=rounds {
        for (scenario, limit) in [
            ("S1", 0),
            ("S1", 6),
            ("S2", 1),
            ("S3", 3),
            ("S4", 1),
            ("S5", 0),
            ("S6", 0),
        ] {
            for transport in ["H", "P"] {
                arms.push(Arm {
                    round,
                    scenario,
                    transport,
                    limit,
                });
            }
        }
    }
    arms
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Timing {
    id: usize,
    ms: f64,
    hit: Option<bool>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Measurements {
    #[serde(default)]
    timings: Vec<Timing>,
    total_ms: Option<f64>,
    first_ms: Option<f64>,
    removed_epoch_ms: Option<f64>,
    removal_delay_ms: Option<f64>,
    #[serde(skip_deserializing)]
    pub renderer_peak_bytes: Option<u64>,
    #[serde(skip_deserializing)]
    reads_after_removal: Option<usize>,
}

impl Measurements {
    pub(crate) fn validate(&self, arm: Arm, svc: &Service, opts: &Options) -> Result<()> {
        let expected: &[usize] = match arm.scenario {
            "S1" => &svc.data.covers,
            "S2" | "S3" => &svc.data.pages[..opts.turns],
            "S4" => &svc.data.large,
            _ => &[],
        };
        let mut ids: Vec<_> = self.timings.iter().map(|s| s.id).collect();
        if arm.scenario == "S1" {
            ids.sort_unstable();
        }
        ensure!(
            ids == expected && self.timings.iter().all(|s| s.ms.is_finite() && s.ms >= 0.0),
            "单张计时缺失或样本不符"
        );
        let valid_ms = |n: Option<f64>| n.is_some_and(|v| v.is_finite() && v >= 0.0);
        let complete = match arm.scenario {
            "S1" => valid_ms(self.total_ms),
            "S3" => self.timings.iter().all(|t| t.hit.is_some()),
            "S4" => self.renderer_peak_bytes.is_some_and(|n| n > 0),
            "S5" => valid_ms(self.removed_epoch_ms) && valid_ms(self.removal_delay_ms),
            "S6" => valid_ms(self.first_ms) && valid_ms(self.total_ms),
            _ => true,
        };
        ensure!(complete, "场景缺少必需指标");
        Ok(())
    }
}

#[derive(Serialize)]
pub(crate) struct Run {
    #[serde(flatten)]
    pub arm: Arm,
    pub raw: Measurements,
    pub metrics: BTreeMap<String, Stats>,
}

#[derive(Serialize)]
pub(crate) struct Stats {
    count: usize,
    p50: Option<f64>,
    p95: Option<f64>,
    max: Option<f64>,
    unit: &'static str,
}

fn stats(values: &mut [f64], unit: &'static str) -> Stats {
    values.sort_by(f64::total_cmp);
    let at =
        |p| (!values.is_empty()).then(|| values[(values.len() * p as usize).div_ceil(100) - 1]);
    Stats {
        count: values.len(),
        p50: at(50),
        p95: at(95),
        max: values.last().copied(),
        unit,
    }
}

type Series = BTreeMap<String, (&'static str, Vec<f64>)>;

fn series(run: &Run, svc: &Service) -> Result<Series> {
    let raw = &run.raw;
    let mut out = Series::new();
    let mut add = |metric: &str, unit, value: f64| {
        out.entry(metric.to_owned())
            .or_insert_with(|| (unit, Vec::new()))
            .1
            .push(value);
    };
    match run.arm.scenario {
        "S1" | "S2" | "S4" => {
            for t in &raw.timings {
                let sample = svc
                    .data
                    .samples
                    .get(t.id)
                    .ok_or_else(|| anyhow::anyhow!("样本 ID 无效"))?;
                add("decode", "ms", t.ms);
                if run.arm.scenario == "S2" {
                    add(&format!("decode.{}", sample.format), "ms", t.ms);
                }
            }
        }
        "S3" => {
            let hits = raw.timings.iter().filter(|t| t.hit == Some(true)).count();
            add("hit", "%", 100.0 * hits as f64 / raw.timings.len() as f64);
            for t in raw.timings.iter().filter(|t| t.hit == Some(false)) {
                add("miss.wait", "ms", t.ms);
            }
            out.entry("miss.wait".into()).or_insert(("ms", Vec::new()));
        }
        _ => {}
    }
    for (key, unit, value) in [
        ("total", "ms", raw.total_ms),
        ("first", "ms", raw.first_ms),
        ("remove.delay", "ms", raw.removal_delay_ms),
        (
            "reads.after",
            "images",
            raw.reads_after_removal.map(|n| n as f64),
        ),
        (
            "renderer.peak",
            "MiB",
            raw.renderer_peak_bytes.map(|n| n as f64 / 1048576.0),
        ),
    ] {
        if let Some(v) = value {
            out.insert(key.into(), (unit, vec![v]));
        }
    }
    ensure!(
        out.values()
            .all(|(_, vs)| vs.iter().all(|v| v.is_finite() && *v >= 0.0)),
        "指标值无效"
    );
    Ok(out)
}

fn render(
    opts: &Options,
    svc: &Service,
    after: Snapshot,
    runs: &mut [Run],
    failure: Option<&str>,
) -> Result<(String, serde_json::Value)> {
    if failure.is_none() {
        ensure!(runs.len() == opts.rounds * 14, "场景不完整");
        ensure!(after == svc.data.before, "资料库前后快照不同");
    }
    let mut pooled: BTreeMap<String, Series> = BTreeMap::new();
    for (i, run) in runs.iter_mut().enumerate() {
        if let Some(removed) = run.raw.removed_epoch_ms {
            let counts = svc.reads[i].as_ref().unwrap().lock().unwrap();
            run.raw.reads_after_removal =
                Some(counts.finished.iter().filter(|&&t| t >= removed).count());
        }
        let group = format!(
            "{} / {} / {}",
            run.arm.scenario, run.arm.transport, run.arm.limit
        );
        let pool = pooled.entry(group).or_default();
        for (metric, (unit, mut values)) in series(run, svc)? {
            pool.entry(metric.clone())
                .or_insert_with(|| (unit, Vec::new()))
                .1
                .extend_from_slice(&values);
            run.metrics.insert(metric, stats(&mut values, unit));
        }
    }
    let mut md = format!(
        "# 图片传输性能验证\n\n{} · {} 轮 · 种子 {} · 文件系统热缓存\n\n",
        if opts.quick {
            "试运行，仅供参考"
        } else {
            "正式规模运行"
        },
        opts.rounds,
        opts.seed
    );
    if let Some(reason) = failure {
        writeln!(
            md,
            "运行中断。已完成 {} / {} 项。{}。\n",
            runs.len(),
            opts.rounds * 14,
            reason
        )?;
    }
    md.push_str("| 场景 / 传输 / 并发或预读数 | 指标 | 样本数 | p50 | p95 | max | 单位 |\n|---|---|---:|---:|---:|---:|---|\n");
    let mut summary = BTreeMap::new();
    for (group, metrics) in pooled {
        let mut result = BTreeMap::new();
        for (metric, (unit, mut values)) in metrics {
            let s = stats(&mut values, unit);
            let show = |v: Option<f64>| v.map(|n| format!("{n:.2}")).unwrap_or_else(|| "—".into());
            writeln!(
                md,
                "| {group} | {metric} | {} | {} | {} | {} | {unit} |",
                s.count,
                show(s.p50),
                show(s.p95),
                show(s.max)
            )?;
            result.insert(metric, s);
        }
        summary.insert(group, result);
    }
    let mut system = System::new();
    system.refresh_cpu_list(CpuRefreshKind::everything());
    system.refresh_memory();
    let machine = json!({ "cpu": system.cpus().first().map(|c| c.brand()), "memory_bytes": system.total_memory(), "os": System::long_os_version() });
    let document = json!({ "status": if failure.is_none() { "complete" } else { "incomplete" }, "failure": failure, "machine": machine, "dataset": svc.data, "library_after": after,
        "options": opts, "filesystem_cache": "warm", "quantile": "nearest-rank", "runs": runs, "summary": summary });
    Ok((md, document))
}

pub(crate) fn save(
    dir: &Path,
    stamp: &str,
    opts: &Options,
    svc: &Service,
    after: Snapshot,
    runs: &mut [Run],
    failure: Option<&str>,
) -> Result<String> {
    let (md, document) = render(opts, svc, after, runs, failure)?;
    let stamp = if failure.is_some() {
        format!("{stamp}.partial")
    } else {
        stamp.to_owned()
    };
    let write_new = |ext: &str, bytes: &[u8]| -> Result<()> {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(dir.join(format!("{stamp}.{ext}")))?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    };
    write_new("md", md.as_bytes())?;
    write_new("json", &serde_json::to_vec_pretty(&document)?)?;
    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_round_report_pools_observations_and_omits_paths() {
        use crate::dataset::{Dataset, Sample};
        let opts = Options {
            rounds: 5,
            pages: 1,
            covers: 1,
            turns: 1,
            large: 1,
            cache_covers: 1,
            auto: true,
            quick: false,
            seed: 42,
        };
        let arms = schedule(opts.rounds);
        let mk = |id| Sample {
            id,
            format: "png",
            width: 4000,
            height: 3000,
            bytes: 12,
            path: "synthetic-private-marker".into(),
        };
        let svc = Service {
            data: Dataset {
                source: "synthetic",
                before: Snapshot::default(),
                population: [0, 1, 0],
                samples: vec![mk(0), mk(1)],
                pages: vec![0],
                large: vec![0],
                covers: vec![1],
            },
            token: "synthetic-token-marker".into(),
            reads: arms
                .iter()
                .map(|a| (a.scenario == "S5").then(Default::default))
                .collect(),
        };
        let mut runs = Vec::new();
        for arm in arms {
            let ms = arm.round as f64;
            let timing = |id| {
                vec![Timing {
                    id,
                    ms,
                    hit: (arm.scenario == "S3").then_some(true),
                }]
            };
            let mut raw = Measurements::default();
            match arm.scenario {
                "S1" => {
                    raw.timings = timing(1);
                    raw.total_ms = Some(ms);
                }
                "S2" | "S3" => raw.timings = timing(0),
                "S4" => {
                    raw.timings = timing(0);
                    raw.renderer_peak_bytes = Some(4096);
                }
                "S5" => {
                    raw.removed_epoch_ms = Some(100.);
                    raw.removal_delay_ms = Some(100.);
                }
                "S6" => {
                    raw.total_ms = Some(ms);
                    raw.first_ms = Some(ms);
                }
                _ => unreachable!(),
            }
            raw.validate(arm, &svc, &opts).unwrap();
            runs.push(Run {
                arm,
                raw,
                metrics: Default::default(),
            });
        }
        let (md, doc) = render(&opts, &svc, Snapshot::default(), &mut runs, None).unwrap();
        assert_eq!(doc["runs"].as_array().unwrap().len(), 70);
        assert_eq!(doc["summary"]["S2 / H / 1"]["decode.png"]["p50"], 3.0);
        assert_eq!(
            doc["summary"]["S3 / P / 3"]["miss.wait"]["p95"],
            serde_json::Value::Null
        );
        assert!(md.contains("| S6 / P / 0 | total | 5 |"));
        assert!(!doc.to_string().contains("marker") && !md.contains("marker"));
    }

    #[test]
    fn quantiles_and_empty_misses() {
        let s = stats(&mut [3., 1., 2., 5., 4.], "ms");
        assert_eq!((s.p50, s.p95, s.max), (Some(3.), Some(5.), Some(5.)));
        assert_eq!(stats(&mut [], "ms").p95, None);
    }
}
