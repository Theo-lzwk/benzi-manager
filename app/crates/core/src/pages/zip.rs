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
    /// 仅供读取，不能据此重写原包。
    pub recovered: bool,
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

/// 校验中央目录与本地头。旧包尾部残留时仅提供只读恢复索引。
pub fn zip_index(path: &Path) -> Result<ZipIndex, ScanError> {
    let mut file = File::open(path)?;
    index_file(&mut file)
}

fn eof(file: &mut File) -> Result<(u64, Vec<u8>), ScanError> {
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
    Ok((pos, tail))
}

#[derive(Clone, Copy, PartialEq)]
enum Purpose {
    Pages,
    Recovered,
    Metadata,
}

/// 旁文件须有可信的原始中央目录，不恢复尾部残留，也不解压任何图片。
pub(crate) fn metadata_index(file: &mut File) -> Result<ZipIndex, ScanError> {
    let size = file.metadata()?.len();
    let (pos, tail) = eof(file)?;
    parse(file, pos, &tail, size, Purpose::Metadata)
}

fn parse(
    file: &mut File,
    pos: u64,
    tail: &[u8],
    file_size: u64,
    purpose: Purpose,
) -> Result<ZipIndex, ScanError> {
    let (off, size, count, limit) = directory(file, tail, pos)?;
    let stop = off.checked_add(size).ok_or(Corrupt)?;
    if stop != limit
        || size > MAX_DIRECTORY
        || count > size / 46
        || count > MAX_ENTRIES
        || (purpose == Purpose::Metadata && (count > 20_000 || size > 8 << 20))
        || (count == 0 && off != 0)
    {
        return Err(Corrupt);
    }
    let central_bytes = read_at(file, off, size as usize)?;
    build(file, central_bytes, count, off..stop, file_size, purpose)
}

fn build(
    file: &mut File,
    central_bytes: Vec<u8>,
    count: u64,
    central_range: Range<u64>,
    file_size: u64,
    purpose: Purpose,
) -> Result<ZipIndex, ScanError> {
    let off = central_range.start;
    let mut entries = Vec::new();
    let mut records = Vec::new();
    let mut pages = Vec::new();
    let mut rest = central_bytes.as_slice();
    for _ in 0..count {
        if u16le(rest, 8)? & 0x2041 != 0 {
            return Err(Corrupt);
        }
        let (item, used) = entry(rest, off)?;
        if purpose == Purpose::Metadata {
            let attributes = u32le(rest, 38)?;
            // 只接受普通文件和目录。拒绝 Unix 链接、特殊设备和 Windows 重解析点。
            if !matches!(attributes >> 28, 0 | 4 | 8) || attributes & 0x400 != 0 {
                return Err(Corrupt);
            }
        }
        records.push((item.local_header_offset, entries.len(), &rest[..used]));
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
    if purpose == Purpose::Metadata && pages.is_empty() {
        return Err(Corrupt);
    }
    // 可选的中央目录数字签名。
    if !rest.is_empty()
        && !(u32le(rest, 0)? == 0x05054b50 && 6 + usize::from(u16le(rest, 4)?) == rest.len())
    {
        return Err(Corrupt);
    }
    // 按物理顺序校验，中央目录本身不一定按写入顺序排列。
    records.sort_unstable_by_key(|r| r.0);
    let mut input_budget = MAX_PREFIX;
    let mut output_budget = MAX_PREFIX;
    for (i, &(offset, index, record)) in records.iter().enumerate() {
        let next = records.get(i + 1).map_or(off, |r| r.0);
        let item = &entries[index];
        if (i == 0 && offset != 0) || offset + 30 + item.compressed_size > next {
            return Err(Corrupt);
        }
        // 小包可能保留原包的前几页，必须验证所有本地头才能排除旧尾页。
        let local = Local::read(file, offset)?;
        local.check(file, item, record, next)?;
        // 空包会触发数据库清理，本地头重建则缺少可信目录。两者均须验证数据。
        if pages.is_empty() || central_range.is_empty() {
            input_budget = input_budget
                .checked_sub(item.compressed_size)
                .ok_or(Corrupt)?;
            output_budget = output_budget.checked_sub(item.size).ok_or(Corrupt)?;
            verify_data(file, local.data, item)?;
        }
    }
    pages
        .sort_unstable_by(|&a, &b| natural_cmp(&entries[a].name, &entries[b].name).then(a.cmp(&b)));
    Ok(ZipIndex {
        entries,
        pages,
        recovered: purpose == Purpose::Recovered,
        central_range,
        central_bytes,
        file_size,
    })
}

const MAX_DIRECTORY: u64 = 64 << 20;
const MAX_ENTRIES: u64 = 200_000;
const MAX_PREFIX: u64 = 256 << 20;

struct Local {
    header: Vec<u8>,
    fields: Vec<u8>,
    name_len: usize,
    size: u64,
    compressed: u64,
    data: u64,
    flags: u16,
}

impl Local {
    fn read(file: &mut File, offset: u64) -> Result<Self, ScanError> {
        let header = read_at(file, offset, 30)?;
        let flags = u16le(&header, 6)?;
        let name_len = usize::from(u16le(&header, 26)?);
        if u32le(&header, 0)? != 0x04034b50 || flags & 0x2041 != 0 || name_len == 0 {
            return Err(Corrupt);
        }
        let len = name_len + usize::from(u16le(&header, 28)?);
        let fields = read_at(file, offset + 30, len)?;
        let mut extra = zip64_extra(&fields[name_len..])?;
        let size = wide(u32le(&header, 22)?, &mut extra)?;
        let compressed = wide(u32le(&header, 18)?, &mut extra)?;
        Ok(Self {
            header,
            fields,
            name_len,
            size,
            compressed,
            data: offset + 30 + len as u64,
            flags,
        })
    }

    fn check(
        &self,
        file: &mut File,
        item: &ZipEntry,
        record: &[u8],
        next: u64,
    ) -> Result<(), ScanError> {
        let descriptor = self.flags & 8 != 0;
        let crc = u32le(&self.header, 14)?;
        if self.flags != u16le(record, 8)?
            || u16le(&self.header, 8)? != item.method
            || self.name_len != usize::from(u16le(record, 28)?)
            || self.fields[..self.name_len] != record[46..46 + self.name_len]
            || (item.method == 0 && item.size != item.compressed_size)
            || (crc != item.crc32 && !(descriptor && crc == 0))
            || (self.size != item.size && !(descriptor && self.size == 0))
            || (self.compressed != item.compressed_size && !(descriptor && self.compressed == 0))
        {
            return Err(Corrupt);
        }
        let end = self.data.checked_add(item.compressed_size).ok_or(Corrupt)?;
        let gap = next.checked_sub(end).ok_or(Corrupt)?;
        if !descriptor {
            return if gap == 0 { Ok(()) } else { Err(Corrupt) };
        }
        // 数据描述符可带签名，长度由下一条已知边界确定，不在压缩数据中猜签名。
        if !matches!(gap, 12 | 16 | 20 | 24) {
            return Err(Corrupt);
        }
        let bytes = read_at(file, end, gap as usize)?;
        let body = if matches!(gap, 16 | 24) {
            if u32le(&bytes, 0)? != 0x08074b50 {
                return Err(Corrupt);
            }
            &bytes[4..]
        } else {
            &bytes[..]
        };
        let (compressed, size) = if body.len() == 20 {
            (u64le(body, 4)?, u64le(body, 12)?)
        } else {
            (u64::from(u32le(body, 4)?), u64::from(u32le(body, 8)?))
        };
        if (u32le(body, 0)?, compressed, size) != (item.crc32, item.compressed_size, item.size) {
            return Err(Corrupt);
        }
        Ok(())
    }
}

fn checksum(mut input: impl Read, hash: &mut crc32fast::Hasher) -> Result<u64, ScanError> {
    let mut buf = [0; 32768];
    let mut length = 0;
    loop {
        let n = input.read(&mut buf).map_err(|_| Corrupt)?;
        if n == 0 {
            return Ok(length);
        }
        hash.update(&buf[..n]);
        length += n as u64;
    }
}

fn verify_data(file: &mut File, start: u64, item: &ZipEntry) -> Result<(), ScanError> {
    file.seek(SeekFrom::Start(start))?;
    let input = file.take(item.compressed_size);
    let mut hash = crc32fast::Hasher::new();
    let length = match item.method {
        0 => checksum(input.take(item.size + 1), &mut hash)?,
        8 => {
            let mut decoder = flate2::read::DeflateDecoder::new(input);
            let length = checksum((&mut decoder).take(item.size + 1), &mut hash)?;
            if decoder.total_in() != item.compressed_size {
                return Err(Corrupt);
            }
            length
        }
        _ => return Err(Corrupt),
    };
    if length != item.size || hash.finalize() != item.crc32 {
        return Err(Corrupt);
    }
    Ok(())
}

// 只在有旧尾目录且新目录损坏时使用。顺序跳过完整数据块，遇到目录即停，
// 不跨越未知字节搜索下一页。合成记录保留原始名称、时间、CRC、长度和偏移。
fn local_index(file: &mut File, old: u64, file_size: u64) -> Result<ZipIndex, ScanError> {
    let mut offset = 0;
    let mut count = 0;
    let mut records = Vec::new();
    while offset < old.min(MAX_PREFIX) {
        if read_at(file, offset, 4)? == b"PK\x01\x02" {
            if count == 0 {
                return Err(Corrupt);
            }
            let index = build(
                file,
                records,
                count,
                offset..offset,
                file_size,
                Purpose::Recovered,
            )?;
            // 仅凭本地头不能证明这是一个空包。
            return if index.pages.is_empty() {
                Err(Corrupt)
            } else {
                Ok(index)
            };
        }
        let local = Local::read(file, offset)?;
        let end = local.data.checked_add(local.compressed).ok_or(Corrupt)?;
        if local.flags & 8 != 0
            || end >= old.min(MAX_PREFIX)
            || count >= MAX_ENTRIES
            || records.len() + 46 + local.fields.len() > MAX_DIRECTORY as usize
        {
            return Err(Corrupt);
        }
        let mut record = [0u8; 46];
        record[..4].copy_from_slice(b"PK\x01\x02");
        record[6..32].copy_from_slice(&local.header[4..30]);
        record[42..].copy_from_slice(&(offset as u32).to_le_bytes());
        records.extend(record);
        records.extend(local.fields);
        count += 1;
        offset = end;
    }
    Err(Corrupt)
}

pub(super) fn index_file(file: &mut File) -> Result<ZipIndex, ScanError> {
    let file_size = file.metadata()?.len();
    let end = eof(file);
    let mut stale = None;
    match end {
        Ok((pos, tail)) => {
            match parse(file, pos, &tail, file_size, Purpose::Pages) {
                Ok(index) => return Ok(index),
                Err(Corrupt) => {}
                Err(e) => return Err(e),
            }
            if let Ok((off, size, count, limit)) = directory(file, &tail, pos) {
                if size <= MAX_DIRECTORY
                    && off.checked_add(size) == Some(limit)
                    && count > 0
                    && read_at(file, off, 4)? == b"PK\x01\x02"
                {
                    stale = Some(off);
                }
            }
        }
        Err(Corrupt) => {}
        Err(e) => return Err(e),
    }
    // 仅异常路径扫描有限前缀。每个候选必须从文件起点连续覆盖到目录，
    // 不能把嵌套 ZIP 或旧尾中的签名当作有效索引。
    if file_size < 22
        || !matches!(
            u32le(&read_at(file, 0, 4)?, 0)?,
            0x04034b50 | 0x06054b50 | 0x06064b50
        )
    {
        return Err(Corrupt);
    }
    let mut start = 0;
    let limit = file_size.min(MAX_PREFIX);
    let mut attempts = 0;
    while start + 22 <= limit {
        let len = (limit - start).min(1024 * 1024 + 21) as usize;
        let buf = read_at(file, start, len)?;
        for i in 0..=len - 22 {
            if buf[i] != b'P' || !buf[i..].starts_with(b"PK\x05\x06") {
                continue;
            }
            let pos = start + i as u64;
            let tail = &buf[i..];
            if pos + 22 + u64::from(u16le(tail, 20)?) >= file_size {
                continue;
            }
            attempts += 1;
            if attempts > 16 {
                return Err(Corrupt);
            }
            match parse(file, pos, tail, file_size, Purpose::Recovered) {
                Ok(index) => return Ok(index),
                Err(Corrupt) => {}
                Err(e) => return Err(e),
            }
        }
        start += (len - 21) as u64;
    }
    local_index(file, stale.ok_or(Corrupt)?, file_size)
}
