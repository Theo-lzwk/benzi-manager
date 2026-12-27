//! 页面识别、自然排序和压缩包索引。
mod catalog;
pub use catalog::CatalogCache;
mod read;
mod zip;
pub(crate) use read::zip_bytes;
pub use read::{
    read_page, read_page_cached, read_raw_page, read_raw_page_cached, EditionLocation,
    EditionSource, ImageMime, PageBytes, PageError, PageRead, RawPage,
};
pub(crate) use zip::metadata_index;
pub use zip::{zip_index, ZipEntry, ZipIndex};

use crate::scan::ScanError;
use std::{cmp::Ordering, fs, path::Path, time::UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageFile {
    pub name: String,
    pub size: u64,
    pub mtime_ns: i64,
}

pub(crate) fn mtime(meta: &fs::Metadata) -> Result<i64, ScanError> {
    let t = meta.modified()?;
    let ns = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(e) => -(e.duration().as_nanos() as i128),
    };
    ns.try_into().map_err(|_| ScanError::Invalid)
}

pub(crate) fn skip(name: &str) -> bool {
    name.starts_with('.')
        || [
            "__MACOSX",
            "Thumbs.db",
            "desktop.ini",
            "$RECYCLE.BIN",
            "System Volume Information",
        ]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

pub(crate) fn extension(name: &str) -> String {
    name.rsplit_once('.')
        .map_or_else(String::new, |(_, s)| s.to_ascii_lowercase())
}

pub(crate) fn is_page(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp"
    )
}

fn folded(s: &str) -> String {
    s.nfkc().flat_map(char::to_lowercase).collect()
}

fn digits(s: &[u8]) -> (&[u8], &[u8]) {
    let end = s
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(s.len());
    let (number, rest) = s.split_at(end);
    let first = number.iter().position(|&b| b != b'0').unwrap_or(end);
    (&number[first..], rest)
}

fn cmp_folded(mut a: &[u8], mut b: &[u8]) -> Ordering {
    while let (Some(&x), Some(&y)) = (a.first(), b.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let (left, next_a) = digits(a);
            let (right, next_b) = digits(b);
            a = next_a;
            b = next_b;
            left.len().cmp(&right.len()).then_with(|| left.cmp(right))
        } else {
            a = &a[1..];
            b = &b[1..];
            x.cmp(&y)
        };
        if !order.is_eq() {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

/// 按 NFKC、小写和不限长度的数字段比较，相同时按原始 UTF-8 字节排序。
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    cmp_folded(folded(a).as_bytes(), folded(b).as_bytes()).then_with(|| a.cmp(b))
}

/// 列出本目录直接包含的页面，按查看器顺序返回。
pub fn list_folder_pages(dir: &Path) -> Result<Vec<PageFile>, ScanError> {
    let mut pages = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !skip(&name) && is_page(&name) && entry.file_type()?.is_file() {
            let meta = entry.metadata()?;
            if crate::scan::linked(&meta) {
                continue;
            }
            pages.push(PageFile {
                name,
                size: meta.len(),
                mtime_ns: mtime(&meta)?,
            });
        }
    }
    pages.sort_unstable_by(|a, b| natural_cmp(&a.name, &b.name));
    Ok(pages)
}
