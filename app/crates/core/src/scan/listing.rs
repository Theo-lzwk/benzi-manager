use super::{issue, ScanError};
use crate::{
    db::repo::{editions::EditionFormat, folders::DirKind, scans::ScanIssue},
    error::ErrorCode,
    fingerprint::index_fp,
    pages::{extension, is_page, mtime, skip, zip_index},
};
use std::{collections::BTreeSet, fs, path::Path};
use unicode_normalization::UnicodeNormalization;

pub(super) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}
pub(super) fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}
pub(super) fn child(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}
pub(super) fn within(path: &str, prefix: &str) -> bool {
    prefix.is_empty()
        || path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|s| s.starts_with('/'))
}
pub(crate) fn valid(path: &str) -> bool {
    path.is_empty()
        || (!path.contains(['\\', ':', '\0'])
            && !path.split('/').any(|p| matches!(p, "" | "." | "..")))
}
pub(super) fn volume_name(s: &str) -> (bool, Option<f64>) {
    let folded = s.nfkc().collect::<String>().to_lowercase();
    if matches!(
        folded.as_str(),
        "上" | "中" | "下" | "前編" | "後編" | "前篇" | "後篇"
    ) {
        return (true, None);
    }
    let number = folded
        .strip_prefix("vol.")
        .or_else(|| folded.strip_prefix("vol"))
        .or_else(|| {
            folded
                .strip_prefix('第')
                .and_then(|s| s.strip_suffix(['巻', '卷']))
        })
        .unwrap_or(&folded)
        .trim();
    let numeric = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (
        numeric,
        number
            .parse::<f64>()
            .ok()
            .filter(|n| numeric && n.is_finite()),
    )
}

#[derive(Clone, Debug)]
pub(super) struct Found {
    pub path: String,
    pub format: EditionFormat,
    pub bytes: i64,
    pub mtime: i64,
    pub pages: i64,
    pub fp: Option<[u8; 16]>,
    pub error: Option<ErrorCode>,
}
#[derive(Debug)]
pub(super) struct Listing {
    pub mtime: i64,
    pub kind: DirKind,
    pub children: BTreeSet<String>,
    pub editions: Vec<Found>,
    pub skipped_empty_archives: BTreeSet<String>,
    pub issues: Vec<ScanIssue>,
    pub images: i64,
    pub files: usize,
    pub unsupported: usize,
}

pub(crate) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

pub(super) fn archive(path: &Path, mut found: Found, defer: bool) -> Found {
    match zip_index(path) {
        Ok(idx) => {
            found.pages = idx.pages.len() as i64;
            found.bytes = idx.file_size as i64;
            found.fp = (!defer || idx.recovered).then(|| index_fp(&idx));
        }
        Err(e) => found.error = Some(e.code()),
    }
    found
}

/// 任一枚举或元数据读取错误都会丢弃整份清单，防止用不完整清单判定删除。
pub(super) fn list(root: &Path, rel: &str, defer: bool) -> Result<Listing, ScanError> {
    let dir = root.join(rel);
    let meta = fs::symlink_metadata(&dir)?;
    if linked(&meta) || !meta.is_dir() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotADirectory).into());
    }
    let modified = mtime(&meta)?;
    let mut children = BTreeSet::new();
    let mut editions = Vec::new();
    let mut skipped_empty_archives = BTreeSet::new();
    let mut issues = Vec::new();
    let (mut images, mut bytes, mut files, mut unsupported) = (0, 0i64, 0, 0);
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = match entry.file_name().into_string() {
            Ok(name) if skip(&name) => continue,
            Ok(name) if valid(&name) => name,
            invalid => {
                let code = if invalid.is_err() {
                    ErrorCode::PathNotUnicode
                } else {
                    ErrorCode::PathNotAllowed
                };
                let mut problem = issue(rel, code);
                problem.detail = Some(
                    if entry.file_type()?.is_dir() {
                        "目录"
                    } else {
                        "文件"
                    }
                    .into(),
                );
                issues.push(problem);
                continue;
            }
        };
        let ft = entry.file_type()?;
        if ft.is_dir() {
            if !linked(&entry.metadata()?) {
                children.insert(name);
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        files += 1;
        if is_page(&name) {
            let meta = entry.metadata()?;
            if !linked(&meta) {
                images += 1;
                bytes = bytes
                    .checked_add(meta.len().try_into().map_err(|_| ScanError::Invalid)?)
                    .ok_or(ScanError::Invalid)?;
            }
            continue;
        }
        let format = match extension(&name).as_str() {
            "zip" => EditionFormat::Zip,
            "cbz" => EditionFormat::Cbz,
            "rar" | "cbr" | "7z" | "cb7" => {
                unsupported += 1;
                continue;
            }
            _ => continue,
        };
        let meta = entry.metadata()?;
        if linked(&meta) {
            continue;
        }
        let found = archive(
            &entry.path(),
            Found {
                path: child(rel, &name),
                format,
                bytes: meta.len() as i64,
                mtime: mtime(&meta)?,
                pages: 0,
                fp: None,
                error: None,
            },
            defer,
        );
        if let Some(code) = found.error {
            let mut problem = issue(&found.path, code);
            problem.detail = Some("文件".into());
            issues.push(problem);
        } else if found.pages == 0 {
            skipped_empty_archives.insert(found.path);
            continue;
        }
        editions.push(found);
    }
    let kind = if children.is_empty() {
        if images > 0 {
            DirKind::Book
        } else {
            DirKind::Other
        }
    } else if images > 0 || (children.len() >= 2 && children.iter().all(|s| volume_name(s).0)) {
        DirKind::Multivolume
    } else {
        DirKind::Category
    };
    if images > 0 {
        editions.push(Found {
            path: rel.to_owned(),
            format: EditionFormat::Folder,
            bytes,
            mtime: modified,
            pages: images,
            fp: None,
            error: None,
        });
    }
    editions.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(Listing {
        mtime: modified,
        kind,
        children,
        editions,
        skipped_empty_archives,
        issues,
        images,
        files,
        unsupported,
    })
}
