use anyhow::{bail, ensure, Context, Result};
use same_file::Handle;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;
use zip::write::SimpleFileOptions;

const PAGE: &[u8] = include_bytes!("page.jpg");

/// 确定性的伪随机序列，用于可重复的合成数据和抽样。
pub struct Random(u64);

impl Random {
    /// 从给定种子开始。
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// 生成一个 SplitMix64 值。
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
        bits ^ (bits >> 31)
    }

    fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 1.0) / ((1_u64 << 53) as f64 + 1.0)
    }

    fn pages(&mut self, median: usize) -> usize {
        let normal = (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos();
        (median as f64 * (0.85 * normal).exp())
            .round()
            .clamp(1.0, 1600.0) as usize
    }

    fn name(&mut self, id: usize, length: usize) -> String {
        const CHARS: &[char] = &[
            'あ', 'を', 'カ', 'ツ', '青', '林', '雲', '山', '水', '［', '］', '＋', '・',
        ];
        let suffix: String = (0..length)
            .map(|_| CHARS[(self.next_u64() % CHARS.len() as u64) as usize])
            .collect();
        format!("{id:06}－{suffix}")
    }
}

/// 解析输出祖先并检查目录身份，拒绝资料库内的输出和指向资料库的别名。
pub fn checked_output(out: &Path, library: &Path) -> Result<PathBuf> {
    ensure!(!out.as_os_str().is_empty(), "输出目录为空");
    let out = std::path::absolute(out)?;
    for component in out.components() {
        ensure!(component != Component::ParentDir, "输出目录不得包含 ..");
        if let Component::Normal(name) = component {
            #[cfg(windows)]
            {
                let name = name.to_string_lossy();
                ensure!(
                    !name.ends_with(['.', ' ']) && !name.contains(':'),
                    "输出目录包含有歧义的 Windows 路径组件"
                );
            }
            #[cfg(not(windows))]
            let _ = name;
        }
    }

    let library = fs::canonicalize(library).context("无法确认资料库目录")?;
    ensure!(library.is_dir(), "资料库必须是目录");
    let identity = Handle::from_path(&library).context("无法读取资料库目录身份")?;
    let mut missing = Vec::new();
    let mut ancestor = out.as_path();
    let resolved = loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => break fs::canonicalize(ancestor).context("无法解析输出目录的现有祖先")?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(ancestor.file_name().context("无法定位输出目录组件")?);
                ancestor = ancestor.parent().context("无法定位输出目录祖先")?;
            }
            Err(error) => return Err(error).context("无法检查输出目录"),
        }
    };

    for parent in ancestor.ancestors().chain(resolved.ancestors()) {
        ensure!(
            Handle::from_path(parent).context("无法检查输出祖先身份")? != identity,
            "禁止向 BENZI_LIBRARY 或其子目录写入"
        );
    }

    let mut safe = resolved;
    for part in missing.into_iter().rev() {
        safe.push(part);
    }
    Ok(safe)
}

/// 合成资料库的生成统计。字节数为文件逻辑大小。
pub struct Generated {
    pub books: usize,
    pub pages: usize,
    pub files: usize,
    pub bytes: u64,
    pub elapsed_ms: f64,
}

/// 创建全新合成资料库。拒绝复用已存在的目标目录。
pub fn generate(
    out: &Path,
    library: &Path,
    books: usize,
    median: usize,
    seed: u64,
) -> Result<Generated> {
    ensure!(
        books > 0 && (1..=1600).contains(&median),
        "本数必须大于 0，页数中位数必须在 1 到 1600 之间"
    );
    let out = checked_output(out, library)?;
    let start = Instant::now();
    fs::create_dir_all(out.parent().context("输出目录必须有父目录")?)?;
    fs::create_dir(&out).context("输出目录必须是尚不存在的目录")?;
    let mut rng = Random::new(seed);
    let mut generated = Generated {
        books,
        pages: 0,
        files: 0,
        bytes: 0,
        elapsed_ms: 0.0,
    };
    let mut author = PathBuf::new();
    for index in 0..books {
        if index % 12 == 0 {
            let category = out
                .join(format!("分類－{:02}", (index / 12) % 17))
                .join(format!("棚－{:02}", (index / 204) % 13));
            author = category.join(rng.name(index, 12));
            fs::create_dir_all(&author).context("无法创建合成作者目录")?;
        }
        let length = if index % 37 == 0 { 212 } else { 16 };
        let book = author.join(rng.name(index, length));
        let pages = rng.pages(median);
        generated.pages += pages;
        if index % 20 == 19 {
            let archive = book.with_extension("zip");
            let mut writer = zip::ZipWriter::new(BufWriter::new(File::create_new(&archive)?));
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            for page in 0..pages {
                writer.start_file(format!("頁－{:04}［カ山］.jpg", page + 1), options)?;
                writer.write_all(PAGE)?;
            }
            let mut writer = writer.finish()?;
            writer.flush()?;
            generated.files += 1;
            generated.bytes += writer.get_ref().metadata()?.len();
        } else {
            fs::create_dir(&book).context("无法创建合成本目录")?;
            if index % 11 == 0 && pages >= 2 {
                let split = pages / 2;
                write_pages(&book.join("第01巻"), split, &mut rng)?;
                write_pages(&book.join("第02卷"), pages - split, &mut rng)?;
            } else {
                write_pages(&book, pages, &mut rng)?;
            }
            generated.files += pages;
            generated.bytes += pages as u64 * PAGE.len() as u64;
        }
    }
    generated.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(generated)
}

fn write_pages(dir: &Path, pages: usize, rng: &mut Random) -> Result<()> {
    if !dir.is_dir() {
        fs::create_dir(dir)?;
    }
    for page in 0..pages {
        let length = if page == 0 { 208 } else { 8 };
        let path = dir.join(rng.name(page + 1, length)).with_extension("jpg");
        File::create_new(path)?.write_all(PAGE)?;
    }
    Ok(())
}

/// 将命令行参数转换为生成请求。
pub fn run_cli(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut out = None;
    let mut books = 2500;
    let mut median = 41;
    let mut seed = 42;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!(
                    "synthlib [--out <新目录>] [--books 2500] [--pages-median 41] [--seed 42]"
                );
                return Ok(());
            }
            Some("--out") => out = Some(PathBuf::from(args.next().context("--out 缺少值")?)),
            Some("--books") => books = number(args.next())?,
            Some("--pages-median") => median = number(args.next())?,
            Some("--seed") => seed = number(args.next())?,
            _ => bail!("未知参数，请运行 --help"),
        }
    }
    let library = std::env::var_os("BENZI_LIBRARY").context("缺少 BENZI_LIBRARY")?;
    let out = match out {
        Some(out) => out,
        None => PathBuf::from(std::env::var_os("BENZI_DATA_DIR").context("缺少 BENZI_DATA_DIR")?)
            .join("synthetic"),
    };
    let result = generate(&out, Path::new(&library), books, median, seed)?;
    println!(
        "本数={} 页数={} 文件数={} 逻辑字节={} 生成耗时={:.3} ms",
        result.books, result.pages, result.files, result.bytes, result.elapsed_ms
    );
    Ok(())
}

fn number<T: std::str::FromStr>(value: Option<std::ffi::OsString>) -> Result<T> {
    value
        .and_then(|value| value.into_string().ok())
        .and_then(|text| text.parse().ok())
        .context("数值参数无效或缺少值")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_library_root_and_missing_descendants() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "synthlib-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let result = (|| {
            let missing = root.join("new").join("dataset");
            for out in [&root, &missing] {
                let error = generate(out, &root, 1, 1, 42)
                    .err()
                    .context("应拒绝写入资料库")?;
                assert!(error.to_string().contains("BENZI_LIBRARY"));
            }
            assert_eq!(fs::read_dir(&root)?.count(), 0);
            Ok(())
        })();
        fs::remove_dir(&root)?;
        result
    }
}
