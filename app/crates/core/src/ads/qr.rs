use image::{
    imageops::{resize, FilterType},
    RgbImage,
};

fn allowed(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        host.as_str(),
        "twitter.com"
            | "x.com"
            | "fantia.jp"
            | "marshmallow-qa.com"
            | "www.dlsite.com"
            | "hitomi.la"
            | "www.pixiv.net"
            | "www.patreon.com"
            | "booth.pm"
            | "ci-en.dlsite.com"
    ) || [".fanbox.cc", ".booth.pm"].iter().any(|suffix| {
        host.strip_suffix(suffix).is_some_and(|sub| {
            sub.split('.').all(|part| {
                !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        })
    })
}

pub(super) fn detect(image: &RgbImage) -> bool {
    if image
        .pixels()
        .step_by(4)
        .all(|p| p[0] == p[1] && p[1] == p[2])
    {
        return false;
    }
    let (w, h) = image.dimensions();
    let (a, b) = (w / 2, h / 2);
    if let Some(ad) = region(image) {
        return ad;
    }
    for (left, top, width, height) in [
        (a, b, w - a, h - b),
        (0, b, a, h - b),
        (a, 0, w - a, b),
        (0, 0, a, b),
    ] {
        if width < 21 || height < 21 {
            continue;
        }
        // 从原图裁剪，避免整图缩放丢失小二维码的模块。
        let crop = image::imageops::crop_imm(image, left, top, width, height).to_image();
        if region(&crop) == Some(true) {
            return true;
        }
    }
    false
}

// None 表示两个极性都没有可解码内容。
fn region(image: &RgbImage) -> Option<bool> {
    if image.width() < 21 || image.height() < 21 {
        return None;
    }
    let long = image.width().max(image.height());
    let scaled;
    let image = if long > 1600 {
        let scale = |v: u32| ((v as u64 * 1600 / long as u64) as u32).max(1);
        scaled = resize(
            image,
            scale(image.width()),
            scale(image.height()),
            FilterType::Triangle,
        );
        &scaled
    } else {
        image
    };
    let bits = image
        .pixels()
        .map(|p| 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) < 200000)
        .collect::<Vec<_>>();
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut found = false;
    for inverse in [false, true] {
        let mut prepared = rqrr::PreparedImage::prepare_from_bitmap(width, height, |x, y| {
            bits[y * width + x] ^ inverse
        });
        for grid in prepared.detect_grids() {
            if let Ok((_, text)) = grid.decode() {
                if !allowed(&text) {
                    return Some(true);
                }
                found = true;
            }
        }
    }
    found.then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;
    #[test]
    fn quadrant_recovers_small_code_after_whole_image_miss() {
        let code = qrcode::QrCode::new("ad").unwrap();
        let mut image = RgbImage::from_pixel(3200, 160, Rgb([255, 255, 245]));
        for y in 0..42 {
            for x in 0..42 {
                if code[(x / 2, y / 2)] == qrcode::Color::Dark {
                    image.put_pixel(3000 + x as u32, 100 + y as u32, Rgb([0, 0, 0]));
                }
            }
        }
        assert_eq!(region(&image), None);
        assert!(detect(&image));
    }

    #[test]
    fn domains_require_http_and_a_host_boundary() {
        for host in [
            "creator.fanbox.cc",
            "twitter.com",
            "x.com",
            "fantia.jp",
            "marshmallow-qa.com",
            "www.dlsite.com",
            "hitomi.la",
            "www.pixiv.net",
            "www.patreon.com",
            "booth.pm",
            "store.booth.pm",
            "ci-en.dlsite.com",
        ] {
            assert!(allowed(&format!("http://{host}/path")));
            assert!(allowed(&format!("https://{host}?a")));
        }
        for value in [
            "text",
            "https://x.com.test",
            "https://twitter.com@other.test",
            "ftp://x.com",
            "https://notbooth.pm",
        ] {
            assert!(!allowed(value))
        }
    }
}
