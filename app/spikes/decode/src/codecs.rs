use std::io::Cursor;
use std::time::Instant;

use anyhow::{anyhow, Context, Result};
use fast_image_resize::{images::Image, images::ImageRef, PixelType, Resizer};
use image::{codecs::jpeg::JpegEncoder, codecs::webp::WebPEncoder, ImageEncoder, RgbaImage};
use serde::Serialize;
use zune_core::{
    bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions, result::DecodingResult,
};

use crate::dataset::{Format, Sample};

pub(crate) const THUMB_EDGE: u32 = 400;
pub(crate) const LARGE_EDGE: u32 = 2560;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    M1,
    M2,
    #[cfg(feature = "native-codecs")]
    M3,
    M4,
    M5Png,
    M5Zune,
}

impl Method {
    pub(crate) const ALL: &[Self] = &[
        Self::M1,
        Self::M2,
        #[cfg(feature = "native-codecs")]
        Self::M3,
        Self::M4,
        Self::M5Png,
        Self::M5Zune,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::M1 => "M1",
            Self::M2 => "M2",
            #[cfg(feature = "native-codecs")]
            Self::M3 => "M3",
            Self::M4 => "M4",
            Self::M5Png => "M5-png",
            Self::M5Zune => "M5-zune-png",
        }
    }

    pub(crate) fn supports(self, format: Format) -> bool {
        match self {
            Self::M1 | Self::M2 => true,
            #[cfg(feature = "native-codecs")]
            Self::M3 => format == Format::Jpeg,
            Self::M4 => format == Format::Jpeg,
            Self::M5Png | Self::M5Zune => format == Format::Png,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Encoding {
    #[cfg(feature = "native-codecs")]
    WebpQuality80,
    WebpLossless,
    JpegQuality90,
}

impl Encoding {
    pub(crate) const THUMB: Self = {
        #[cfg(feature = "native-codecs")]
        {
            Self::WebpQuality80
        }
        #[cfg(not(feature = "native-codecs"))]
        {
            Self::WebpLossless
        }
    };

    pub(crate) const WEBP: &[Self] = &[
        #[cfg(feature = "native-codecs")]
        Self::WebpQuality80,
        Self::WebpLossless,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            #[cfg(feature = "native-codecs")]
            Self::WebpQuality80 => "libwebp-q80",
            Self::WebpLossless => "image-webp-lossless",
            Self::JpegQuality90 => "image-jpeg-q90",
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Timing {
    pub(crate) decode_ms: f64,
    pub(crate) resize_ms: f64,
    pub(crate) encode_ms: f64,
    pub(crate) total_ms: f64,
    pub(crate) encoded_bytes: usize,
}

fn target_dimensions(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let long_side = width.max(height);
    if long_side <= edge {
        return (width, height);
    }
    let fit = |side: u32| {
        let scaled =
            (u64::from(side) * u64::from(edge) + u64::from(long_side / 2)) / u64::from(long_side);
        (scaled as u32).max(1)
    };
    (fit(width), fit(height))
}

fn rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<RgbaImage> {
    RgbaImage::from_raw(width, height, pixels).context("RGBA 缓冲区大小不匹配")
}

fn rgba_from_channels(
    width: u32,
    height: u32,
    bytes: Vec<u8>,
    colorspace: ColorSpace,
) -> Result<RgbaImage> {
    let convert = |components, to_pixel: fn(&[u8]) -> [u8; 4]| {
        bytes.chunks_exact(components).flat_map(to_pixel).collect()
    };
    let bytes = match colorspace {
        ColorSpace::RGBA => bytes,
        ColorSpace::RGB => convert(3, |p| [p[0], p[1], p[2], 255]),
        ColorSpace::Luma => convert(1, |p| [p[0], p[0], p[0], 255]),
        ColorSpace::LumaA => convert(2, |p| [p[0], p[0], p[0], p[1]]),
        _ => return Err(anyhow!("解码器返回了不支持的像素布局")),
    };
    rgba(width, height, bytes)
}

#[cfg(feature = "native-codecs")]
fn decode_turbojpeg(bytes: &[u8], target_edge: u32) -> Result<RgbaImage> {
    use turbojpeg::{Decompressor, PixelFormat, ScalingFactor};

    let mut decoder = Decompressor::new()?;
    let header = decoder.read_header(bytes)?;
    let edge = header.width.max(header.height);
    let factor = [
        ScalingFactor::ONE_EIGHTH,
        ScalingFactor::ONE_QUARTER,
        ScalingFactor::ONE_HALF,
    ]
    .into_iter()
    .find(|factor| factor.scale(edge) >= target_edge as usize)
    .unwrap_or(ScalingFactor::ONE);
    decoder.set_scaling_factor(factor)?;
    let header = header.scaled(factor);
    let pitch = header.width * 4;
    let mut output = turbojpeg::Image {
        pixels: vec![0; pitch * header.height],
        width: header.width,
        height: header.height,
        pitch,
        format: PixelFormat::RGBA,
    };
    decoder.decompress(bytes, output.as_deref_mut())?;
    rgba(
        u32::try_from(header.width)?,
        u32::try_from(header.height)?,
        output.pixels,
    )
}

fn decode_zune_jpeg(bytes: &[u8], sample: &Sample) -> Result<RgbaImage> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let pixels = decoder.decode().map_err(|error| anyhow!("{error:?}"))?;
    rgba_from_channels(
        sample.width_px,
        sample.height_px,
        pixels,
        decoder.output_colorspace().context("缺少 JPEG 像素布局")?,
    )
}

fn decode_png(bytes: &[u8]) -> Result<RgbaImage> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().context("PNG 输出过大")?];
    let info = reader.next_frame(&mut pixels)?;
    pixels.truncate(info.buffer_size());
    let colorspace = match info.color_type {
        png::ColorType::Rgb => ColorSpace::RGB,
        png::ColorType::Rgba => ColorSpace::RGBA,
        png::ColorType::Grayscale => ColorSpace::Luma,
        png::ColorType::GrayscaleAlpha => ColorSpace::LumaA,
        png::ColorType::Indexed => return Err(anyhow!("PNG 调色板未展开")),
    };
    rgba_from_channels(info.width, info.height, pixels, colorspace)
}

fn decode_zune_png(bytes: &[u8], sample: &Sample) -> Result<RgbaImage> {
    let mut decoder = zune_png::PngDecoder::new(ZCursor::new(bytes));
    let pixels = match decoder.decode().map_err(|error| anyhow!("{error:?}"))? {
        DecodingResult::U8(pixels) => pixels,
        DecodingResult::U16(pixels) => pixels.into_iter().map(|value| (value >> 8) as u8).collect(),
        _ => return Err(anyhow!("zune-png 返回了不支持的位深")),
    };
    rgba_from_channels(
        sample.width_px,
        sample.height_px,
        pixels,
        decoder.colorspace().context("缺少 PNG 像素布局")?,
    )
}

fn decode(method: Method, sample: &Sample, bytes: &[u8], _edge: u32) -> Result<RgbaImage> {
    match method {
        Method::M1 | Method::M2 => Ok(image::load_from_memory_with_format(
            bytes,
            sample.format.image_format(),
        )?
        .into_rgba8()),
        #[cfg(feature = "native-codecs")]
        Method::M3 => decode_turbojpeg(bytes, _edge),
        Method::M4 => decode_zune_jpeg(bytes, sample),
        Method::M5Png => decode_png(bytes),
        Method::M5Zune => decode_zune_png(bytes, sample),
    }
}

fn resize(method: Method, source: RgbaImage, width: u32, height: u32) -> Result<RgbaImage> {
    if source.dimensions() == (width, height) {
        return Ok(source);
    }
    if method == Method::M1 {
        return Ok(image::imageops::resize(
            &source,
            width,
            height,
            image::imageops::FilterType::Lanczos3,
        ));
    }
    let source = ImageRef::new(
        source.width(),
        source.height(),
        source.as_raw(),
        PixelType::U8x4,
    )?;
    let mut output = Image::new(width, height, PixelType::U8x4);
    // FIR 默认使用 Lanczos3，并在缩放前后处理预乘 alpha。
    Resizer::new().resize(&source, &mut output, None)?;
    rgba(width, height, output.into_vec())
}

pub(crate) fn thumbnail_pixels(
    method: Method,
    sample: &Sample,
    bytes: &[u8],
    edge: u32,
) -> Result<RgbaImage> {
    let (width, height) = target_dimensions(sample.width_px, sample.height_px, edge);
    resize(method, decode(method, sample, bytes, edge)?, width, height)
}

pub(crate) fn encode(encoding: Encoding, image: &RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    match encoding {
        #[cfg(feature = "native-codecs")]
        Encoding::WebpQuality80 => {
            let encoded = webp::Encoder::from_rgba(image, image.width(), image.height())
                .encode_simple(false, 80.0)
                .map_err(|error| anyhow!("libwebp 编码失败 {error:?}"))?;
            return Ok(encoded.to_vec());
        }
        Encoding::WebpLossless => WebPEncoder::new_lossless(&mut bytes).write_image(
            image,
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )?,
        Encoding::JpegQuality90 => {
            let rgb: image::RgbImage =
                image::ImageBuffer::from_fn(image.width(), image.height(), |x, y| {
                    let [red, green, blue, alpha] = image.get_pixel(x, y).0.map(u32::from);
                    let blend =
                        |channel| ((channel * alpha + 255 * (255 - alpha) + 127) / 255) as u8;
                    image::Rgb([blend(red), blend(green), blend(blue)])
                });
            JpegEncoder::new_with_quality(&mut bytes, 90).encode_image(&rgb)?;
        }
    }
    Ok(bytes)
}

pub(crate) fn measure(
    method: Method,
    sample: &Sample,
    bytes: &[u8],
    edge: u32,
    encoding: Encoding,
) -> Result<Timing> {
    let (width, height) = target_dimensions(sample.width_px, sample.height_px, edge);
    let start = Instant::now();
    let decoded = decode(method, sample, bytes, edge)?;
    let decoded_at = Instant::now();
    let resized = resize(method, decoded, width, height)?;
    let resized_at = Instant::now();
    let output = encode(encoding, &resized)?;
    let done_at = Instant::now();
    Ok(Timing {
        decode_ms: (decoded_at - start).as_secs_f64() * 1000.0,
        resize_ms: (resized_at - decoded_at).as_secs_f64() * 1000.0,
        encode_ms: (done_at - resized_at).as_secs_f64() * 1000.0,
        total_ms: (done_at - start).as_secs_f64() * 1000.0,
        encoded_bytes: output.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_aspect_ratio_and_never_upscales() {
        assert_eq!(target_dimensions(9000, 3000, 400), (400, 133));
        assert_eq!(target_dimensions(3000, 9000, 2560), (853, 2560));
        assert_eq!(target_dimensions(2, 9000, 400), (1, 400));
        assert_eq!(target_dimensions(10, 12, 400), (10, 12));
    }
}
