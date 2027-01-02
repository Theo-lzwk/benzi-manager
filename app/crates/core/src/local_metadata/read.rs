//! 目标路径解析及受限读取。只向调用者返回稳定原因码。
use super::{parse::Format, Check, Evidence, Issue, Version};
use crate::{
    db::repo::editions::EditionFormat,
    pages::{self, PageRead},
    scan::{linked, valid_relative},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
use twox_hash::XxHash3_128;

const ITEM_LIMIT: u64 = 1 << 20;
const TOTAL_LIMIT: u64 = 4 << 20;
const LIMIT: Issue = Issue::Failed("size_limit");
const UNSAFE: Issue = Issue::Failed("unsafe_path");
const IO: Issue = Issue::Failed("read_error");
const ZIP: Issue = Issue::Failed("invalid_archive");
const AMBIGUOUS: Issue = Issue::Conflict("ambiguous_root");

#[derive(Default)]
struct Candidates {
    files: Vec<(Format, Vec<u8>)>,
    total: u64,
    pages: i64,
}

impl Candidates {
    fn reserve(&mut self, size: u64) -> Check<()> {
        if size > ITEM_LIMIT || self.total + size > TOTAL_LIMIT || self.files.len() >= 8 {
            return Err(LIMIT);
        }
        self.total += size;
        Ok(())
    }

    fn extract(mut self, expected: i64, result: &mut Evidence) -> Check<()> {
        if self.files.is_empty() {
            return Err(Issue::Skipped("no_metadata"));
        }
        self.files.sort_unstable();
        let mut hash = XxHash3_128::new();
        hash.write(b"local_metadata_v1");
        for (format, bytes) in &self.files {
            hash.write(&[*format as u8]);
            hash.write(&(bytes.len() as u64).to_le_bytes());
            hash.write(bytes);
        }
        result.revision = format!("{:032x}", hash.finish_128());
        let mut merged = BTreeSet::new();
        let mut sources = BTreeSet::new();
        let mut conflict = (self.pages != expected || self.pages == 0).then_some("page_count");
        for (format, bytes) in self.files {
            let record = format.parse(&bytes)?;
            if record.pages.is_some_and(|n| n != expected) {
                conflict = Some("page_count");
            }
            if let Some(id) = record.gallery {
                if result.gallery_id.replace(id).is_some_and(|old| old != id) {
                    conflict = Some("gallery_conflict");
                }
            }
            // 有效空记录仍需核对页数和编号，但不提供标签证据，不能遮住其他来源。
            if record.tags.is_empty() {
                continue;
            }
            if !merged.is_empty() && merged != record.tags {
                conflict = Some("source_conflict");
            }
            sources.insert(record.source);
            merged.extend(record.tags);
        }
        result.source = sources.into_iter().collect::<Vec<_>>().join("+");
        result.raw_tags = merged.into_iter().collect();
        match conflict {
            Some(reason) => Err(Issue::Conflict(reason)),
            None if result.raw_tags.is_empty() => Err(Issue::Skipped("no_tags")),
            None => Ok(()),
        }
    }
}

// 目录枚举顺序随文件系统而变。名称只进本地摘要，绝不向外返回。
fn stamp(original: &mut XxHash3_128, meta: &fs::Metadata) -> Check<()> {
    original.write(&meta.len().to_le_bytes());
    original.write(&pages::mtime(meta).map_err(|_| IO)?.to_le_bytes());
    Ok(())
}

type FileKey = (u64, i64);

fn key(meta: &fs::Metadata) -> Check<FileKey> {
    Ok((meta.len(), pages::mtime(meta).map_err(|_| IO)?))
}

// 只存目录内已识别的旁文件名和文件状态。不能用父目录时间代替旁文件时间。
#[derive(Default)]
pub(crate) struct FileStamp {
    version: Option<FileKey>,
    files: Vec<(String, FileKey)>,
}

impl FileStamp {
    pub(crate) fn heap_bytes(&self) -> usize {
        self.files.iter().fold(
            self.files
                .capacity()
                .saturating_mul(std::mem::size_of::<(String, FileKey)>()),
            |n, (name, _)| n.saturating_add(name.capacity()).saturating_add(16),
        )
    }

    pub(crate) fn current(&self, version: &Version, root: &Path) -> bool {
        let Some(expected) = self.version else {
            return false;
        };
        // root 由本次挂载快照重新规范化，版本路径已在首次读取时验证。
        // 沿途仍逐段拒绝重解析点，真正重读前再走完整的 checked_path。
        let mut path = root.to_owned();
        let mut seen = None;
        for part in version
            .source
            .edition_rel_path
            .split('/')
            .filter(|p| !p.is_empty())
        {
            path.push(part);
            let Ok(meta) = path.symlink_metadata() else {
                return false;
            };
            if linked(&meta) {
                return false;
            }
            seen = key(&meta).ok();
        }
        if path == root {
            seen = path
                .symlink_metadata()
                .ok()
                .filter(|m| !linked(m))
                .and_then(|m| key(&m).ok())
        }
        seen == Some(expected)
            && self.files.iter().all(|(name, stamp)| {
                path.join(name).symlink_metadata().is_ok_and(|meta| {
                    meta.is_file() && !linked(&meta) && key(&meta).ok() == Some(*stamp)
                })
            })
    }
}

fn folder(
    path: &Path,
    original: Option<&mut XxHash3_128>,
    mut observed: Option<&mut FileStamp>,
) -> Check<Candidates> {
    let mut found = Candidates::default();
    let mut pages = BTreeMap::new();
    for (n, item) in fs::read_dir(path).map_err(|_| IO)?.enumerate() {
        if n >= 20_000 {
            return Err(LIMIT);
        }
        let item = item.map_err(|_| IO)?;
        let Some(name) = item.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if let Some(format) = Format::detect(&name) {
            let metadata = item.path().symlink_metadata().map_err(|_| IO)?;
            if linked(&metadata)
                || !metadata.is_file()
                || item.path().canonicalize().map_err(|_| IO)?.parent() != Some(path)
            {
                return Err(UNSAFE);
            }
            if let Some(observed) = observed.as_deref_mut() {
                observed.files.push((name, key(&metadata)?));
            }
            found.reserve(metadata.len())?;
            let file = File::open(item.path()).map_err(|_| IO)?;
            let mut bytes = Vec::new();
            file.take(metadata.len() + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| IO)?;
            if bytes.len() as u64 != metadata.len() {
                return Err(IO);
            }
            found.files.push((format, bytes));
        } else if pages::is_page(&name) && !pages::skip(&name) {
            let metadata = item.path().symlink_metadata().map_err(|_| IO)?;
            if metadata.is_file() && !linked(&metadata) {
                found.pages += 1;
                if original.is_some() {
                    pages.insert(name, metadata);
                }
            }
        }
    }
    if let Some(hash) = original {
        for (name, meta) in pages {
            hash.write(&(name.len() as u64).to_le_bytes());
            hash.write(name.as_bytes());
            stamp(hash, &meta)?;
        }
    }
    Ok(found)
}

fn archive(path: &Path, original: Option<&mut XxHash3_128>) -> Check<Candidates> {
    let mut file = File::open(path).map_err(|_| IO)?;
    if let Some(hash) = original {
        stamp(hash, &file.metadata().map_err(|_| IO)?)?;
    }
    let index = pages::metadata_index(&mut file).map_err(|_| ZIP)?;
    let mut found = Candidates {
        pages: index.pages.len() as i64,
        ..Candidates::default()
    };
    let mut root = None;
    let mut candidates = Vec::new();
    for entry in &index.entries {
        let name = entry.name.strip_suffix('/').unwrap_or(&entry.name);
        if name.len() > 4096
            || name.is_empty()
            || !valid_relative(name)
            || name.split('/').count() > 8
        {
            return Err(UNSAFE);
        }
        if entry.is_directory {
            continue;
        }
        let (dir, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        if matches!(
            pages::extension(leaf).as_str(),
            "zip" | "cbz" | "7z" | "rar" | "cbr" | "cb7"
        ) {
            return Err(Issue::Failed("nested_archive"));
        }
        let format = Format::detect(leaf);
        let relevant =
            format.is_some() || (pages::is_page(leaf) && !name.split('/').any(pages::skip));
        if relevant
            && (dir.split('/').any(pages::skip) || root.replace(dir).is_some_and(|old| old != dir))
        {
            return Err(AMBIGUOUS);
        }
        if let Some(format) = format {
            if entry.compressed_size > ITEM_LIMIT * 2 || entry.size > entry.compressed_size * 100 {
                return Err(LIMIT);
            }
            found.reserve(entry.size)?;
            candidates.push((format, entry));
        }
    }
    for (format, entry) in candidates {
        let bytes = pages::zip_bytes(&mut file, entry, index.central_range.start, PageRead::Full)
            .map_err(|_| ZIP)?;
        found.files.push((format, bytes));
    }
    Ok(found)
}

fn checked_path(version: &Version, mount: &Path) -> Check<PathBuf> {
    let source = &version.source;
    source.validate().map_err(|_| UNSAFE)?;
    let mut path = mount.canonicalize().map_err(|_| IO)?;
    // 源路径中每一段都拒绝重解析点，包括仍解析到根目录内的链接。
    for rel in [&source.root_rel_path, &source.edition_rel_path] {
        for part in rel.split('/').filter(|p| !p.is_empty()) {
            path.push(part);
            if linked(&path.symlink_metadata().map_err(|_| IO)?) {
                return Err(UNSAFE);
            }
        }
    }
    let resolved = source.resolve(mount).map_err(|_| UNSAFE)?;
    if resolved.path != path {
        return Err(UNSAFE);
    }
    Ok(path)
}

pub(crate) fn root_available(version: &Version, mount: &Path) -> Option<PathBuf> {
    let mut root = version.clone();
    root.source.edition_rel_path.clear();
    root.source.format = EditionFormat::Folder;
    checked_path(&root, mount)
        .ok()
        .filter(|path| fs::read_dir(path).is_ok())
}

pub(super) fn check(
    version: &Version,
    mount: Option<PathBuf>,
    result: &mut Evidence,
    originals: Option<&mut BTreeMap<i64, String>>,
    mut observed: Option<&mut FileStamp>,
) -> Check<()> {
    let mount = mount.ok_or(Issue::Failed("offline"))?;
    let path = checked_path(version, &mount)?;
    if let Some(state) = observed.as_deref_mut() {
        state.version = Some(key(&path.symlink_metadata().map_err(|_| IO)?)?);
    }
    let mut original = originals.as_ref().map(|_| XxHash3_128::new());
    let found = match version.source.format {
        EditionFormat::Folder => folder(&path, original.as_mut(), observed)?,
        EditionFormat::Zip | EditionFormat::Cbz => archive(&path, original.as_mut())?,
    };
    if let (Some(output), Some(hash)) = (originals, original) {
        output.insert(version.id, format!("{:032x}", hash.finish_128()));
    }
    found.extract(version.pages, result)
}
