use image::{
    imageops::{resize, FilterType},
    RgbImage,
};

fn host_of(text: &str) -> Option<String> {
    let (scheme, rest) = text.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

fn match_domain(host: &str, domains: &[&str], suffixes: &[&str]) -> bool {
    domains.contains(&host)
        || suffixes.iter().any(|suffix| {
            host.strip_suffix(suffix).is_some_and(|sub| {
                sub.split('.').all(|part| {
                    !part.is_empty() && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
            })
        })
}

fn allowed(text: &str) -> bool {
    let Some(host) = host_of(text) else {
        return false;
    };
    match_domain(
        &host,
        &[
            "twitter.com",
            "x.com",
            "fantia.jp",
            "marshmallow-qa.com",
            "www.dlsite.com",
            "hitomi.la",
            "www.pixiv.net",
            "www.patreon.com",
            "booth.pm",
            "ci-en.dlsite.com",
        ],
        &[".fanbox.cc", ".booth.pm"],
    )
}

fn is_promo_url(text: &str) -> bool {
    let Some(host) = host_of(text) else {
        return false;
    };
    match_domain(
        &host,
        &[
            "t.me",
            "telegram.me",
            "discord.gg",
            "discord.com",
            "afdian.com",
            "afdian.net",
            "qm.qq.com",
            "jq.qq.com",
            "b23.tv",
            "linktr.ee",
            "lit.link",
            "profcard.info",
            "bit.ly",
            "tinyurl.com",
            "skeb.jp",
            "gumroad.com",
            "subscribestar.adult",
        ],
        &[".t.me", ".telegram.me", ".discord.gg"],
    )
}

pub(super) fn detect(image: &RgbImage) -> bool {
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

// None 表示多档阈值与双极性下都没有可解码内容。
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
    let mut sum = 0u64;
    let luma = image
        .pixels()
        .map(|p| {
            let y = 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]);
            sum += u64::from(y);
            y
        })
        .collect::<Vec<_>>();
    let mean = (sum / (luma.len().max(1) as u64)) as u32;
    let mut thresholds = Vec::with_capacity(4);
    for candidate in [200_000u32, 140_000, 100_000, mean] {
        if thresholds
            .iter()
            .all(|&existing: &u32| existing.abs_diff(candidate) > 8_000)
        {
            thresholds.push(candidate);
        }
    }
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut found = false;
    for threshold in thresholds {
        for inverse in [false, true] {
            let mut prepared = rqrr::PreparedImage::prepare_from_bitmap(width, height, |x, y| {
                (luma[y * width + x] < threshold) ^ inverse
            });
            for grid in prepared.detect_grids() {
                if let Ok((_, text)) = grid.decode() {
                    if is_promo_url(&text) || !allowed(&text) {
                        return Some(true);
                    }
                    found = true;
                }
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
        for y in 0..21 {
            for x in 0..21 {
                if code[(x, y)] == qrcode::Color::Dark {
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

    #[test]
    fn detects_grayscale_promo_qr_and_skips_plain_bw_page() {
        for url in [
            "https://t.me/sample_group",
            "https://discord.gg/sample",
            "https://afdian.com/a/sample",
        ] {
            let code = qrcode::QrCode::new(url).unwrap();
            let side = code.width();
            let scale = 4usize;
            let margin = 16u32;
            let size = (side * scale) as u32 + margin * 2;
            let mut image = RgbImage::from_pixel(size, size, Rgb([240, 240, 240]));
            for y in 0..side {
                for x in 0..side {
                    if code[(x, y)] == qrcode::Color::Dark {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                image.put_pixel(
                                    margin + (x * scale + dx) as u32,
                                    margin + (y * scale + dy) as u32,
                                    Rgb([16, 16, 16]),
                                );
                            }
                        }
                    }
                }
            }
            assert!(is_promo_url(url));
            assert!(detect(&image), "expected grayscale QR ad for {url}");
        }
        // 低对比灰度背景二维码（验证多档自适应二值化）。
        let code = qrcode::QrCode::new("https://t.me/dim_group").unwrap();
        let side = code.width();
        let mut dim = RgbImage::from_pixel(
            (side * 4 + 32) as u32,
            (side * 4 + 32) as u32,
            Rgb([170, 170, 170]),
        );
        for y in 0..side {
            for x in 0..side {
                if code[(x, y)] == qrcode::Color::Dark {
                    for dy in 0..4 {
                        for dx in 0..4 {
                            dim.put_pixel(
                                16 + (x * 4 + dx) as u32,
                                16 + (y * 4 + dy) as u32,
                                Rgb([90, 90, 90]),
                            );
                        }
                    }
                }
            }
        }
        assert!(detect(&dim));
        // 普通无二维码黑白漫画线稿页不应误报。
        let mut page = RgbImage::from_pixel(400, 560, Rgb([250, 250, 250]));
        for y in 20..540 {
            for x in [20u32, 200, 380] {
                page.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        for x in 20..380 {
            for y in [20u32, 280, 540] {
                page.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        assert!(!detect(&page));
    }
}
