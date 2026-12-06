use unicode_normalization::UnicodeNormalization;

/// 拆出方括号内的署名，以及去除尾部范围标记的标题。
pub(super) fn heading(name: &str) -> Option<(String, String)> {
    let name: String = name.nfkc().collect();
    let (credit, title) = name.strip_prefix('[')?.split_once(']')?;
    let credit = credit.trim();
    let mut title = title.trim();
    while let Some(rest) = strip_marker(title) {
        title = rest.trim_end();
    }
    (!credit.is_empty() && !title.is_empty()).then(|| (credit.to_owned(), title.to_owned()))
}

fn strip_marker(title: &str) -> Option<&str> {
    for (open, close) in [('(', ')'), ('[', ']'), ('【', '】'), ('〔', '〕')] {
        if let Some((prefix, marker)) = title.strip_suffix(close).and_then(|s| s.rsplit_once(open))
        {
            if bare_marker(marker.trim()).is_some_and(|rest| rest.trim().is_empty()) {
                return Some(prefix);
            }
        }
    }
    bare_marker(title)
}

fn bare_marker(title: &str) -> Option<&str> {
    if let Some(body) = title.strip_suffix(['巻', '話']) {
        if let Some(prefix) = before_digits(body).and_then(|s| s.strip_suffix('全')) {
            return Some(prefix);
        }
        if let Some(prefix) = range_prefix(body).and_then(|s| s.strip_suffix('第')) {
            return Some(prefix);
        }
    }
    range_prefix(title.strip_suffix('全').unwrap_or(title).trim_end())
        .or_else(|| title.strip_suffix("完結"))
        .or_else(|| title.strip_suffix(['完', '全']))
}

fn range_prefix(text: &str) -> Option<&str> {
    let start = before_digits(text)?.strip_suffix(['-', '~', '〜', '–', '−'])?;
    before_digits(start)
}

fn before_digits(text: &str) -> Option<&str> {
    let text = text.trim_end();
    let prefix = text.trim_end_matches(|ch: char| ch.is_ascii_digit());
    (prefix.len() < text.len()).then(|| prefix.trim_end())
}

fn digit(ch: char) -> Option<u32> {
    ch.to_digit(10).or(match ch {
        '零' | '〇' => Some(0),
        '一' | '壱' => Some(1),
        '二' | '弐' | '两' | '兩' => Some(2),
        '三' | '参' => Some(3),
        '四' => Some(4),
        '五' => Some(5),
        '六' => Some(6),
        '七' => Some(7),
        '八' => Some(8),
        '九' => Some(9),
        _ => None,
    })
}

fn unit(ch: char) -> Option<u32> {
    match ch {
        '十' | '拾' => Some(10),
        '百' => Some(100),
        '千' => Some(1_000),
        '万' | '萬' => Some(10_000),
        _ => None,
    }
}

fn is_number(ch: char) -> bool {
    digit(ch).is_some() || unit(ch).is_some()
}

fn number(text: &str) -> Option<u32> {
    let mut total = 0u32;
    let mut section = 0u32;
    let mut digits: Option<u32> = None;
    for ch in text.chars() {
        if let Some(digit) = digit(ch) {
            digits = Some(digits.unwrap_or(0).checked_mul(10)?.checked_add(digit)?);
        } else {
            let unit = unit(ch)?;
            let value = digits
                .take()
                .unwrap_or(u32::from(section == 0 || unit < 10_000));
            if unit == 10_000 {
                total = total.checked_add(section.checked_add(value)?.checked_mul(unit)?)?;
                section = 0;
            } else {
                section = section.checked_add(value.checked_mul(unit)?)?;
            }
        }
    }
    (!text.is_empty()).then_some(())?;
    total.checked_add(section)?.checked_add(digits.unwrap_or(0))
}

fn number_prefix(text: &str) -> (&str, &str) {
    text.split_at(text.find(|ch| !is_number(ch)).unwrap_or(text.len()))
}

fn marked_number(name: &str) -> Option<u32> {
    name.split('第').skip(1).find_map(|rest| {
        let (digits, suffix) = number_prefix(rest.trim_start());
        suffix
            .trim_start()
            .starts_with(['話', '巻', '章'])
            .then_some(())?;
        number(digits)
    })
}

fn volume_number(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    for (index, marker) in lower.match_indices(['v', '#']) {
        let rest = &lower[index..];
        let digits = if marker == "#" {
            &rest[1..]
        } else {
            if lower[..index].ends_with(|ch: char| ch.is_ascii_alphanumeric()) {
                continue;
            }
            let Some(rest) = rest.strip_prefix("vol") else {
                continue;
            };
            if !rest.starts_with('.') && !rest.starts_with(char::is_whitespace) {
                continue;
            }
            rest.strip_prefix('.').unwrap_or(rest)
        };
        if let Some(value) = number(number_prefix(digits.trim_start()).0) {
            return Some(value);
        }
    }
    None
}

/// 按章节、卷标、分篇、末尾数字的顺序提取本的序号。
pub(super) fn ordinal(name: &str) -> Option<u32> {
    let name: String = name.nfkc().collect();
    let name = name.trim();
    marked_number(name)
        .or_else(|| volume_number(name))
        .or_else(|| {
            let part = name.trim_end_matches([')', ']', '】']);
            if part.ends_with(['上']) || part.ends_with("前編") {
                Some(1)
            } else if part.ends_with(['中']) || part.ends_with("後編") {
                Some(2)
            } else {
                part.ends_with(['下']).then_some(3)
            }
        })
        .or_else(|| number(&name[name.trim_end_matches(is_number).len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_each_range_marker_and_rejects_empty_titles() {
        for marker in [
            "1-8全",
            "1~3",
            "1～3",
            "01-08",
            "全8巻",
            "全8話",
            "第1-3巻",
            "完",
            "全",
            "完結",
            "(1-8)",
            "【全8巻】",
            "（１－８）",
            "【全８巻】",
            "［第１〜３巻］",
            "(完結)",
            "（０１－０８全）　完結",
        ] {
            assert_eq!(
                heading(&format!("［模拟画师］　星轨札记　{marker}")),
                Some(("模拟画师".into(), "星轨札记".into())),
                "{marker}"
            );
            assert!(
                heading(&format!("[模拟画师] {marker}")).is_none(),
                "{marker}"
            );
        }
        assert_eq!(heading("[模拟画师] 星轨札记 08").unwrap().1, "星轨札记 08");
        assert!(heading("[　] 星轨札记").is_none());
    }

    #[test]
    fn extracts_mixed_ordinals_in_priority_order() {
        for (name, expected) in [
            ("星轨 第2話", 2),
            ("星轨 第３巻", 3),
            ("星轨 第十二章", 12),
            ("星轨 Vol.4", 4),
            ("星轨 vol ５", 5),
            ("星轨 ＃６", 6),
            ("星轨（上）", 1),
            ("星轨 中", 2),
            ("星轨 下", 3),
            ("星轨 前編", 1),
            ("星轨 後編", 2),
            ("星轨 7", 7),
            ("星轨 ０８", 8),
            ("星轨 二〇九", 209),
            ("星轨 二百零九", 209),
            ("星轨 Vol.4 第7巻 中 99", 7),
            ("星轨 下 Vol.4 99", 4),
            ("星轨 99 後編", 2),
        ] {
            assert_eq!(ordinal(name), Some(expected), "{name}");
        }
        assert_eq!(ordinal("星轨2短篇"), None);
    }
}
