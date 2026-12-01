use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use image::{ImageFormat, ImageReader};
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::Serialize;

pub(crate) const LARGE_PIXELS: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Format {
    Jpeg,
    Png,
    Webp,
}

impl Format {
    pub(crate) const ALL: [Self; 3] = [Self::Jpeg, Self::Png, Self::Webp];

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
        }
    }

    pub(crate) fn image_format(self) -> ImageFormat {
        match self {
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Png => ImageFormat::Png,
            Self::Webp => ImageFormat::WebP,
        }
    }

    fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Inventory {
    pub(crate) files: u64,
    pub(crate) bytes: u64,
    pub(crate) format_counts: [usize; 3],
    skipped_links: u64,
}

pub(crate) struct Candidate {
    path: PathBuf,
    bytes: u64,
}

#[cfg(windows)]
pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.is_symlink()
}

pub(crate) fn inventory(library: &Path, collect: bool) -> Result<(Inventory, [Vec<Candidate>; 3])> {
    let mut totals = Inventory::default();
    let mut candidates: [Vec<Candidate>; 3] = std::array::from_fn(|_| Vec::new());
    let mut pending = vec![library.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).context("无法枚举资料库目录")? {
            let entry = entry.context("无法读取资料库目录项")?;
            let metadata = entry.metadata().context("无法读取资料库元数据")?;
            if is_link(&metadata) {
                totals.skipped_links += 1;
                continue;
            }
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                totals.files += 1;
                totals.bytes += metadata.len();
                let path = entry.path();
                if let Some(format) = Format::from_path(&path) {
                    totals.format_counts[format.index()] += 1;
                    if collect {
                        candidates[format.index()].push(Candidate {
                            path,
                            bytes: metadata.len(),
                        });
                    }
                }
            }
        }
    }
    Ok((totals, candidates))
}

#[derive(Debug, Serialize)]
pub(crate) struct Sample {
    pub(crate) id: usize,
    pub(crate) format: Format,
    pub(crate) width_px: u32,
    pub(crate) height_px: u32,
    pub(crate) bytes: u64,
}

impl Sample {
    pub(crate) fn is_large(&self) -> bool {
        u64::from(self.width_px) * u64::from(self.height_px) > LARGE_PIXELS
    }
}

pub(crate) struct Input {
    pub(crate) sample: Sample,
    pub(crate) path: PathBuf,
    pub(crate) bytes: Vec<u8>,
}

#[derive(Default, Serialize)]
pub(crate) struct Rejected {
    headers: usize,
    images: usize,
}

impl Rejected {
    pub(crate) fn count(&self) -> usize {
        self.headers + self.images
    }
}

fn allocate_samples(counts: [usize; 3], count: usize, represent_all: bool) -> [usize; 3] {
    let total = counts.iter().sum::<usize>() as u128;
    let numerators = counts.map(|value| value as u128 * count as u128);
    let mut quotas = numerators.map(|value| (value / total) as usize);
    let mut remainder_order = [0, 1, 2];
    remainder_order.sort_by_key(|&index| std::cmp::Reverse(numerators[index] % total));
    for index in remainder_order
        .into_iter()
        .take(count - quotas.iter().sum::<usize>())
    {
        quotas[index] += 1;
    }
    if represent_all {
        for index in 0..counts.len() {
            if counts[index] > 0 && quotas[index] == 0 {
                if let Some(donor) = (0..quotas.len()).max_by_key(|&slot| quotas[slot]) {
                    if quotas[donor] > 1 {
                        quotas[donor] -= 1;
                        quotas[index] += 1;
                    }
                }
            }
        }
    }
    quotas
}

fn next_sample(
    candidates: &mut impl Iterator<Item = Candidate>,
    format: Format,
    unreadable: &mut usize,
) -> Option<(Sample, PathBuf)> {
    for candidate in candidates {
        let dimensions = fs::File::open(&candidate.path)
            .map(BufReader::new)
            .map_err(image::ImageError::IoError)
            .and_then(|reader| {
                ImageReader::with_format(reader, format.image_format()).into_dimensions()
            });
        if let Ok((width_px, height_px)) = dimensions {
            return Some((
                Sample {
                    id: 0,
                    format,
                    width_px,
                    height_px,
                    bytes: candidate.bytes,
                },
                candidate.path,
            ));
        }
        *unreadable += 1;
    }
    None
}

pub(crate) fn select(
    mut candidates: [Vec<Candidate>; 3],
    count: usize,
    minimum_large: usize,
    seed: u64,
    quick: bool,
) -> Result<(Vec<Input>, Rejected)> {
    let counts = candidates.each_ref().map(Vec::len);
    ensure!(
        counts.iter().sum::<usize>() >= count,
        "资料库图片不足 {count} 张"
    );
    let quotas = allocate_samples(counts, count, quick);
    let mut rng = StdRng::seed_from_u64(seed);
    for group in &mut candidates {
        group.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        group.shuffle(&mut rng);
    }
    let mut remaining = candidates.map(Vec::into_iter);
    let mut rejected = Rejected::default();
    let mut selected = Vec::with_capacity(count);
    for format in Format::ALL {
        for _ in 0..quotas[format.index()] {
            selected.push(
                next_sample(
                    &mut remaining[format.index()],
                    format,
                    &mut rejected.headers,
                )
                .with_context(|| format!("可读取的 {} 图片不足配额", format.label()))?,
            );
        }
    }
    let mut large_count = selected
        .iter()
        .filter(|(sample, _)| sample.is_large())
        .count();
    // 随机轮询有同格式替换位置的候选，直到达到大图下限或耗尽候选。
    let mut small_slots: [Vec<usize>; 3] = std::array::from_fn(|_| Vec::new());
    for (index, (sample, _)) in selected.iter().enumerate() {
        if !sample.is_large() {
            small_slots[sample.format.index()].push(index);
        }
    }
    while large_count < minimum_large {
        let mut formats = Format::ALL;
        formats.shuffle(&mut rng);
        let mut progressed = false;
        for format in formats {
            let index = format.index();
            let Some(&slot) = small_slots[index].last() else {
                continue;
            };
            if let Some(candidate) =
                next_sample(&mut remaining[index], format, &mut rejected.headers)
            {
                progressed = true;
                if candidate.0.is_large() {
                    selected[slot] = candidate;
                    small_slots[index].pop();
                    large_count += 1;
                    if large_count == minimum_large {
                        break;
                    }
                }
            }
        }
        ensure!(progressed, "无法保持格式配额并抽足 {minimum_large} 张大图");
    }
    selected.shuffle(&mut rng);
    let inputs = selected
        .into_iter()
        .enumerate()
        .map(|(index, (mut sample, mut path))| {
            let format = sample.format;
            let require_large = sample.is_large();
            loop {
                if let Ok(bytes) = fs::read(&path) {
                    ensure!(
                        bytes.len() as u64 == sample.bytes,
                        "样本 {} 大小发生变化",
                        index + 1
                    );
                    if image::load_from_memory_with_format(&bytes, format.image_format()).is_ok() {
                        sample.id = index + 1;
                        return Ok(Input {
                            sample,
                            path,
                            bytes,
                        });
                    }
                }
                rejected.images += 1;
                // 损坏的样本换为同格式候选，并保留原有大图名额。
                (sample, path) = std::iter::from_fn(|| {
                    next_sample(
                        &mut remaining[format.index()],
                        format,
                        &mut rejected.headers,
                    )
                })
                .find(|(candidate, _)| !require_large || candidate.is_large())
                .with_context(|| format!("{} 没有可读的同类替补样本", format.label()))?;
            }
        })
        .collect::<Result<_>>()?;
    Ok((inputs, rejected))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_format_quotas_and_represents_rare_formats_in_quick_mode() {
        assert_eq!(allocate_samples([80, 17, 3], 1000, false), [800, 170, 30]);
        assert_eq!(allocate_samples([80, 17, 3], 12, false), [10, 2, 0]);
        assert_eq!(allocate_samples([80, 17, 3], 12, true), [9, 2, 1]);
    }
}
