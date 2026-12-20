use crate::pages::ImageMime;
use fast_image_resize::{images::Image, PixelType, Resizer};
use image::{DynamicImage, ImageError, ImageFormat, RgbImage, RgbaImage};
use std::io::Cursor;
use thiserror::Error;

use crate::error::ErrorCode;

const MAX_PIXELS: u64 = 100_000_000;
const WEBP_MAX_EDGE: u32 = 16_383;

#[derive(Debug)]
pub struct RenderedCover {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
    pub dhash: i64,
}

#[derive(Debug, Error)]
pub enum ThumbError {
    #[error("不支持的封面图像格式或尺寸")]
    Unsupported,
    #[error("封面图像损坏")]
    Corrupt,
    #[error("缩略图参数无效")]
    Invalid,
    #[error("无法生成 WebP 缩略图")]
    Encode,
}

impl ThumbError {
    /// 返回该错误的稳定契约代码。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Unsupported => ErrorCode::UnsupportedFormat,
            Self::Corrupt => ErrorCode::CorruptFile,
            Self::Invalid => ErrorCode::InvalidArgument,
            Self::Encode => ErrorCode::Internal,
        }
    }
}

fn decode_error(error: ImageError) -> ThumbError {
    match error {
        ImageError::Unsupported(_) | ImageError::Limits(_) => ThumbError::Unsupported,
        _ => ThumbError::Corrupt,
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<(), ThumbError> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ThumbError::Unsupported);
    }
    Ok(())
}

fn decode(bytes: &[u8], mime: ImageMime) -> Result<DynamicImage, ThumbError> {
    let format = match mime {
        ImageMime::Jpeg => ImageFormat::Jpeg,
        ImageMime::Png => ImageFormat::Png,
        ImageMime::Gif => ImageFormat::Gif,
        ImageMime::Bmp => ImageFormat::Bmp,
        ImageMime::WebP => return decode_webp(bytes),
    };
    let reader = || image::io::Reader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader().into_dimensions().map_err(decode_error)?;
    check_dimensions(width, height)?;
    // GIF 解码器的静态读取路径只读取第一帧。
    let mut reader = reader();
    if mime == ImageMime::Gif {
        // 同时约束独立帧缓冲，防止小画布声明一个超大帧。
        let mut limits = image::io::Limits::default();
        limits.max_alloc = Some(MAX_PIXELS * 4);
        reader.limits(limits);
    }
    reader.decode().map_err(decode_error)
}

fn decode_webp(bytes: &[u8]) -> Result<DynamicImage, ThumbError> {
    // image 0.24 的 WebP 构造函数就会解码，专用的纯 Rust 解码器可以先检查尺寸。
    let mut decoder =
        image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(webp_decode_error)?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height)?;
    decoder.set_memory_limit(512 * 1024 * 1024);
    let mut pixels = vec![
        0;
        decoder
            .output_buffer_size()
            .ok_or(ThumbError::Unsupported)?
    ];
    decoder.read_image(&mut pixels).map_err(webp_decode_error)?;
    if decoder.has_alpha() {
        RgbaImage::from_raw(width, height, pixels)
            .map(DynamicImage::ImageRgba8)
            .ok_or(ThumbError::Corrupt)
    } else {
        RgbImage::from_raw(width, height, pixels)
            .map(DynamicImage::ImageRgb8)
            .ok_or(ThumbError::Corrupt)
    }
}

fn webp_decode_error(error: image_webp::DecodingError) -> ThumbError {
    use image_webp::DecodingError::{ImageTooLarge, MemoryLimitExceeded};
    match error {
        ImageTooLarge | MemoryLimitExceeded => ThumbError::Unsupported,
        _ => ThumbError::Corrupt,
    }
}

fn composite_white(image: DynamicImage) -> RgbImage {
    if !image.color().has_alpha() {
        return image.into_rgb8();
    }
    let rgba = image.into_rgba8();
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba[(x, y)].0.map(u16::from);
        let over = |channel| ((channel * a + 255 * (255 - a) + 127) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    })
}

fn jpeg_orientation(bytes: &[u8]) -> Option<u32> {
    let exif = exif::Reader::new()
        .read_from_container(&mut Cursor::new(bytes))
        .ok()?;
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
        .value
        .get_uint(0)
}

fn orient(image: RgbImage, orientation: Option<u32>) -> RgbImage {
    use image::imageops::{flip_horizontal, flip_vertical, rotate180, rotate270, rotate90};
    match orientation {
        Some(2) => flip_horizontal(&image),
        Some(3) => rotate180(&image),
        Some(4) => flip_vertical(&image),
        Some(5) => rotate270(&flip_horizontal(&image)),
        Some(6) => rotate90(&image),
        Some(7) => rotate90(&flip_horizontal(&image)),
        Some(8) => rotate270(&image),
        _ => image,
    }
}

fn resize(image: RgbImage, size: u32) -> Result<RgbImage, ThumbError> {
    let (width, height) = image.dimensions();
    let edge = width.max(height);
    if edge <= size {
        return Ok(image);
    }
    let scale = |n| {
        ((u64::from(n) * u64::from(size) + u64::from(edge / 2)) / u64::from(edge)).max(1) as u32
    };
    let src = Image::from_vec_u8(width, height, image.into_raw(), PixelType::U8x3)
        .map_err(|_| ThumbError::Encode)?;
    let (width, height) = (scale(width), scale(height));
    let mut dst = Image::new(width, height, PixelType::U8x3);
    Resizer::new()
        .resize(&src, &mut dst, None)
        .map_err(|_| ThumbError::Encode)?;
    RgbImage::from_raw(width, height, dst.into_vec()).ok_or(ThumbError::Encode)
}

/// 仅读图片头，供移动端判断是否需要转码。
pub fn page_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = if ImageMime::detect(bytes) == Some(ImageMime::WebP) {
        image_webp::WebPDecoder::new(Cursor::new(bytes))
            .ok()?
            .dimensions()
    } else {
        image::io::Reader::new(Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?
    };
    check_dimensions(w, h).ok()?;
    Some((w, h))
}

/// 安全解码、转正，按长边等比缩小并编码移动阅读页。
pub fn render_page_webp(bytes: &[u8], max_edge: u32, quality: u8) -> Result<Vec<u8>, ThumbError> {
    if max_edge == 0 || max_edge > WEBP_MAX_EDGE || quality > 100 {
        return Err(ThumbError::Invalid);
    }
    let image = resize(page_rgb(bytes)?, max_edge)?;
    webp::Encoder::from_rgb(&image, image.width(), image.height())
        .encode_simple(false, quality as f32)
        .map(|b| b.to_vec())
        .map_err(|_| ThumbError::Encode)
}

#[test]
fn render_mobile_page_resizes_and_never_upscales() {
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(RgbImage::new(2400, 1200))
        .write_to(&mut png, ImageFormat::Png)
        .unwrap();
    let bytes = png.into_inner();
    for (edge, quality, dimensions) in [
        (2200, 88, (2200, 1100)),
        (1600, 80, (1600, 800)),
        (1200, 72, (1200, 600)),
        (3000, 80, (2400, 1200)),
    ] {
        let webp = render_page_webp(&bytes, edge, quality).unwrap();
        assert_eq!(page_dimensions(&webp), Some(dimensions));
    }
    assert!(render_page_webp(&bytes, WEBP_MAX_EDGE + 1, 80).is_err());
}

// 先按 EXIF 转正，再按显示宽度缩放，极长页最多保留三倍高度。
pub(super) fn page_thumb(bytes: &[u8], width: u32) -> Result<Vec<u8>, ThumbError> {
    if !matches!(width, 128 | 192 | 256 | 384 | 512) {
        return Err(ThumbError::Invalid);
    }
    let image = page_rgb(bytes)?;
    let (w, h) = image.dimensions();
    let edge = (u64::from(width) * u64::from(w.max(h)) / u64::from(w)).min(u64::from(width) * 3);
    let image = resize(image, edge as u32)?;
    webp::Encoder::from_rgb(&image, image.width(), image.height())
        .encode_simple(false, 83.0)
        .map(|bytes| bytes.to_vec())
        .map_err(|_| ThumbError::Encode)
}

/// 把一张原始页转成有损 WebP 封面，长边最多为 size。
pub fn render_cover(bytes: &[u8], size: u32, quality: u8) -> Result<RenderedCover, ThumbError> {
    if size == 0 || size > WEBP_MAX_EDGE || quality > 100 {
        return Err(ThumbError::Invalid);
    }
    let mime = ImageMime::detect(bytes).ok_or(ThumbError::Unsupported)?;
    let decoded = decode(bytes, mime)?;
    let resized = resize(composite_white(decoded), size)?;
    let orientation = (mime == ImageMime::Jpeg)
        .then(|| jpeg_orientation(bytes))
        .flatten();
    let image = orient(resized, orientation);
    let (width, height) = image.dimensions();
    let encoded = webp::Encoder::from_rgb(&image, width, height)
        .encode_simple(false, f32::from(quality))
        .map_err(|_| ThumbError::Encode)?;
    Ok(RenderedCover {
        width,
        height,
        dhash: cached_hash(&encoded)?,
        bytes: encoded.to_vec(),
    })
}

// 统一从最终缓存的 WebP 计算，避免有损编码影响新旧封面比较。
pub(super) fn cached_hash(bytes: &[u8]) -> Result<i64, ThumbError> {
    Ok(dhash(decode_webp(bytes)?))
}

/// 从原页计算与封面相同的 64 位差值哈希。
pub fn page_hash(bytes: &[u8]) -> Result<i64, ThumbError> {
    Ok(dhash(DynamicImage::ImageRgb8(page_rgb(bytes)?)))
}

pub(crate) fn page_rgb(bytes: &[u8]) -> Result<image::RgbImage, ThumbError> {
    let mime = ImageMime::detect(bytes).ok_or(ThumbError::Unsupported)?;
    let image = composite_white(decode(bytes, mime)?);
    let orientation = (mime == ImageMime::Jpeg)
        .then(|| jpeg_orientation(bytes))
        .flatten();
    Ok(orient(image, orientation))
}

pub(crate) fn dhash(image: DynamicImage) -> i64 {
    let gray = image.into_luma8();
    let small = image::imageops::resize(&gray, 9, 8, image::imageops::FilterType::Triangle);
    let mut bits = 0u64;
    for row in small.rows() {
        let mut previous = 0;
        for (x, pixel) in row.enumerate() {
            if x > 0 {
                bits = (bits << 1) | u64::from(previous > pixel[0]);
            }
            previous = pixel[0];
        }
    }
    bits as i64
}
