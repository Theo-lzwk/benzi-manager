//! 目标路径解析及受限读取。只向调用者返回稳定原因码。
use super::{parse::Format, Check, Evidence, Issue, Version};
use crate::{
    db::repo::editions::EditionFormat,
    pages::{self, PageRead},
    scan::{linked, valid_relative},
};
use std::{
    collections::BTreeSet,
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

fn folder(path: &Path) -> Check<Candidates> {
    let mut found = Candidates::default();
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
            }
        }
    }
    Ok(found)
}

fn archive(path: &Path) -> Check<Candidates> {
    let mut file = File::open(path).map_err(|_| IO)?;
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

pub(super) fn check(version: &Version, mount: Option<PathBuf>, result: &mut Evidence) -> Check<()> {
    let mount = mount.ok_or(Issue::Failed("offline"))?;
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
    let resolved = source.resolve(&mount).map_err(|_| UNSAFE)?;
    if resolved.path != path {
        return Err(UNSAFE);
    }
    let found = match source.format {
        EditionFormat::Folder => folder(&path)?,
        EditionFormat::Zip | EditionFormat::Cbz => archive(&path)?,
    };
    found.extract(version.pages, result)
}
