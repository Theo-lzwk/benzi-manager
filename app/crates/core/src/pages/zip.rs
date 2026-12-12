use super::{is_page, natural_cmp, skip};
use crate::scan::ScanError::{self, Corrupt};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
    path::Path,
};

#[derive(Clone, Debug)]
pub struct ZipEntry {
    pub name: String,
    pub is_directory: bool,
    pub method: u16,
    pub compressed_size: u64,
    pub size: u64,
    pub local_header_offset: u64,
    pub crc32: u32,
    pub modified_at: Option<i64>,
}

#[derive(Debug)]
pub struct ZipIndex {
    pub entries: Vec<ZipEntry>,
    /// 自然排序后的页面在 entries 中的下标。
    pub pages: Vec<usize>,
    pub central_range: Range<u64>,
    pub central_bytes: Vec<u8>,
    pub file_size: u64,
}

fn bytes<const N: usize>(s: &[u8], i: usize) -> Result<[u8; N], ScanError> {
    s.get(i..i + N)
        .and_then(|b| b.try_into().ok())
        .ok_or(Corrupt)
}
fn u16le(s: &[u8], i: usize) -> Result<u16, ScanError> {
    Ok(u16::from_le_bytes(bytes(s, i)?))
}
fn u32le(s: &[u8], i: usize) -> Result<u32, ScanError> {
    Ok(u32::from_le_bytes(bytes(s, i)?))
}
fn u64le(s: &[u8], i: usize) -> Result<u64, ScanError> {
    Ok(u64::from_le_bytes(bytes(s, i)?))
}

fn read_at(file: &mut File, offset: u64, size: usize) -> Result<Vec<u8>, ScanError> {
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; size];
    file.read_exact(&mut buf).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => Corrupt,
        _ => e.into(),
    })?;
    Ok(buf)
}

fn zip64_extra(mut extra: &[u8]) -> Result<&[u8], ScanError> {
    while !extra.is_empty() {
        let tag = u16le(extra, 0)?;
        let end = 4 + usize::from(u16le(extra, 2)?);
        let body = extra.get(4..end).ok_or(Corrupt)?;
        if tag == 1 {
            return Ok(body);
        }
        extra = &extra[end..];
    }
    Ok(&[])
}

fn wide(value: u32, extra: &mut &[u8]) -> Result<u64, ScanError> {
    if value != u32::MAX {
        return Ok(value.into());
    }
    let v = u64le(extra, 0)?;
    *extra = &extra[8..];
    Ok(v)
}

// 优先使用扩展时间戳；传统 ZIP 的 DOS 日期按本地时区解释。
fn modified_at(mut extra: &[u8], date: u16, time: u16) -> Option<i64> {
    use chrono::TimeZone;
    while extra.len() >= 4 {
        let len = usize::from(u16le(extra, 2).ok()?);
        let Some(field) = extra.get(4..4 + len) else {
            break;
        };
        if u16le(extra, 0).ok()? == 0x5455 && field.len() >= 5 && field[0] & 1 != 0 {
            return Some(i64::from(u32le(field, 1).ok()? as i32) * 1000);
        }
        extra = &extra[4 + len..];
    }
    let date = chrono::NaiveDate::from_ymd_opt(
        1980 + i32::from(date >> 9),
        u32::from(date >> 5 & 15),
        u32::from(date & 31),
    )?;
    let dt = date.and_hms_opt(
        u32::from(time >> 11),
        u32::from(time >> 5 & 63),
        u32::from(time & 31) * 2,
    )?;
    chrono::Local
        .from_local_datetime(&dt)
        .earliest()
        .map(|v| v.timestamp_millis())
}

fn entry(s: &[u8], central: u64) -> Result<(ZipEntry, usize), ScanError> {
    if u32le(s, 0)? != 0x02014b50 {
        return Err(Corrupt);
    }
    let name_end = 46 + usize::from(u16le(s, 28)?);
    let extra_end = name_end + usize::from(u16le(s, 30)?);
    let end = extra_end + usize::from(u16le(s, 32)?);
    if end > s.len() {
        return Err(Corrupt);
    }
    let raw = &s[46..name_end];
    let name = match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) if u16le(s, 8)? & 0x800 == 0 => encoding_rs::SHIFT_JIS
            .decode_without_bom_handling_and_without_replacement(raw)
            .ok_or(Corrupt)?
            .into_owned(),
        Err(_) => return Err(Corrupt),
    };
    let mut extra = zip64_extra(&s[name_end..extra_end])?;
    let size = wide(u32le(s, 24)?, &mut extra)?;
    let compressed_size = wide(u32le(s, 20)?, &mut extra)?;
    let local_header_offset = wide(u32le(s, 42)?, &mut extra)?;
    let disk = u16le(s, 34)?;
    if !(disk == 0 || (disk == u16::MAX && u32le(extra, 0)? == 0))
        || local_header_offset
            .checked_add(30)
            .and_then(|n| n.checked_add(compressed_size))
            .is_none_or(|n| n > central)
    {
        return Err(Corrupt);
    }
    let attributes = u32le(s, 38)?;
    let is_directory = name.ends_with(['/', '\\'])
        || attributes & 0x10 != 0
        || (attributes >> 16) & 0xf000 == 0x4000;
    Ok((
        ZipEntry {
            name,
            is_directory,
            method: u16le(s, 10)?,
            modified_at: modified_at(&s[name_end..extra_end], u16le(s, 14)?, u16le(s, 12)?),
            crc32: u32le(s, 16)?,
            size,
            compressed_size,
            local_header_offset,
        },
        end,
    ))
}

fn directory(file: &mut File, eocd: &[u8], pos: u64) -> Result<(u64, u64, u64, u64), ScanError> {
    if pos >= 20 {
        let loc = read_at(file, pos - 20, 20)?;
        if u32le(&loc, 0)? == 0x07064b50 {
            if u32le(&loc, 4)? != 0 || u32le(&loc, 16)? != 1 {
                return Err(Corrupt);
            }
            let off = u64le(&loc, 8)?;
            if off.checked_add(56).is_none_or(|end| end > pos - 20) {
                return Err(Corrupt);
            }
            let h = read_at(file, off, 56)?;
            let len = u64le(&h, 4)?;
            if u32le(&h, 0)? != 0x06064b50
                || len < 44
                || off.checked_add(12).and_then(|v| v.checked_add(len)) != Some(pos - 20)
                || u64le(&h, 16)? != 0
                || u64le(&h, 24)? != u64le(&h, 32)?
            {
                return Err(Corrupt);
            }
            return Ok((u64le(&h, 48)?, u64le(&h, 40)?, u64le(&h, 32)?, off));
        }
    }
    if u32le(eocd, 4)? != 0 || u16le(eocd, 8)? != u16le(eocd, 10)? {
        return Err(Corrupt);
    }
    Ok((
        u32le(eocd, 16)?.into(),
        u32le(eocd, 12)?.into(),
        u16le(eocd, 10)?.into(),
        pos,
    ))
}

/// 从文件尾定位 EOCD（含 ZIP64），只解析中央目录，不解压页面。
pub fn zip_index(path: &Path) -> Result<ZipIndex, ScanError> {
    let mut file = File::open(path)?;
    index_file(&mut file)
}

pub(super) fn index_file(file: &mut File) -> Result<ZipIndex, ScanError> {
    let file_size = file.metadata()?.len();
    let end = file_size.checked_sub(22).ok_or(Corrupt)?;
    // 常见的无注释 ZIP 只需读取固定尾部；有注释时再检查最后 65,557 字节。
    let mut tail = read_at(file, end, 22)?;
    let mut pos = end;
    if u32le(&tail, 0)? != 0x06054b50 || u16le(&tail, 20)? != 0 {
        let len = file_size.min(65557) as usize;
        tail = read_at(file, file_size - len as u64, len)?;
        let i = (0..=len - 22)
            .rev()
            .find(|&i| {
                tail[i..].starts_with(b"PK\x05\x06")
                    && u16le(&tail, i + 20).is_ok_and(|v| i + 22 + usize::from(v) == len)
            })
            .ok_or(Corrupt)?;
        pos = file_size - (len - i) as u64;
        tail.drain(..i);
    }
    let (off, size, count, limit) = directory(file, &tail, pos)?;
    let stop = off.checked_add(size).ok_or(Corrupt)?;
    if stop > limit || size > 64 * 1024 * 1024 || count > size / 46 {
        return Err(Corrupt);
    }
    let central_bytes = read_at(file, off, size as usize)?;
    let mut entries = Vec::new();
    let mut pages = Vec::new();
    let mut rest = central_bytes.as_slice();
    for _ in 0..count {
        let (item, used) = entry(rest, off)?;
        if !item.is_directory
            && item
                .name
                .split(['/', '\\'])
                .all(|s| !s.is_empty() && !skip(s))
            && is_page(&item.name)
        {
            pages.push(entries.len());
        }
        entries.push(item);
        rest = &rest[used..];
    }
    // 可选的中央目录数字签名。
    if !rest.is_empty()
        && !(u32le(rest, 0)? == 0x05054b50 && 6 + usize::from(u16le(rest, 4)?) == rest.len())
    {
        return Err(Corrupt);
    }
    pages
        .sort_unstable_by(|&a, &b| natural_cmp(&entries[a].name, &entries[b].name).then(a.cmp(&b)));
    Ok(ZipIndex {
        entries,
        pages,
        central_range: off..stop,
        central_bytes,
        file_size,
    })
}
