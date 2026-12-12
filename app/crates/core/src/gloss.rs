//! 标题片假名注音。词表按 UTF-8 字节序排列，索引只保存原文偏移。
use flate2::read::GzDecoder;
use std::{io::Read, sync::OnceLock};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub gloss: Option<String>,
}

#[derive(Default)]
struct Dictionary {
    data: String,
    // 词首、制表符和行末。
    rows: Vec<(usize, usize, usize)>,
    longest: usize,
}

impl Dictionary {
    fn load() -> std::io::Result<Self> {
        let bytes = include_bytes!("../resources/katakana_en.tsv.gz");
        let mut data = String::with_capacity(2_500_000);
        GzDecoder::new(bytes.as_slice()).read_to_string(&mut data)?;
        let mut rows = Vec::with_capacity(72_000);
        let mut start = 0;
        let mut longest = 0;
        for line in data.lines() {
            if let Some(len) = line.find('\t') {
                rows.push((start, start + len, start + line.len()));
                longest = longest.max(len);
            }
            start += line.len() + 1;
        }
        Ok(Self {
            data,
            rows,
            longest,
        })
    }

    fn lookup(&self, key: &str) -> Option<&str> {
        if key.len() > self.longest || key.chars().nth(1).is_none() {
            return None;
        }
        let i = self
            .rows
            .binary_search_by(|&(start, tab, _)| self.data[start..tab].cmp(key))
            .ok()?;
        let (_, tab, end) = self.rows[i];
        Some(&self.data[tab + 1..end])
    }
}

fn push(out: &mut Vec<Segment>, text: &str, gloss: Option<&str>) {
    if text.is_empty() {
        return;
    }
    if gloss.is_none() {
        if let Some(last) = out.last_mut().filter(|s| s.gloss.is_none()) {
            last.text.push_str(text);
            return;
        }
    }
    out.push(Segment {
        text: text.into(),
        gloss: gloss.map(String::from),
    });
}

fn annotate_run(raw: &str, out: &mut Vec<Segment>) {
    // 每个假名保留原文起点，半角浊音和半浊音与前一个假名一起转换。
    let mut offsets = Vec::new();
    let mut key = String::new();
    let mut chars = raw.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '・' | '･') {
            continue;
        }
        offsets.push((i, key.len()));
        if matches!(c, 'ｦ'..='ﾝ') {
            if let Some((_, mark)) = chars.next_if(|(_, m)| matches!(m, 'ﾞ' | 'ﾟ')) {
                key.extend([c, mark].into_iter().nfkc());
            } else {
                key.extend(std::iter::once(c).nfkc());
            }
        } else {
            key.push(c);
        }
    }
    if offsets.len() < 2 {
        return push(out, raw, None);
    }
    static DICT: OnceLock<Dictionary> = OnceLock::new();
    let dict = DICT.get_or_init(|| Dictionary::load().unwrap_or_default());
    if let Some(word) = dict.lookup(&key) {
        return push(out, raw, Some(word));
    }
    if raw.contains(['・', '･']) {
        for part in raw.split_inclusive(['・', '･']) {
            let stem = part.trim_end_matches(['・', '･']);
            annotate_run(stem, out);
            push(out, &part[stem.len()..], None);
        }
        return;
    }
    offsets.push((raw.len(), key.len()));
    let checkpoint = out.len();
    let mut i = 0;
    while i + 1 < offsets.len() {
        let limit = (i + dict.longest / 3).min(offsets.len() - 1);
        let hit = (i + 2..=limit).rev().find_map(|j| {
            dict.lookup(&key[offsets[i].1..offsets[j].1])
                .map(|word| (j, word))
        });
        let Some((j, word)) = hit else {
            out.truncate(checkpoint);
            return push(out, raw, None);
        };
        push(out, &raw[offsets[i].0..offsets[j].0], Some(word));
        i = j;
    }
}

/// 查找片假名释义，保留所有原文。首次调用会同步载入词表，调用方应在后台执行。
pub fn annotate(text: &str) -> Vec<Segment> {
    annotate_with(text, |_| None)
}

/// 在本地分词前优先查整串释义。回调仅收到转换为全角的片假名词。
pub fn annotate_with(text: &str, mut lookup: impl FnMut(&str) -> Option<String>) -> Vec<Segment> {
    let mut visit = |raw: &str, out: &mut Vec<Segment>| {
        if !raw.is_empty() {
            let key: String = raw.nfkc().collect();
            if key.chars().filter(|&c| c != '・').nth(1).is_some() {
                if let Some(gloss) = lookup(&key) {
                    return push(out, raw, Some(&gloss));
                }
            }
            annotate_run(raw, out);
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut end = 0;
    let mut after_halfwidth = false;
    for (i, c) in text.char_indices() {
        if matches!(c, 'ァ'..='ヺ' | 'ー' | 'ヽ' | 'ヾ' | 'ｦ'..='ﾝ')
            || (matches!(c, 'ﾞ' | 'ﾟ') && after_halfwidth)
        {
            if start == end && start < i {
                push(&mut out, &text[start..i], None);
                start = i;
            }
            end = i + c.len_utf8();
        } else if !matches!(c, '・' | '･') {
            visit(&text[start..end], &mut out);
            push(&mut out, &text[end..i + c.len_utf8()], None);
            start = i + c.len_utf8();
            end = start;
        }
        after_halfwidth = matches!(c, 'ｦ'..='ﾝ');
    }
    visit(&text[start..end], &mut out);
    push(&mut out, &text[end..], None);
    out
}

pub mod cache;

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: &str, expected: &[(&str, &str)]) {
        let parts = annotate(input);
        assert_eq!(
            parts.iter().map(|s| s.text.as_str()).collect::<String>(),
            input
        );
        let hits: Vec<_> = parts
            .iter()
            .filter_map(|s| Some((s.text.as_str(), s.gloss.as_deref()?)))
            .collect();
        assert_eq!(hits, expected);
    }

    #[test]
    fn whole_and_separated() {
        check("・カリカリ・", &[("カリカリ", "crisp")]);
        check("ｺｰﾋｰ･ﾌﾞﾚｲｸ", &[("ｺｰﾋｰ･ﾌﾞﾚｲｸ", "coffee break")]);
        check("カリカリ", &[("カリカリ", "crisp")]);
        check(
            "コーヒー・ブレイク",
            &[("コーヒー・ブレイク", "coffee break")],
        );
        check(
            "・メイド・コーヒー・ヺ・",
            &[("メイド", "maid"), ("コーヒー", "coffee")],
        );
    }

    #[test]
    fn complete_prefixes_only() {
        check(
            "メイドコーヒー",
            &[("メイド", "maid"), ("コーヒー", "coffee")],
        );
        check(
            "コーヒーブレイクメイド",
            &[("コーヒーブレイク", "coffee break"), ("メイド", "maid")],
        );
        check("メイドコーヒーヺ", &[]);
        check("ア", &[]);
        // 和语词只是用片假名书写（植物名、人名常撞上），不注音。
        check("カリン", &[]);
        check("ザコ", &[]);
        check("カリカリヽヾ", &[]);
    }

    #[test]
    fn original_spelling() {
        check(
            "メイドﾞカリカリﾟ",
            &[("メイド", "maid"), ("カリカリ", "crisp")],
        );
        check(
            "第一話（ｹﾞｰﾑﾒｲﾄﾞ）とカリカリABC",
            &[("ｹﾞｰﾑ", "game"), ("ﾒｲﾄﾞ", "maid"), ("カリカリ", "crisp")],
        );
    }

    #[test]
    fn dictionary_load() {
        for _ in 0..5 {
            let start = std::time::Instant::now();
            let dict = Dictionary::load().unwrap();
            let elapsed = start.elapsed();
            let bytes = dict.data.capacity()
                + dict.rows.capacity() * std::mem::size_of::<(usize, usize, usize)>();
            println!("load={elapsed:?} heap={bytes} rows={}", dict.rows.len());
            assert!(dict.rows.len() > 60000);
            assert!(dict.rows.windows(2).all(|pair| {
                let [(a, b, _), (c, d, _)] = pair else {
                    return false;
                };
                dict.data[*a..*b] < dict.data[*c..*d]
            }));
        }
    }
}
