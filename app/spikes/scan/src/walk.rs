use crate::win;
use anyhow::{ensure, Result};
use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::Serialize;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub enum Method {
    W1,
    W2,
    W3,
    W4,
}

#[derive(Clone, Copy)]
pub struct Variant {
    pub method: Method,
    pub threads: usize,
}

pub const VARIANTS: [Variant; 6] = [
    Variant {
        method: Method::W1,
        threads: 1,
    },
    Variant {
        method: Method::W2,
        threads: 1,
    },
    Variant {
        method: Method::W3,
        threads: 4,
    },
    Variant {
        method: Method::W3,
        threads: 8,
    },
    Variant {
        method: Method::W3,
        threads: 12,
    },
    Variant {
        method: Method::W4,
        threads: 1,
    },
];

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Entry {
    pub name: OsString,
    pub directory: bool,
    pub bytes: u64,
}

pub struct Directory {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Counts {
    pub files: usize,
    pub directories: usize,
    pub bytes: u64,
}

impl Counts {
    /// 将一个目录的直接条目加入汇总。
    pub fn accumulate(&mut self, directory: &Directory) {
        for entry in &directory.entries {
            if entry.directory {
                self.directories += 1;
            } else {
                self.files += 1;
                self.bytes += entry.bytes;
            }
        }
    }
}

pub struct Walker {
    variant: Variant,
    pool: Option<ThreadPool>,
}

impl Walker {
    /// 为遍历方法创建工作线程池。
    pub fn new(variant: Variant) -> Result<Self> {
        let pool = if variant.method == Method::W3 {
            Some(
                ThreadPoolBuilder::new()
                    .num_threads(variant.threads)
                    .build()?,
            )
        } else {
            None
        };
        Ok(Self { variant, pool })
    }

    /// 只枚举指定目录的直接条目。
    pub fn list(&self, path: &Path) -> Result<Directory> {
        if self.variant.method == Method::W4 {
            return win::list(path);
        }
        let mut entries = Vec::new();
        for item in fs::read_dir(path)? {
            let item = item?;
            let cached = item.metadata()?;
            if win::is_reparse(cached.file_attributes()) {
                continue;
            }
            let directory = cached.is_dir();
            let bytes = if directory {
                0
            } else if self.variant.method == Method::W1 {
                fs::metadata(item.path())?.len()
            } else {
                cached.len()
            };
            entries.push(Entry {
                name: item.file_name(),
                directory,
                bytes,
            });
        }
        Ok(Directory {
            path: path.to_owned(),
            entries,
        })
    }

    /// 遍历根目录，保留目录清单并汇总计数。
    pub fn walk(&self, root: &Path) -> Result<(Vec<Directory>, Counts)> {
        let mut inventory = Vec::new();
        let mut counts = Counts::default();
        if let Some(pool) = &self.pool {
            // 以目录深度分批，子目录在下一批供同一组线程处理。
            let mut pending = vec![root.to_owned()];
            while !pending.is_empty() {
                let level: Vec<_> = pool.install(|| {
                    std::mem::take(&mut pending)
                        .into_par_iter()
                        .map(|path| self.list(&path))
                        .collect::<Result<_>>()
                })?;
                for dir in level {
                    extend_pending(&dir, &mut pending);
                    counts.accumulate(&dir);
                    inventory.push(dir);
                }
            }
        } else {
            let mut pending = vec![root.to_owned()];
            while let Some(path) = pending.pop() {
                let dir = self.list(&path)?;
                extend_pending(&dir, &mut pending);
                counts.accumulate(&dir);
                inventory.push(dir);
            }
        }
        Ok((inventory, counts))
    }
}

fn extend_pending(dir: &Directory, pending: &mut Vec<PathBuf>) {
    pending.extend(
        dir.entries
            .iter()
            .filter(|entry| entry.directory)
            .map(|entry| dir.path.join(&entry.name)),
    );
}

/// 按扩展名识别图片。
pub fn is_image(name: &OsStr) -> bool {
    matches_extension(
        name,
        &[
            "jpg", "jpeg", "jpe", "png", "gif", "webp", "avif", "bmp", "tif", "tiff", "jxl",
            "heic", "heif",
        ],
    )
}

/// 按扩展名识别用于指纹测试的压缩包。
pub fn is_archive(name: &OsStr) -> bool {
    matches_extension(name, &["zip", "cbz", "rar", "cbr", "7z", "cb7"])
}

fn matches_extension(name: &OsStr, options: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| {
            options
                .iter()
                .any(|option| ext.eq_ignore_ascii_case(option))
        })
}

fn resembles_volume(name: &OsStr) -> bool {
    let normalized: String = name
        .to_string_lossy()
        .chars()
        .map(|c| match c {
            '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '．' => {
                char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c)
            }
            _ => c,
        })
        .collect::<String>()
        .to_ascii_lowercase();
    let text = normalized.trim();
    let is_number = |number: &str| {
        !number.is_empty()
            && number
                .chars()
                .all(|c| c.is_ascii_digit() || "零〇一二三四五六七八九十百千".contains(c))
    };
    if is_number(text) {
        return true;
    }
    for prefix in ["volume", "vol.", "vol", "巻", "卷", "第"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let rest = rest
                .trim()
                .trim_end_matches(['巻', '卷', '冊', '册'])
                .trim();
            if is_number(rest) {
                return true;
            }
        }
    }
    text.strip_suffix(['巻', '卷', '冊', '册'])
        .is_some_and(|part| is_number(part.trim()))
}

#[derive(Default, Serialize)]
pub struct Classes {
    books: PageCounts,
    categories: PageCounts,
    multivolume: PageCounts,
    other: PageCounts,
}

impl Classes {
    /// 按固定顺序列出目录分类统计。
    pub fn rows(&self) -> [(&'static str, &PageCounts); 4] {
        [
            ("本", &self.books),
            ("分类", &self.categories),
            ("多卷", &self.multivolume),
            ("其他", &self.other),
        ]
    }
}

#[derive(Default, Serialize)]
pub struct PageCounts {
    pub count: usize,
    pub median_pages: f64,
    pub p90_pages: usize,
    pub max_pages: usize,
}

fn page_counts(mut pages: Vec<usize>) -> PageCounts {
    if pages.is_empty() {
        return PageCounts::default();
    }
    pages.sort_unstable();
    let count = pages.len();
    PageCounts {
        count,
        median_pages: (pages[(count - 1) / 2] as f64 + pages[count / 2] as f64) / 2.0,
        p90_pages: pages[(count * 9).div_ceil(10) - 1],
        max_pages: pages[count - 1],
    }
}

/// 使用图片和子目录的分布划分目录类别。
pub fn classify(dirs: &[Directory]) -> Classes {
    let mut totals = HashMap::new();
    let (mut books, mut categories, mut multivolume, mut other) = (vec![], vec![], vec![], vec![]);
    // 两种遍历顺序都先访问父目录，逆序可以汇总多卷作品的后代图像页数。
    for dir in dirs.iter().rev() {
        let mut images = 0;
        let mut nested = 0;
        let mut children = 0;
        let mut all_volumes = true;
        for entry in &dir.entries {
            if entry.directory {
                children += 1;
                all_volumes &= resembles_volume(&entry.name);
                nested += totals
                    .remove(&dir.path.join(&entry.name))
                    .unwrap_or_default();
            } else if is_image(&entry.name) {
                images += 1;
            }
        }
        totals.insert(dir.path.clone(), images + nested);
        match (images, children) {
            (0, 0) => other.push(0),
            (_, 0) => books.push(images),
            (0, _) if !all_volumes => categories.push(0),
            _ => multivolume.push(images + nested),
        }
    }
    Classes {
        books: page_counts(books),
        categories: page_counts(categories),
        multivolume: page_counts(multivolume),
        other: page_counts(other),
    }
}

/// 快速运行使用同一个固定小子树，正式运行使用完整真实库。
pub fn quick_subtree<'a>(root: &'a Path, dirs: &'a [Directory]) -> &'a Path {
    let choices = dirs
        .iter()
        .filter(|dir| (1..=200).contains(&dir.entries.len()))
        .filter(|dir| dir.entries.iter().all(|entry| !entry.directory))
        .filter(|dir| dir.entries.iter().any(|entry| is_image(&entry.name)))
        .map(|dir| dir.path.as_path());
    choices.min().unwrap_or_else(|| {
        dirs.iter()
            .filter(|dir| dir.entries.iter().all(|entry| !entry.directory))
            .map(|dir| dir.path.as_path())
            .min()
            .unwrap_or(root)
    })
}

/// 验证各遍历方法的计数和总大小一致。
pub fn compare(reference: Counts, found: Counts) -> Result<()> {
    ensure!(
        reference == found,
        "遍历计数不一致：预期 {reference:?}，实际 {found:?}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_volume_labels_without_misreading_book_names() {
        for name in ["第01巻", "卷二", "２０", "Vol. 12", "Ｖｏｌ． １２", "二冊"] {
            assert!(resembles_volume(OsStr::new(name)));
        }
        for name in ["第七作品", "Volcano", "vol", "冊"] {
            assert!(!resembles_volume(OsStr::new(name)));
        }
    }
}
