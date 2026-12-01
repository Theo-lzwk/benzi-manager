use std::fs;
use std::hint::black_box;
use std::time::Instant;

use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use serde::Serialize;

use crate::codecs::{self, Encoding, Method, Timing, LARGE_EDGE, THUMB_EDGE};
use crate::dataset::{Format, Input};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Stats {
    unit: &'static str,
    observations: usize,
    pub(crate) mean: f64,
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) max: f64,
}

impl Stats {
    pub(crate) fn from_values(
        unit: &'static str,
        values: impl IntoIterator<Item = f64>,
    ) -> Option<Self> {
        let mut values: Vec<_> = values.into_iter().collect();
        values.sort_unstable_by(f64::total_cmp);
        let max = *values.last()?;
        let observations = values.len();
        let rank = |percent: usize| values[(observations * percent).div_ceil(100) - 1];
        Some(Self {
            unit,
            observations,
            mean: values.iter().sum::<f64>() / observations as f64,
            p50: rank(50),
            p95: rank(95),
            max,
        })
    }

    pub(crate) fn row(&self, name: &str, text: &mut String) {
        use std::fmt::Write;
        writeln!(
            text,
            "| {name} | {} | {} | {:.3} | {:.3} | {:.3} | {:.3} |",
            self.unit, self.observations, self.mean, self.p50, self.p95, self.max
        )
        .expect("String 写入不会失败");
    }
}

#[derive(Serialize)]
pub(crate) struct PipelineSummary {
    pub(crate) decode: Stats,
    pub(crate) resize: Stats,
    pub(crate) encode: Stats,
    pub(crate) total: Stats,
    pub(crate) encoded_size: Stats,
}

#[derive(Serialize)]
struct SampleTiming {
    id: usize,
    timing: Timing,
}

#[derive(Default, Serialize)]
struct PipelineRound {
    samples: Vec<SampleTiming>,
    failed_ids: Vec<usize>,
}

#[derive(Serialize)]
pub(crate) struct Pipeline {
    pub(crate) method: &'static str,
    pub(crate) format: Format,
    pub(crate) encoding: &'static str,
    pub(crate) failures: usize,
    pub(crate) summary: Option<PipelineSummary>,
    runs: Vec<PipelineRound>,
}

impl Pipeline {
    fn new(method: Method, format: Format, encoding: Encoding, rounds: usize) -> Self {
        Self {
            method: method.name(),
            format,
            encoding: encoding.name(),
            failures: 0,
            summary: None,
            runs: (0..rounds).map(|_| PipelineRound::default()).collect(),
        }
    }

    fn record(&mut self, round: usize, id: usize, result: Result<Timing>) {
        match result {
            Ok(timing) => self.runs[round].samples.push(SampleTiming { id, timing }),
            Err(_) => {
                self.failures += 1;
                self.runs[round].failed_ids.push(id);
            }
        }
    }

    fn finish(&mut self) {
        let values = |unit, measure: fn(&Timing) -> f64| {
            Stats::from_values(
                unit,
                self.runs
                    .iter()
                    .flat_map(|run| run.samples.iter())
                    .map(|sample| measure(&sample.timing)),
            )
        };
        self.summary = (|| {
            Some(PipelineSummary {
                decode: values("ms", |t| t.decode_ms)?,
                resize: values("ms", |t| t.resize_ms)?,
                encode: values("ms", |t| t.encode_ms)?,
                total: values("ms", |t| t.total_ms)?,
                encoded_size: values("bytes", |t| t.encoded_bytes as f64)?,
            })
        })();
    }

    fn median_round_mean_ms(&self) -> Option<f64> {
        if self.failures != 0 {
            return None;
        }
        Stats::from_values(
            "ms",
            self.runs.iter().filter_map(|run| {
                let samples = &run.samples;
                (!samples.is_empty()).then(|| {
                    samples.iter().map(|s| s.timing.total_ms).sum::<f64>() / samples.len() as f64
                })
            }),
        )
        .map(|stats| stats.p50)
    }
}

pub(crate) type SelectedMethods = [Option<Method>; 3];

pub(crate) fn methods(inputs: &[Input], rounds: usize) -> Result<(Vec<Pipeline>, SelectedMethods)> {
    let mut series: Vec<_> = Format::ALL
        .into_iter()
        .flat_map(|format| {
            Method::ALL
                .iter()
                .copied()
                .filter(move |method| method.supports(format))
                .map(move |method| {
                    (
                        method,
                        Pipeline::new(method, format, Encoding::THUMB, rounds),
                    )
                })
        })
        .filter(|(_, pipeline)| {
            inputs
                .iter()
                .any(|input| input.sample.format == pipeline.format)
        })
        .collect();

    // 同一轮中同张图片用所有适用方法，轮换顺序以减小预热偏差。
    for round in 0..rounds {
        for input in inputs {
            for offset in 0..series.len() {
                let index = (offset + round + input.sample.id) % series.len();
                let (method, pipeline) = &mut series[index];
                if pipeline.format == input.sample.format {
                    let timing = codecs::measure(
                        *method,
                        &input.sample,
                        &input.bytes,
                        THUMB_EDGE,
                        Encoding::THUMB,
                    );
                    pipeline.record(round, input.sample.id, timing);
                }
            }
        }
    }
    let mut selected = [None; 3];
    for format in Format::ALL {
        let candidates: Vec<_> = series
            .iter()
            .filter(|(_, pipeline)| pipeline.format == format)
            .collect();
        if candidates.is_empty() {
            continue;
        }
        let winner = candidates
            .into_iter()
            .filter_map(|(method, pipeline)| Some((*method, pipeline.median_round_mean_ms()?)))
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .with_context(|| format!("{} 没有覆盖全部样本的可用组合", format.label()))?;
        selected[format.index()] = Some(winner.0);
    }
    let pipelines = series
        .into_iter()
        .map(|(_, mut pipeline)| {
            pipeline.finish();
            pipeline
        })
        .collect();
    Ok((pipelines, selected))
}

pub(crate) fn selected_method(selected: &SelectedMethods, format: Format) -> Method {
    selected[format.index()].expect("每种已选样本格式均有胜出的方法")
}

#[derive(Default, Serialize)]
struct EncoderRound {
    samples: Vec<EncoderSample>,
    failed_ids: Vec<usize>,
}

#[derive(Serialize)]
struct EncoderSample {
    id: usize,
    encode_ms: f64,
    bytes: usize,
}

#[derive(Serialize)]
pub(crate) struct EncoderResult {
    pub(crate) encoding: &'static str,
    pub(crate) encode: Stats,
    pub(crate) size: Stats,
    pub(crate) failures: usize,
    runs: Vec<EncoderRound>,
}

pub(crate) fn encoders(inputs: &[Input], rounds: usize) -> Result<Vec<EncoderResult>> {
    let mut series: Vec<_> = Encoding::WEBP
        .iter()
        .copied()
        .map(|encoding| {
            (
                encoding,
                (0..rounds)
                    .map(|_| EncoderRound::default())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    for round in 0..rounds {
        for input in inputs {
            let pixels =
                codecs::thumbnail_pixels(Method::M2, &input.sample, &input.bytes, THUMB_EDGE)
                    .with_context(|| {
                        format!("无法为编码对比生成样本 {} 的 M2 像素", input.sample.id)
                    })?;
            for offset in 0..series.len() {
                let index = (offset + round + input.sample.id) % series.len();
                let (encoding, runs) = &mut series[index];
                let start = Instant::now();
                match codecs::encode(*encoding, &pixels) {
                    Ok(bytes) => runs[round].samples.push(EncoderSample {
                        id: input.sample.id,
                        encode_ms: start.elapsed().as_secs_f64() * 1000.0,
                        bytes: bytes.len(),
                    }),
                    Err(_) => runs[round].failed_ids.push(input.sample.id),
                }
            }
        }
    }
    series
        .into_iter()
        .map(|(encoding, runs)| {
            let records = || runs.iter().flat_map(|run| run.samples.iter());
            Ok(EncoderResult {
                encoding: encoding.name(),
                encode: Stats::from_values("ms", records().map(|s| s.encode_ms))
                    .with_context(|| format!("{} 无编码成功的样本", encoding.name()))?,
                size: Stats::from_values("bytes", records().map(|s| s.bytes as f64))
                    .expect("已有编码样本"),
                failures: runs.iter().map(|run| run.failed_ids.len()).sum(),
                runs,
            })
        })
        .collect()
}

pub(crate) fn huge(inputs: &[Input], rounds: usize, selected: &SelectedMethods) -> Vec<Pipeline> {
    let mut output = Vec::new();
    for format in Format::ALL {
        let matches: Vec<_> = inputs
            .iter()
            .filter(|input| input.sample.format == format && input.sample.is_large())
            .collect();
        if matches.is_empty() {
            continue;
        }
        let method = selected_method(selected, format);
        let mut pipeline = Pipeline::new(method, format, Encoding::JpegQuality90, rounds);
        for round in 0..rounds {
            for input in &matches {
                let result = codecs::measure(
                    method,
                    &input.sample,
                    &input.bytes,
                    LARGE_EDGE,
                    Encoding::JpegQuality90,
                );
                pipeline.record(round, input.sample.id, result);
            }
        }
        pipeline.finish();
        output.push(pipeline);
    }
    output
}

const THREADS: [usize; 5] = [1, 4, 8, 10, 12];

#[derive(Serialize)]
struct ThroughputRun {
    elapsed_s: f64,
    images_per_s: f64,
}

#[derive(Serialize)]
pub(crate) struct Throughput {
    pub(crate) threads: usize,
    pub(crate) mode: &'static str,
    pub(crate) summary: Stats,
    runs: Vec<ThroughputRun>,
}

pub(crate) fn throughput(
    inputs: &[Input],
    rounds: usize,
    selected: &SelectedMethods,
) -> Result<Vec<Throughput>> {
    let pools = THREADS.map(|n| rayon::ThreadPoolBuilder::new().num_threads(n).build());
    let pools = pools
        .into_iter()
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut series: [[Vec<ThroughputRun>; 2]; 5] =
        std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
    for round in 0..rounds {
        for offset in 0..THREADS.len() {
            let index = (round + offset) % THREADS.len();
            for mode in 0..2 {
                let io = (mode + round) % 2;
                let start = Instant::now();
                pools[index].install(|| {
                    inputs.par_iter().try_for_each(|input| -> Result<()> {
                        let loaded;
                        let bytes = if io == 0 {
                            input.bytes.as_slice()
                        } else {
                            loaded = fs::read(&input.path)
                                .with_context(|| format!("无法重读样本 {}", input.sample.id))?;
                            ensure!(
                                loaded.len() as u64 == input.sample.bytes,
                                "样本 {} 大小发生变化",
                                input.sample.id
                            );
                            &loaded
                        };
                        let method = selected_method(selected, input.sample.format);
                        let pixels =
                            codecs::thumbnail_pixels(method, &input.sample, bytes, THUMB_EDGE)
                                .with_context(|| {
                                    format!("无法生成样本 {} 的缩略图", input.sample.id)
                                })?;
                        black_box(codecs::encode(Encoding::THUMB, &pixels)?);
                        Ok(())
                    })
                })?;
                let elapsed_s = start.elapsed().as_secs_f64();
                series[index][io].push(ThroughputRun {
                    elapsed_s,
                    images_per_s: inputs.len() as f64 / elapsed_s,
                });
            }
        }
    }
    Ok(THREADS
        .into_iter()
        .zip(series)
        .flat_map(|(threads, lanes)| {
            ["CPU", "端到端"]
                .into_iter()
                .zip(lanes)
                .map(move |(mode, runs)| Throughput {
                    threads,
                    mode,
                    summary: Stats::from_values(
                        "images/s",
                        runs.iter().map(|run| run.images_per_s),
                    )
                    .expect("至少执行一轮"),
                    runs,
                })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_nearest_rank_percentiles() {
        let stats = Stats::from_values("ms", [9.0, 3.0, 1.0, 4.0, 2.0]).unwrap();
        assert_eq!(stats.p50, 3.0);
        assert_eq!(stats.p95, 9.0);
        assert_eq!(stats.max, 9.0);
    }
}
