//! 标题片假名注音。词表按 UTF-8 字节序排列，索引只保存原文偏移。
use flate2::read::GzDecoder;
use std::{collections::HashMap, io::Read, sync::OnceLock};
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
        // 仅补充读音和复数形式明确的常用词，避免把任意尾「ズ」当作复数。
        match key {
            "ガールズ" => return Some("girls"),
            "ボーイズ" => return Some("boys"),
            "アイドルズ" => return Some("idols"),
            "フレンズ" => return Some("friends"),
            "シスターズ" => return Some("sisters"),
            "モンスターズ" => return Some("monsters"),
            "ドールズ" => return Some("dolls"),
            _ => {}
        }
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

fn dictionary() -> &'static Dictionary {
    static DICT: OnceLock<Dictionary> = OnceLock::new();
    DICT.get_or_init(|| Dictionary::load().unwrap_or_default())
}

fn proper_name(key: &str) -> Option<&'static str> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        #[derive(serde::Deserialize, Default)]
        struct Titles {
            aliases: HashMap<String, Vec<String>>,
        }
        let titles: Titles =
            serde_json::from_str(include_str!("../../../dictionaries/ip.json")).unwrap_or_default();
        let mut names = HashMap::new();
        for (title, aliases) in titles.aliases {
            let short = title
                .strip_prefix("The Idolmaster ")
                .unwrap_or(&title)
                .trim_end_matches('!');
            let short = short.split(": ").next().unwrap_or(short);
            if short.chars().count() > 32 {
                continue;
            }
            for alias in aliases {
                for part in alias.split_whitespace() {
                    if part.chars().filter(|&c| c != '・').count() < 3
                        || !part.chars().all(|c| matches!(c, 'ァ'..='ヺ' | 'ー' | '・'))
                        || (part != alias
                            && (part.chars().count() < 5 || part == "アイドルマスター"))
                    {
                        continue;
                    }
                    // 不把多个作品共有的片段随意指向其中之一。
                    let entry = names
                        .entry(part.to_owned())
                        .or_insert_with(|| short.to_owned());
                    if entry != short {
                        entry.clear();
                    }
                }
            }
        }
        for (word, name) in [
            ("アズレン", "Azur Lane"),
            ("ブルアカ", "Blue Archive"),
            ("グラブル", "Granblue Fantasy"),
            ("デレマス", "Cinderella Girls"),
            ("シャニマス", "Shiny Colors"),
            ("ミリマス", "Million Live"),
            ("ガルパン", "Girls und Panzer"),
            ("コノスバ", "KonoSuba"),
        ] {
            names.insert(word.into(), name.into());
        }
        names
    });
    names.get(key).filter(|s| !s.is_empty()).map(String::as_str)
}

// 按英文逐词验证边界，不能用最长匹配（如「シンデレラガール」会吞掉下一词）。
fn aligned<'a>(raw: &'a str, words: &[&str]) -> Option<Vec<&'a str>> {
    let dict = dictionary();
    let mut rest = raw;
    let mut parts = Vec::new();
    for word in words {
        let mut key = String::new();
        let mut chars = rest.char_indices().peekable();
        let mut end = None;
        while let Some((_, c)) = chars.next() {
            let mark = chars.next_if(|(_, m)| matches!(m, 'ﾞ' | 'ﾟ')).map(|(_, m)| m);
            key.extend(std::iter::once(c).chain(mark).nfkc());
            if key.len() > dict.longest {
                break;
            }
            let meaning = match key.as_str() {
                "グランブルー" => Some("Granblue"),
                _ => dict.lookup(&key),
            };
            if meaning.is_some_and(|g| g.eq_ignore_ascii_case(word)) {
                // マスタ、マスター 都能匹配 master，保留最长的同义写法。
                end = Some(chars.peek().map_or(rest.len(), |(i, _)| *i));
            }
        }
        let (part, tail) = rest.split_at(end?);
        parts.push(part);
        rest = tail;
    }
    rest.is_empty().then_some(parts)
}

fn translated(raw: &str, gloss: &str, out: &mut Vec<Segment>) {
    let words: Vec<_> = gloss.split_whitespace().collect();
    if words.len() >= 2 && raw.chars().count() >= 6 && !raw.contains(['・', '･']) {
        if let Some(parts) = aligned(raw, &words) {
            for (part, word) in parts.into_iter().zip(words) {
                push(out, part, Some(word));
            }
            return;
        }
    }
    push(out, raw, Some(gloss));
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
    let dict = dictionary();
    if let Some(word) = dict.lookup(&key) {
        return translated(raw, word, out);
    }
    if raw.contains(['・', '･']) {
        for part in raw.split_inclusive(['・', '･']) {
            let stem = part.trim_end_matches(['・', '･']);
            annotate_run(stem, out);
            push(out, &part[stem.len()..], None);
        }
        return;
    }
    if offsets.len() <= 4 {
        return push(out, raw, None);
    }
    offsets.push((raw.len(), key.len()));
    let mut i = 0;
    while i + 1 < offsets.len() {
        let limit = (i + dict.longest / 3).min(offsets.len() - 1);
        let hit = (i + 3..=limit).rev().find_map(|j| {
            let part = &key[offsets[i].1..offsets[j].1];
            dict.lookup(part).map(|word| (j, word))
        });
        let Some((j, word)) = hit else {
            push(out, &raw[offsets[i].0..offsets[i + 1].0], None);
            i += 1;
            continue;
        };
        push(out, &raw[offsets[i].0..offsets[j].0], Some(word));
        i = j;
    }
}

/// 查找片假名释义，保留所有原文。首次调用会同步载入词表，调用方应在后台执行。
pub fn annotate(text: &str) -> Vec<Segment> {
    scan(text, None)
}

/// 专名优先，其余整串交给回调。未查到时保留原文，不用离线分词占位。
pub fn annotate_with(text: &str, mut lookup: impl FnMut(&str) -> Option<String>) -> Vec<Segment> {
    scan(text, Some(&mut lookup))
}

type Lookup<'a> = &'a mut dyn FnMut(&str) -> Option<String>;

fn scan(text: &str, mut lookup: Option<Lookup<'_>>) -> Vec<Segment> {
    let mut visit = |raw: &str, out: &mut Vec<Segment>| {
        if !raw.is_empty() {
            let key: String = raw.nfkc().collect();
            if key.chars().filter(|&c| c != '・').nth(1).is_some() {
                if let Some(name) = proper_name(&key) {
                    return translated(raw, name, out);
                }
                if let Some(query) = lookup.as_mut() {
                    return match query(&key) {
                        Some(gloss) => translated(raw, &gloss, out),
                        None => push(out, raw, None),
                    };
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
    fn partial_matches_keep_long_words() {
        check(
            "メイドコーヒー",
            &[("メイド", "maid"), ("コーヒー", "coffee")],
        );
        check(
            "コーヒーブレイクメイド",
            &[("コーヒーブレイク", "coffee break"), ("メイド", "maid")],
        );
        check(
            "メイドコーヒーヺ",
            &[("メイド", "maid"), ("コーヒー", "coffee")],
        );
        check("ゴブリンエロガキ", &[("ゴブリン", "goblin")]);
        check("ア", &[]);
        // 和语词只是用片假名书写（植物名、人名常撞上），不注音。
        check("カリン", &[]);
        check("ザコ", &[]);
        check("カリカリヽヾ", &[("カリカリ", "crisp")]);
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
    fn names_and_alignment() {
        for (raw, name) in [
            ("ブルアカ", "Blue Archive"),
            ("アズレン", "Azur Lane"),
            ("アークナイツ", "Arknights"),
            ("デレマス", "Cinderella Girls"),
        ] {
            check(raw, &[(raw, name)]);
            assert_eq!(
                annotate_with(raw, |_| panic!("专名不应联网")),
                annotate(raw)
            );
        }
        check(
            "グランブルーファンタジー",
            &[("グランブルー", "Granblue"), ("ファンタジー", "Fantasy")],
        );
        check(
            "シンデレラガールズ",
            &[("シンデレラ", "Cinderella"), ("ガールズ", "Girls")],
        );
        check("ガールズ", &[("ガールズ", "girls")]);
        check("アイドルズ", &[("アイドルズ", "idols")]);
        check("アカブル", &[]);
        check(
            "ゴブリンヺメイド",
            &[("ゴブリン", "goblin"), ("メイド", "maid")],
        );
        for (a, b, x, y) in [
            ("アイドル", "マスター", "idol", "master"),
            ("ポータル", "サイト", "Portal", "site"),
            ("ﾎﾟｰﾀﾙ", "ｻｲﾄ", "Portal", "site"),
            ("シンデレラ", "ガールズ", "cinderella", "girls"),
        ] {
            let mut out = Vec::new();
            translated(&format!("{a}{b}"), &format!("{x} {y}"), &mut out);
            assert_eq!(
                out,
                [(a, x), (b, y)].map(|(text, g)| Segment {
                    text: text.into(),
                    gloss: Some(g.into())
                })
            );
        }
        assert_eq!(
            annotate_with("ポータルサイト", |_| Some("other phrase".into())).len(),
            1
        );
    }

    #[test]
    fn default_source() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE settings(key TEXT,value TEXT)")
            .unwrap();
        let s = cache::settings(&conn).unwrap();
        assert!(!s.enabled && s.google);
        for (source, google) in [("dictionary", false), ("google", true)] {
            conn.execute("DELETE FROM settings", []).unwrap();
            conn.execute(
                "INSERT INTO settings VALUES ('gloss.source',?1)",
                [format!(r#""{source}""#)],
            )
            .unwrap();
            assert_eq!(cache::settings(&conn).unwrap().google, google);
        }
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
