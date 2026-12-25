mod scan_support;

use benzi_core::{
    db::repo::editions::{EditionFormat, Fingerprint},
    error::ErrorCode,
    pages::{read_page, EditionLocation, EditionSource, ImageMime},
    thumbs::{cover_rev, render_cover},
};
use flate2::{write::DeflateEncoder, Compression};
use image::{DynamicImage, Frame, ImageOutputFormat, Rgb, Rgba, RgbaImage};
use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};
use tempfile::tempdir;

fn encode(image: DynamicImage, format: ImageOutputFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format).unwrap();
    out.into_inner()
}

fn picture(format: ImageOutputFormat) -> Vec<u8> {
    encode(
        DynamicImage::ImageRgb8(image::RgbImage::from_pixel(90, 45, Rgb([200, 15, 20]))),
        format,
    )
}

fn decoded_webp(bytes: &[u8]) -> image::RgbImage {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).unwrap();
    assert!(!decoder.has_alpha());
    let mut rgb = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut rgb).unwrap();
    let (width, height) = decoder.dimensions();
    image::RgbImage::from_raw(width, height, rgb).unwrap()
}

#[test]
fn renders_all_five_formats_and_does_not_enlarge() {
    for format in [
        ImageOutputFormat::Jpeg(95),
        ImageOutputFormat::Png,
        ImageOutputFormat::WebP,
        ImageOutputFormat::Gif,
        ImageOutputFormat::Bmp,
    ] {
        let data = picture(format);
        for (size, dimensions) in [(400, (90, 45)), (30, (30, 15)), (1, (1, 1))] {
            let cover = render_cover(&data, size, 80).unwrap();
            assert_eq!((cover.width, cover.height), dimensions);
            assert_eq!(ImageMime::detect(&cover.bytes), Some(ImageMime::WebP));
            assert_eq!(decoded_webp(&cover.bytes).dimensions(), dimensions);
        }
    }
    let gray = encode(
        DynamicImage::ImageLuma8(image::GrayImage::from_pixel(8, 8, image::Luma([120]))),
        ImageOutputFormat::Jpeg(95),
    );
    let rendered = render_cover(&gray, 400, 80).unwrap();
    let rgb = decoded_webp(&rendered.bytes);
    assert!(rgb[(0, 0)]
        .0
        .iter()
        .all(|channel| (110..=130).contains(channel)));
}

#[test]
fn rotates_exif_composites_white_and_takes_first_gif_frame() {
    let base = picture(ImageOutputFormat::Jpeg(95));
    let exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut jpeg = base[..2].to_vec();
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&(exif.len() as u16 + 2).to_be_bytes());
    jpeg.extend_from_slice(exif);
    jpeg.extend_from_slice(&base[2..]);
    let rotated = render_cover(&jpeg, 400, 80).unwrap();
    assert_eq!((rotated.width, rotated.height), (45, 90));

    let png = encode(
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, 0]))),
        ImageOutputFormat::Png,
    );
    let flattened = render_cover(&png, 400, 80).unwrap();
    let rgb = decoded_webp(&flattened.bytes);
    let center = rgb[(7, 7)].0;
    assert!(center.iter().all(|&channel| channel >= 248), "{center:?}");

    let mut gif = Vec::new();
    image::codecs::gif::GifEncoder::new(&mut gif)
        .encode_frames(
            [[255, 0, 0, 255], [0, 0, 255, 255]]
                .map(|rgba| Frame::new(RgbaImage::from_pixel(16, 16, Rgba(rgba)))),
        )
        .unwrap();
    let first = render_cover(&gif, 400, 80).unwrap();
    let rgb = decoded_webp(&first.bytes);
    let [r, _, b] = rgb[(7, 7)].0;
    assert!(r > 200 && b < 30);
}

#[test]
fn rejects_oversized_and_damaged_images() {
    let mut png = picture(ImageOutputFormat::Png);
    png[16..20].copy_from_slice(&10_001u32.to_be_bytes());
    png[20..24].copy_from_slice(&10_000u32.to_be_bytes());
    let crc = crc32fast::hash(&png[12..29]);
    png[29..33].copy_from_slice(&crc.to_be_bytes());
    assert_eq!(
        render_cover(&png, 400, 80).unwrap_err().code(),
        ErrorCode::UnsupportedFormat
    );
    assert_eq!(
        render_cover(b"\x89PNG\r\n\x1a\n", 400, 80)
            .unwrap_err()
            .code(),
        ErrorCode::CorruptFile
    );
    assert_eq!(
        render_cover(b"invalid", 400, 80).unwrap_err().code(),
        ErrorCode::UnsupportedFormat
    );
}

fn location(path: &Path, format: EditionFormat) -> EditionLocation {
    EditionLocation {
        path: path.into(),
        format,
    }
}

#[test]
fn reads_folder_in_natural_order_by_magic() {
    let temp = tempdir().unwrap();
    let edition = location(temp.path(), EditionFormat::Folder);
    let jpeg = picture(ImageOutputFormat::Jpeg(90));
    fs::write(temp.path().join("page10.jpeg"), b"unsupported").unwrap();
    fs::write(temp.path().join("page2.png"), &jpeg).unwrap();
    fs::write(temp.path().join(".hidden.png"), b"ignored").unwrap();
    let first = read_page(&edition, 0).unwrap();
    assert_eq!(first.mime, ImageMime::Jpeg);
    assert_eq!(first.bytes, jpeg);
    assert_eq!(
        read_page(&edition, 1).unwrap_err().code(),
        ErrorCode::UnsupportedFormat
    );
    assert_eq!(
        read_page(&edition, 2).unwrap_err().code(),
        ErrorCode::NotFound
    );
    fs::OpenOptions::new()
        .write(true)
        .open(temp.path().join("page10.jpeg"))
        .unwrap()
        .set_len(256 * 1024 * 1024 + 1)
        .unwrap();
    assert_eq!(
        read_page(&edition, 1).unwrap_err().code(),
        ErrorCode::CorruptFile
    );
}

#[test]
fn reads_folder_and_cbz_at_long_non_ascii_paths() {
    let temp = tempdir().unwrap();
    let part = "合成あＡ".repeat(12);
    let root = [part.as_str(); 6].join("/");
    let mut source = EditionSource {
        volume_id: benzi_core::jobs::VolumeId(1),
        root_rel_path: root,
        edition_rel_path: "合成版あ".into(),
        format: EditionFormat::Folder,
    };
    let mount = fs::canonicalize(temp.path()).unwrap();
    let root = mount.join(
        source
            .root_rel_path
            .replace('/', std::path::MAIN_SEPARATOR_STR),
    );
    let folder = root.join(&source.edition_rel_path);
    assert!(folder.to_string_lossy().encode_utf16().count() > 260);
    fs::create_dir_all(&folder).unwrap();
    let jpeg = picture(ImageOutputFormat::Jpeg(90));
    fs::write(folder.join("合成页１.jpg"), &jpeg).unwrap();
    let edition = source.resolve(&mount).unwrap();
    assert_eq!(read_page(&edition, 0).unwrap().bytes, jpeg);

    source.edition_rel_path = "合成版あ.cbz".into();
    source.format = EditionFormat::Cbz;
    let archive = scan_support::archive(&[(b"1.jpg", &jpeg)], false);
    fs::write(root.join(&source.edition_rel_path), archive).unwrap();
    let edition = source.resolve(&mount).unwrap();
    assert_eq!(read_page(&edition, 0).unwrap().bytes, jpeg);
}

fn central(bytes: &[u8]) -> usize {
    bytes.len()
        - 22
        - u32::from_le_bytes(bytes[bytes.len() - 10..bytes.len() - 6].try_into().unwrap()) as usize
}

#[test]
fn reads_only_selected_zip_entry_in_both_methods() {
    let temp = tempdir().unwrap();
    let edition = location(&temp.path().join("synthetic.cbz"), EditionFormat::Cbz);
    let jpeg = picture(ImageOutputFormat::Jpeg(90));
    let data = scan_support::archive(
        &[(b"nested/10.jpg", &jpeg), (b"nested/2.jpg", &jpeg)],
        false,
    );
    let mut damaged = data.clone();
    damaged[30 + b"nested/10.jpg".len()] ^= 1;
    fs::write(&edition.path, damaged).unwrap();
    assert_eq!(read_page(&edition, 0).unwrap().bytes, jpeg);
    assert_eq!(
        read_page(&edition, 1).unwrap_err().code(),
        ErrorCode::CorruptFile
    );
    assert_eq!(
        read_page(&edition, 2).unwrap_err().code(),
        ErrorCode::NotFound
    );

    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&jpeg).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut data = scan_support::archive(&[(b"nested/1.jpg", &compressed)], false);
    let at = central(&data);
    data[8..10].copy_from_slice(&8u16.to_le_bytes());
    data[at + 10..at + 12].copy_from_slice(&8u16.to_le_bytes());
    let crc = crc32fast::hash(&jpeg).to_le_bytes();
    data[14..18].copy_from_slice(&crc);
    data[at + 16..at + 20].copy_from_slice(&crc);
    data[22..26].copy_from_slice(&(jpeg.len() as u32).to_le_bytes());
    data[at + 24..at + 28].copy_from_slice(&(jpeg.len() as u32).to_le_bytes());
    fs::write(&edition.path, &data).unwrap();
    assert_eq!(read_page(&edition, 0).unwrap().bytes, jpeg);

    let mut truncated = data.clone();
    truncated[at + 20..at + 24].copy_from_slice(&(compressed.len() as u32 - 1).to_le_bytes());
    fs::write(&edition.path, truncated).unwrap();
    assert_eq!(
        read_page(&edition, 0).unwrap_err().code(),
        ErrorCode::CorruptFile
    );

    let mut oversize = data.clone();
    oversize[at + 24..at + 28].copy_from_slice(&(256u32 * 1024 * 1024 + 1).to_le_bytes());
    fs::write(&edition.path, oversize).unwrap();
    assert_eq!(
        read_page(&edition, 0).unwrap_err().code(),
        ErrorCode::CorruptFile
    );

    data[8..10].copy_from_slice(&12u16.to_le_bytes());
    data[at + 10..at + 12].copy_from_slice(&12u16.to_le_bytes());
    fs::write(&edition.path, data).unwrap();
    assert_eq!(
        read_page(&edition, 0).unwrap_err().code(),
        ErrorCode::UnsupportedFormat
    );
}

#[test]
fn overwritten_zip_uses_only_new_pages_for_cover_cache_and_fingerprint() {
    use benzi_core::{
        fingerprint::{index_fp, zip_fp},
        pages::{read_page_cached, zip_index, CatalogCache},
    };
    let temp = tempdir().unwrap();
    let edition = location(&temp.path().join("sample.cbz"), EditionFormat::Cbz);
    let png = picture(ImageOutputFormat::Png);
    let jpeg = picture(ImageOutputFormat::Jpeg(90));
    let old = scan_support::archive(&[(b"old.png", &[1; 80000]), (b"tail.png", &png)], false);
    for wide in [false, true] {
        let mut small = scan_support::archive(&[(b"10.jpg", &jpeg), (b"2.png", &png)], wide);
        for fallback in [false, true] {
            if fallback {
                let at = small.windows(4).position(|s| s == b"PK\x01\x02").unwrap();
                small[at + 46] ^= 1;
            }
            let mut data = old.clone();
            data[..small.len()].copy_from_slice(&small);
            fs::write(&edition.path, &data).unwrap();
            let index = zip_index(&edition.path).unwrap();
            assert!(index.recovered);
            assert_eq!(index.pages, [1, 0]);
            assert!(!index.central_bytes.is_empty());
            assert_eq!(index_fp(&index), zip_fp(&edition.path).unwrap());
            let cache = CatalogCache::default();
            let cover = read_page_cached(&edition, 0, &cache).unwrap();
            assert_eq!(cover.bytes, png);
            render_cover(&cover.bytes, 400, 80).unwrap();
            assert_eq!(read_page_cached(&edition, 1, &cache).unwrap().bytes, jpeg);
            assert!(read_page_cached(&edition, 2, &cache).is_err());
            assert_eq!(cache.parse_count(), 1);
            assert_eq!(fs::read(&edition.path).unwrap(), data);
        }
    }
}

#[test]
fn cover_rev_known_answers() {
    let fingerprint = Fingerprint {
        bytes: std::array::from_fn(|i| i as u8),
        algorithm: 1,
    };
    let rev_with_fingerprint = cover_rev(Some(fingerprint), 123, -456, 400, 80);
    let rev_with_metadata = cover_rev(None, 123, -456, 400, 80);
    assert_eq!(rev_with_fingerprint, "fabf6183bbcdb579");
    assert_eq!(rev_with_metadata, "38ca772362ca14f4");
    assert_ne!(
        rev_with_fingerprint,
        cover_rev(Some(fingerprint), 123, -456, 400, 81)
    );
    assert_ne!(rev_with_metadata, cover_rev(None, 123, -455, 400, 80));
}
