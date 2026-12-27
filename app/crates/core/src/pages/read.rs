use super::{mtime, CatalogCache};
use crate::{
    db::repo::{editions::EditionFormat, VolumeId},
    error::ErrorCode,
    scan::ScanError,
};
use flate2::{Decompress, FlushDecompress, Status};
use image::{ImageError, ImageFormat};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use thiserror::Error;

const MAX_PAGE_BYTES: u64 = 256 * 1024 * 1024;

/// 从主库获得的版本来源。挂载点由卷监视器提供。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditionSource {
    pub volume_id: VolumeId,
    pub root_rel_path: String,
    pub edition_rel_path: String,
    pub format: EditionFormat,
}

impl EditionSource {
    /// 校验主库路径的各段，即使卷离线也可以执行。
    pub fn validate(&self) -> Result<(), PageError> {
        for path in [&self.root_rel_path, &self.edition_rel_path] {
            if !path.is_empty()
                && path
                    .split('/')
                    .any(|part| matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']))
            {
                return Err(PageError::OutsideRoot);
            }
        }
        Ok(())
    }

    /// 规范化挂载点、根和版本路径，只返回位于根内的版本。
    pub fn resolve(&self, mount: &Path) -> Result<EditionLocation, PageError> {
        self.validate()?;
        if !mount.is_absolute() {
            return Err(PageError::OutsideRoot);
        }
        // Windows 上规范化后是 verbatim 路径，逐段拼接保留末尾点和空格。
        let mount = fs::canonicalize(mount)?;
        let root = fs::canonicalize(join_relative(mount.clone(), &self.root_rel_path))?;
        if !root.starts_with(&mount) {
            return Err(PageError::OutsideRoot);
        }
        let path = fs::canonicalize(join_relative(root.clone(), &self.edition_rel_path))?;
        if !path.starts_with(&root) || (path == root && self.format != EditionFormat::Folder) {
            return Err(PageError::OutsideRoot);
        }
        Ok(EditionLocation {
            path,
            format: self.format,
        })
    }
}

fn join_relative(mut base: PathBuf, rel: &str) -> PathBuf {
    for part in rel.split('/').filter(|part| !part.is_empty()) {
        base.push(part);
    }
    base
}

/// 调用方解析出的版本绝对路径。
#[derive(Clone, Debug)]
pub struct EditionLocation {
    pub path: PathBuf,
    pub format: EditionFormat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageMime {
    Jpeg,
    Png,
    WebP,
    Gif,
    Bmp,
}

impl ImageMime {
    /// 按文件签名识别支持的图像。
    pub fn detect(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0xff, 0xd8, 0xff, ..] => Some(Self::Jpeg),
            [137, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Some(Self::Png),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(Self::WebP),
            [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Self::Gif),
            [b'B', b'M', ..] => Some(Self::Bmp),
            _ => None,
        }
    }

    /// 返回用于 Content-Type 的 MIME。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::WebP => "image/webp",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
        }
    }
}

#[derive(Debug)]
pub struct PageBytes {
    pub bytes: Vec<u8>,
    pub mime: ImageMime,
}

impl PageBytes {
    /// 解析图像头部并检查尺寸，无需解码像素。
    pub fn validate_header(&self) -> Result<(), ErrorCode> {
        let format = match self.mime {
            ImageMime::Jpeg => ImageFormat::Jpeg,
            ImageMime::Png => ImageFormat::Png,
            ImageMime::Gif => ImageFormat::Gif,
            ImageMime::Bmp => ImageFormat::Bmp,
            ImageMime::WebP => {
                let decoder = image_webp::WebPDecoder::new(Cursor::new(&self.bytes))
                    .map_err(|_| ErrorCode::CorruptFile)?;
                return validate_dimensions(decoder.dimensions());
            }
        };
        let dimensions = image::io::Reader::with_format(Cursor::new(&self.bytes), format)
            .into_dimensions()
            .map_err(|err| match err {
                ImageError::Unsupported(_) | ImageError::Limits(_) => ErrorCode::UnsupportedFormat,
                _ => ErrorCode::CorruptFile,
            })?;
        validate_dimensions(dimensions)
    }
}

fn validate_dimensions((width, height): (u32, u32)) -> Result<(), ErrorCode> {
    if width == 0 || height == 0 {
        return Err(ErrorCode::CorruptFile);
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum PageError {
    #[error("找不到页面")]
    NotFound,
    #[error("页码超出范围")]
    OutOfRange,
    #[error("路径解析到资料根目录以外")]
    OutsideRoot,
    #[error("不支持的页面格式")]
    Unsupported,
    #[error("页面损坏或超过 256 MiB")]
    Corrupt,
    #[error("读取页面失败")]
    Io(#[from] io::Error),
    #[error(transparent)]
    Index(#[from] ScanError),
}

impl PageError {
    /// 返回该错误的稳定契约代码。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::NotFound | Self::OutOfRange => ErrorCode::NotFound,
            Self::OutsideRoot => ErrorCode::PathNotAllowed,
            Self::Unsupported => ErrorCode::UnsupportedFormat,
            Self::Corrupt | Self::Index(ScanError::Corrupt) => ErrorCode::CorruptFile,
            Self::Index(error) => error.code(),
            Self::Io(error) => match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => ErrorCode::NotFound,
                io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
                _ => ErrorCode::Io,
            },
        }
    }
}

/// 按查看器顺序读取一个页面并以魔数识别 MIME。
pub fn read_page(edition: &EditionLocation, index: u32) -> Result<PageBytes, PageError> {
    read_page_cached(edition, index, &CatalogCache::default())
}

/// 通过共享目录读取原图。
pub fn read_page_cached(
    edition: &EditionLocation,
    index: u32,
    cache: &CatalogCache,
) -> Result<PageBytes, PageError> {
    let bytes = read_raw_page_cached(edition, index, PageRead::Full, cache)?.bytes;
    let mime = ImageMime::detect(&bytes).ok_or(PageError::Unsupported)?;
    Ok(PageBytes { bytes, mime })
}

/// 标题和定位也会请求页面信息，避免为它们额外解压整张图。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PageRead {
    Location,
    Header,
    Full,
}
const HEADER_SIZE: u64 = 32;

/// 原始长度和来源信息。bytes 按读取模式返回空、文件头或校验过的完整内容。
pub struct RawPage {
    pub size: u64,
    pub name: String,
    pub bytes: Vec<u8>,
    pub modified_at: Option<i64>,
    pub reveal_path: PathBuf,
}

/// 读取原始页，允许复制及查看浏览器不能解码的图片。
pub fn read_raw_page(
    edition: &EditionLocation,
    index: u32,
    mode: PageRead,
) -> Result<RawPage, PageError> {
    read_raw_page_cached(edition, index, mode, &CatalogCache::default())
}

/// 调用方每次先校验卷和根边界，再共享目录索引。
pub fn read_raw_page_cached(
    edition: &EditionLocation,
    index: u32,
    mode: PageRead,
    cache: &CatalogCache,
) -> Result<RawPage, PageError> {
    if !edition.path.is_absolute() {
        return Err(PageError::OutsideRoot);
    }
    let path = fs::canonicalize(&edition.path)?;
    match edition.format {
        EditionFormat::Folder => folder_page(&path, index, mode, cache),
        EditionFormat::Zip | EditionFormat::Cbz => zip_page(&path, index, mode, cache),
    }
}

fn folder_page(
    path: &Path,
    index: u32,
    mode: PageRead,
    cache: &CatalogCache,
) -> Result<RawPage, PageError> {
    let pages = cache.folder(path)?;
    let page = pages.get(index as usize).ok_or(PageError::OutOfRange)?;
    let file_path = fs::canonicalize(path.join(&page.name))?;
    if file_path.parent() != Some(path) {
        return Err(PageError::OutsideRoot);
    }
    let meta = fs::metadata(&file_path)?;
    if !meta.is_file() {
        return Err(PageError::NotFound);
    }
    let mut bytes = Vec::new();
    if mode != PageRead::Location {
        let file = File::open(&file_path)?;
        if mode == PageRead::Full && file.metadata()?.len() > MAX_PAGE_BYTES {
            return Err(PageError::Corrupt);
        }
        let limit = if mode == PageRead::Full {
            MAX_PAGE_BYTES + 1
        } else {
            HEADER_SIZE
        };
        file.take(limit).read_to_end(&mut bytes)?;
    }
    if bytes.len() as u64 > MAX_PAGE_BYTES {
        return Err(PageError::Corrupt);
    }
    Ok(RawPage {
        size: meta.len(),
        name: page.name.clone(),
        bytes,
        modified_at: Some(mtime(&meta)?.div_euclid(1_000_000)),
        reveal_path: file_path,
    })
}

fn zip_page(
    path: &Path,
    index: u32,
    mode: PageRead,
    cache: &CatalogCache,
) -> Result<RawPage, PageError> {
    let (mut file, catalog) = cache.archive(path)?;
    let entry = catalog
        .pages
        .get(index as usize)
        .and_then(|&idx| catalog.entries.get(idx))
        .cloned()
        .ok_or(PageError::OutOfRange)?;
    let central_start = catalog.central_range.start;
    // 只保留所选条目，解压时不再持有完整中央目录和索引。
    drop(catalog);
    let result = |bytes| RawPage {
        size: entry.size,
        name: entry.name.clone(),
        modified_at: entry.modified_at,
        reveal_path: path.into(),
        bytes,
    };
    if mode == PageRead::Location {
        return Ok(result(Vec::new()));
    }
    if mode == PageRead::Full && entry.size > MAX_PAGE_BYTES {
        return Err(PageError::Corrupt);
    }
    zip_bytes(&mut file, &entry, central_start, mode).map(result)
}

/// 由调用方先限制单项和总量，再按索引长度读取并检查完整条目的 CRC。
pub(crate) fn zip_bytes(
    file: &mut File,
    entry: &super::ZipEntry,
    central_start: u64,
    mode: PageRead,
) -> Result<Vec<u8>, PageError> {
    if !matches!(entry.method, 0 | 8) {
        return Err(PageError::Unsupported);
    }

    file.seek(SeekFrom::Start(entry.local_header_offset))?;
    let mut header = [0; 30];
    file.read_exact(&mut header).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            PageError::Corrupt
        } else {
            error.into()
        }
    })?;
    let flags = u16::from_le_bytes([header[6], header[7]]);
    let method = u16::from_le_bytes([header[8], header[9]]);
    if &header[..4] != b"PK\x03\x04" || method != entry.method {
        return Err(PageError::Corrupt);
    }
    if flags & 0x2041 != 0 {
        return Err(PageError::Unsupported);
    }
    let name_len = u64::from(u16::from_le_bytes([header[26], header[27]]));
    let extra_len = u64::from(u16::from_le_bytes([header[28], header[29]]));
    let offset = entry
        .local_header_offset
        .checked_add(30 + name_len + extra_len)
        .ok_or(PageError::Corrupt)?;
    if offset
        .checked_add(entry.compressed_size)
        .is_none_or(|end| end > central_start)
    {
        return Err(PageError::Corrupt);
    }
    file.seek(SeekFrom::Start(offset))?;
    let input = file.take(entry.compressed_size);
    let mut bytes = Vec::new();
    if mode == PageRead::Header {
        let limit = HEADER_SIZE.min(entry.size);
        if entry.method == 0 {
            input.take(limit).read_to_end(&mut bytes)?;
        } else {
            flate2::read::DeflateDecoder::new(input)
                .take(limit)
                .read_to_end(&mut bytes)?;
        }
        return Ok(bytes);
    }
    if entry.method == 0 {
        if entry.compressed_size != entry.size {
            return Err(PageError::Corrupt);
        }
        input.take(entry.size).read_to_end(&mut bytes)?;
    } else {
        inflate(BufReader::new(input), entry, &mut bytes)?;
    }
    if bytes.len() as u64 != entry.size || crc32fast::hash(&bytes) != entry.crc32 {
        return Err(PageError::Corrupt);
    }
    Ok(bytes)
}

fn inflate(
    mut input: impl BufRead,
    entry: &super::ZipEntry,
    bytes: &mut Vec<u8>,
) -> Result<(), PageError> {
    let mut decoder = Decompress::new(false);
    let mut output = [0; 16 * 1024];
    loop {
        let data = input.fill_buf()?;
        let (before_in, before_out) = (decoder.total_in(), decoder.total_out());
        let result = decoder
            .decompress(data, &mut output, FlushDecompress::None)
            .map_err(|_| PageError::Corrupt)?;
        let used = (decoder.total_in() - before_in) as usize;
        let produced = (decoder.total_out() - before_out) as usize;
        if decoder.total_out() > entry.size {
            return Err(PageError::Corrupt);
        }
        bytes.extend_from_slice(&output[..produced]);
        input.consume(used);
        if result == Status::StreamEnd {
            return if decoder.total_in() == entry.compressed_size {
                Ok(())
            } else {
                Err(PageError::Corrupt)
            };
        }
        if used == 0 && produced == 0 {
            return Err(PageError::Corrupt);
        }
    }
}
