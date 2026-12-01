use crate::walk::{is_archive, is_image, Directory, Entry};
use crate::Stats;
use anyhow::{Context, Result};
use serde::Serialize;
use std::fs::File;
use std::hash::Hasher;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;
use twox_hash::XxHash3_64;

const IMAGE_PREFIX: usize = 64 * 1024;
const ARCHIVE_TAIL: usize = 1024 * 1024;

/// 挑出直接图片文件，并按原始文件名排序。
pub fn image_entries(entries: &[Entry]) -> Vec<&Entry> {
    let mut images: Vec<_> = entries
        .iter()
        .filter(|entry| !entry.directory && is_image(&entry.name))
        .collect();
    images.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    images
}

/// 计算图片目录的局部指纹与实际读取字节数。
pub fn images(dir: &Path, entries: &[&Entry], buffer: &mut [u8]) -> Result<(u64, u64)> {
    let mut hash = XxHash3_64::new();
    hash.write(b"images");
    hash.write(&(entries.len() as u64).to_le_bytes());
    for entry in entries {
        let name = entry.name.encode_wide();
        hash.write(&(name.clone().count() as u64).to_le_bytes());
        for unit in name {
            hash.write(&unit.to_le_bytes());
        }
        hash.write(&entry.bytes.to_le_bytes());
    }
    let mut bytes = 0;
    if let Some(first) = entries.first() {
        bytes += contents(
            &mut hash,
            &mut File::open(dir.join(&first.name))?,
            first.bytes,
            buffer,
            IMAGE_PREFIX,
        )?;
    }
    if let Some(last) = entries.last().filter(|_| entries.len() > 1) {
        bytes += contents(
            &mut hash,
            &mut File::open(dir.join(&last.name))?,
            last.bytes,
            buffer,
            IMAGE_PREFIX,
        )?;
    }
    Ok((hash.finish(), bytes))
}

fn contents(
    hash: &mut XxHash3_64,
    file: &mut File,
    length: u64,
    buffer: &mut [u8],
    limit: usize,
) -> Result<u64> {
    let length = length.min(limit as u64);
    let chunk = &mut buffer[..length as usize];
    file.read_exact(chunk)?;
    hash.write(&length.to_le_bytes());
    hash.write(chunk);
    Ok(length)
}

fn archive(path: &Path, length: u64, buffer: &mut [u8]) -> Result<(u64, u64)> {
    let mut hash = XxHash3_64::new();
    hash.write(b"archive");
    hash.write(&length.to_le_bytes());
    let mut file = File::open(path)?;
    let head = contents(&mut hash, &mut file, length, buffer, ARCHIVE_TAIL)?;
    file.seek(SeekFrom::Start(length - head))?;
    let tail = contents(&mut hash, &mut file, length, buffer, ARCHIVE_TAIL)?;
    Ok((hash.finish(), head + tail))
}

#[derive(Serialize)]
pub struct Run {
    pub image_directories: usize,
    pub archives: usize,
    pub bytes_read: u64,
    pub total_ms: f64,
    pub per_book_ms: Stats,
}

/// 测量全部图片目录和压缩包的局部指纹。
pub fn measure(dirs: &[Directory]) -> Result<Run> {
    let start = Instant::now();
    let mut buffer = vec![0; ARCHIVE_TAIL];
    let mut timings = Vec::new();
    let (mut image_directories, mut archives, mut bytes_read) = (0, 0, 0);
    for dir in dirs {
        let begin = Instant::now();
        let entries = image_entries(&dir.entries);
        if !entries.is_empty() {
            let (digest, bytes) =
                images(&dir.path, &entries, &mut buffer).context("读取图片局部指纹失败")?;
            std::hint::black_box(digest);
            timings.push(crate::ms(begin.elapsed()));
            image_directories += 1;
            bytes_read += bytes;
        }
        for entry in dir
            .entries
            .iter()
            .filter(|entry| !entry.directory && is_archive(&entry.name))
        {
            let begin = Instant::now();
            let (digest, bytes) = archive(&dir.path.join(&entry.name), entry.bytes, &mut buffer)
                .context("读取压缩包局部指纹失败")?;
            std::hint::black_box(digest);
            timings.push(crate::ms(begin.elapsed()));
            archives += 1;
            bytes_read += bytes;
        }
    }
    Ok(Run {
        image_directories,
        archives,
        bytes_read,
        total_ms: crate::ms(start.elapsed()),
        per_book_ms: Stats::compact(timings),
    })
}
