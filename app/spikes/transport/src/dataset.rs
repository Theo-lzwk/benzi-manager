use crate::options::Options;
use anyhow::{ensure, Context, Result};
use image::{imageops::FilterType, ImageFormat, ImageReader};
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use serde::Serialize;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const FORMATS: [&str; 3] = ["jpg", "png", "webp"];

#[derive(Clone, Copy, Serialize, PartialEq, Eq, Debug, Default)]
pub(crate) struct Snapshot {
    files: u64,
    bytes: u64,
}

#[derive(Clone, Serialize)]
pub(crate) struct Sample {
    pub id: usize,
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    #[serde(skip)]
    pub path: PathBuf,
}

impl Sample {
    fn large(&self) -> bool {
        u64::from(self.width) * u64::from(self.height) > 8_000_000
    }
}

#[derive(Serialize)]
pub(crate) struct Dataset {
    pub source: &'static str,
    pub before: Snapshot,
    pub population: [usize; 3],
    pub samples: Vec<Sample>,
    pub pages: Vec<usize>,
    pub large: Vec<usize>,
    pub covers: Vec<usize>,
}

fn format(path: &Path) -> Option<usize> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some(0),
        "png" => Some(1),
        "webp" => Some(2),
        _ => None,
    }
}

pub(crate) fn scan(root: &Path, mut visit: impl FnMut(&Path)) -> Result<Snapshot> {
    let mut snapshot = Snapshot::default();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = entry.map_err(|_| anyhow::anyhow!("无法枚举资料库"))?;
        if entry.file_type().is_file() {
            snapshot.files += 1;
            snapshot.bytes += entry
                .metadata()
                .map_err(|_| anyhow::anyhow!("无法读取资料库元数据"))?
                .len();
            visit(entry.path());
        }
    }
    Ok(snapshot)
}

// 数字段按数值比较，避免将第 10 页排在第 2 页前。
fn page_order(a: &Path, b: &Path) -> Ordering {
    let (mut x, mut y) = (
        a.file_name().unwrap().as_encoded_bytes(),
        b.file_name().unwrap().as_encoded_bytes(),
    );
    while let (Some(&i), Some(&j)) = (x.first(), y.first()) {
        if i.is_ascii_digit() && j.is_ascii_digit() {
            let n = x.iter().take_while(|v| v.is_ascii_digit()).count();
            let m = y.iter().take_while(|v| v.is_ascii_digit()).count();
            let left = &x[..n];
            let right = &y[..m];
            let left = &left[left.iter().take_while(|&&v| v == b'0').count()..];
            let right = &right[right.iter().take_while(|&&v| v == b'0').count()..];
            let cmp = left.len().cmp(&right.len()).then_with(|| left.cmp(right));
            if cmp != Ordering::Equal {
                return cmp;
            }
            x = &x[n..];
            y = &y[m..];
        } else {
            let cmp = i.to_ascii_lowercase().cmp(&j.to_ascii_lowercase());
            if cmp != Ordering::Equal {
                return cmp;
            }
            x = &x[1..];
            y = &y[1..];
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

fn inspect(path: &Path, kind: usize) -> Option<Sample> {
    let (width, height) = ImageReader::open(path).ok()?.into_dimensions().ok()?;
    Some(Sample {
        id: 0,
        format: FORMATS[kind],
        width,
        height,
        bytes: fs::metadata(path).ok()?.len(),
        path: path.into(),
    })
}

fn quotas(population: [usize; 3], count: usize) -> [usize; 3] {
    let total = population.iter().sum::<usize>() as u128;
    let products = population.map(|n| n as u128 * count as u128);
    let mut quota = products.map(|n| (n / total) as usize);
    let mut kinds = [0, 1, 2];
    kinds.sort_by_key(|&k| std::cmp::Reverse(products[k] % total));
    for &k in kinds.iter().take(count - quota.iter().sum::<usize>()) {
        quota[k] += 1;
    }
    quota
}

pub(crate) fn prepare(root: &Path, thumbs: &Path, options: &Options) -> Result<Dataset> {
    let mut groups: [Vec<PathBuf>; 3] = Default::default();
    let mut first = BTreeMap::<PathBuf, PathBuf>::new();
    let before = scan(root, |p| {
        if let Some(kind) = format(p) {
            groups[kind].push(p.into());
            let cover = first
                .entry(p.parent().unwrap().into())
                .or_insert_with(|| p.into());
            if page_order(p, cover).is_lt() {
                *cover = p.into();
            }
        }
    })?;
    let population = groups.each_ref().map(Vec::len);
    ensure!(
        population.iter().sum::<usize>() >= options.pages && first.len() >= options.covers,
        "页面数或含图片的目录数不足"
    );
    let quota = quotas(population, options.pages);
    let mut rng = StdRng::seed_from_u64(options.seed);
    let mut selected: [Vec<Sample>; 3] = Default::default();
    for (k, paths) in groups.iter_mut().enumerate() {
        paths.sort_unstable();
        paths.shuffle(&mut rng);
        while selected[k].len() < quota[k] {
            let path = paths.pop().context("该格式的有效页面不足")?;
            if let Some(sample) = inspect(&path, k) {
                selected[k].push(sample);
            }
        }
    }
    let mut n_large = selected.iter().flatten().filter(|s| s.large()).count();
    // 保留各格式配额，只在缺少大图时用同格式大图替换普通图。
    for (k, pool) in groups.iter_mut().enumerate() {
        for slot in selected[k].iter_mut().filter(|s| !s.large()) {
            if n_large >= options.large {
                break;
            }
            let Some(big) = std::iter::from_fn(|| pool.pop())
                .find_map(|p| inspect(&p, k).filter(Sample::large))
            else {
                break;
            };
            *slot = big;
            n_large += 1;
        }
    }
    ensure!(
        n_large >= options.large,
        "在格式配额内可用的 >8 MP 页面不足"
    );
    // 顺序翻页的子样本也按相同比例分层，子样本和余下样本分别洗牌。
    let mut turn_quota = quotas(population, options.turns);
    for k in 0..3 {
        while turn_quota[k] > selected[k].len() {
            let dest = (0..3).find(|&i| turn_quota[i] < selected[i].len()).unwrap();
            turn_quota[k] -= 1;
            turn_quota[dest] += 1;
        }
    }
    // 只要翻页子集放得下，就为每种已抽中的格式留一个观测值。
    if options.turns >= quota.iter().filter(|&&n| n > 0).count() {
        for k in 0..3 {
            if quota[k] > 0 && turn_quota[k] == 0 {
                let donor = (0..3).max_by_key(|&i| turn_quota[i]).unwrap();
                turn_quota[donor] -= 1;
                turn_quota[k] = 1;
            }
        }
    }
    let mut samples = Vec::new();
    let mut rest = Vec::new();
    for (k, batch) in selected.iter_mut().enumerate() {
        batch.shuffle(&mut rng);
        rest.extend(batch.split_off(turn_quota[k]));
        samples.append(batch);
    }
    samples.shuffle(&mut rng);
    rest.shuffle(&mut rng);
    samples.extend(rest);
    let pages = (0..samples.len()).collect();
    let large = samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.large())
        .take(options.large)
        .map(|(id, _)| id)
        .collect();
    let mut books: Vec<_> = first.into_values().collect();
    books.shuffle(&mut rng);
    let mut covers = Vec::new();
    for path in books {
        if covers.len() == options.covers {
            break;
        }
        let Ok(source) = image::open(&path) else {
            continue;
        };
        let ratio = 400.0 / source.width().max(source.height()) as f64;
        let (w, h) = (
            (source.width() as f64 * ratio).round().max(1.0) as u32,
            (source.height() as f64 * ratio).round().max(1.0) as u32,
        );
        let id = samples.len();
        let path = thumbs.join(format!("{id}.webp"));
        source
            .resize_exact(w, h, FilterType::Triangle)
            .save_with_format(&path, ImageFormat::WebP)?;
        samples.push(inspect(&path, 2).context("缩略图验证失败")?);
        covers.push(id);
    }
    ensure!(covers.len() == options.covers, "可解码的书籍首页不足");
    for (id, sample) in samples.iter_mut().enumerate() {
        sample.id = id;
    }
    Ok(Dataset {
        source: "library",
        before,
        population,
        samples,
        pages,
        large,
        covers,
    })
}
