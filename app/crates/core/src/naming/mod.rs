//! 版本名解析、标题关键词与自动标签建议。
pub(crate) mod dictionary;
pub use dictionary::IpNames;
pub(crate) mod groups;
mod segments;

pub use dictionary::content_tags;
pub(crate) use dictionary::is_folder_event;

use crate::db::repo::tags::TagNamespace;
use dictionary::{CONTENT, FILENAME, IP};
use segments::{Kind, Original};
use unicode_normalization::UnicodeNormalization;

/// 从单个版本名拆出的结构字段。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedName {
    pub event: Option<String>,
    pub circle: Option<String>,
    pub authors: Vec<String>,
    pub title: String,
    pub parody: Option<String>,
    pub magazine: Option<String>,
    pub languages: Vec<String>,
    pub groups: Vec<String>,
    pub attributes: Vec<String>,
    pub personal: Option<String>,
    /// 未识别的非空片段，保留原文。
    pub unknown: Vec<String>,
    /// 解析时发现括号残缺或需要补空格。
    pub tolerant: bool,
}

/// 建议来自文件名结构或标题关键词。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Filename,
    Title,
    Online,
    Local,
}

impl Origin {
    /// 返回建议表中使用的来源值。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Filename => "filename",
            Self::Online => "online",
            Self::Local => "local",
            Self::Title => "title",
        }
    }
}

/// 单条待确认的标签建议。
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub namespace: TagNamespace,
    pub name: String,
    pub confidence: f32,
    pub origin: Origin,
}

/// 返回内置词典的合计修订号。
pub fn dictionary_version() -> u32 {
    // 原作初版与文件名词典第 4 版一起发布，共用本轮的修订增量。
    FILENAME.version + CONTENT.version + IP.version.saturating_sub(1)
}

/// 返回忽略空白及文件名中常被替换的标点的原作比较键。
pub fn ip_key(name: &str) -> String {
    let name = decode_ip(name);
    let compact: String = name
        .nfkc()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(ch, '_' | '・' | '-' | ':' | '/' | '!' | '.' | '。' | '☆')
        })
        .collect();
    compact.to_lowercase()
}

/// 返回附录 B 中原作写法的规范名。
pub fn canonical_ip(name: &str) -> Option<&'static str> {
    IP.names.get(&ip_key(name)).map(String::as_str)
}

pub(crate) fn local_language(name: &str) -> Option<&'static str> {
    FILENAME.local_language(name.nfkc().collect::<String>().trim())
}

pub(crate) fn synonyms(namespace: TagNamespace, canonical: &str) -> &[String] {
    if namespace == TagNamespace::Content {
        return CONTENT
            .synonyms
            .get(canonical)
            .map(Vec::as_slice)
            .unwrap_or_default();
    }
    FILENAME.synonyms(namespace, canonical).unwrap_or_default()
}

pub(crate) fn canonical_tag(namespace: TagNamespace, name: &str) -> Option<&str> {
    match namespace {
        TagNamespace::Ip => canonical_ip(name),
        TagNamespace::Language | TagNamespace::Attribute => {
            let folded: String = name.nfkc().collect();
            match namespace {
                TagNamespace::Language => FILENAME.language(folded.trim()),
                _ => FILENAME.attribute(folded.trim()),
            }
        }
        _ => None,
    }
}

fn decode_ip(name: &str) -> std::borrow::Cow<'_, str> {
    if name.contains('%') {
        name.replace("%3A", ":")
            .replace("%3a", ":")
            .replace("%2F", "/")
            .replace("%2f", "/")
            .replace("%3F", "?")
            .replace("%3f", "?")
            .into()
    } else {
        name.into()
    }
}

pub(crate) fn author_pair(name: &str) -> Option<(&str, &str)> {
    let (circle, author) = name
        .strip_suffix([')', '）', '﹚', '⁾', '₎'])?
        .rsplit_once(['(', '（', '﹙', '⁽', '₍'])?;
    trimmed_pair(circle, author)
}

fn trimmed_pair<'a>(circle: &'a str, author: &'a str) -> Option<(&'a str, &'a str)> {
    let pair = (circle.trim(), author.trim());
    (!pair.0.is_empty() && !pair.1.is_empty()).then_some(pair)
}

pub(crate) fn before_ascii_digits(text: &str) -> Option<&str> {
    let text = text.trim_end();
    let prefix = text.trim_end_matches(|ch: char| ch.is_ascii_digit());
    (prefix.len() < text.len()).then(|| prefix.trim_end())
}

fn personal_mark(text: &str) -> bool {
    text.chars().count() <= 6
        && text.chars().all(|ch| {
            matches!(ch, '々' | '〆' | '〇' | 'ぁ'..='ゖ' | 'ゝ'..='ゟ' | 'ァ'..='ヺ' | 'ー'..='ヿ'
                | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{20000}'..='\u{323af}')
        })
}

fn push_unique(values: &mut Vec<String>, text: &str) {
    if !values.iter().any(|value| value == text) {
        values.push(text.to_owned());
    }
}

type Metadata<'a> = dyn FnMut(TagNamespace, &str, &str, f32) + 'a;

fn machine_translation(parsed: &mut ParsedName, text: &str, emit: &mut Metadata<'_>) -> bool {
    let Some(group) = ["機翻", "机翻", "渣翻"]
        .into_iter()
        .find_map(|suffix| text.strip_suffix(suffix))
    else {
        return false;
    };
    push_unique(&mut parsed.attributes, "机翻");
    emit(TagNamespace::Attribute, text, "机翻", 0.9);
    if !group
        .to_ascii_lowercase()
        .replace("ai", "")
        .trim()
        .is_empty()
    {
        push_unique(&mut parsed.groups, text);
    }
    true
}

fn take_metadata(parsed: &mut ParsedName, text: &str, emit: &mut Metadata<'_>) -> bool {
    if let Some(language) = FILENAME.language(text) {
        push_unique(&mut parsed.languages, language);
        emit(TagNamespace::Language, text, language, 0.9);
    } else if let Some(attribute) = FILENAME.attribute(text) {
        push_unique(&mut parsed.attributes, attribute);
        emit(TagNamespace::Attribute, text, attribute, 0.9);
    } else if FILENAME.is_group(text) {
        push_unique(&mut parsed.groups, text);
    } else {
        return machine_translation(parsed, text, emit);
    }
    true
}

fn is_title_part(text: &str) -> bool {
    matches!(
        text,
        "前編"
            | "中編"
            | "後編"
            | "前篇"
            | "中篇"
            | "后篇"
            | "後篇"
            | "上"
            | "中"
            | "下"
            | "完結編"
            | "完结篇"
            | "完"
    ) || text
        .strip_prefix('第')
        .and_then(|stem| stem.strip_suffix(['話', '话']))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

fn is_numbered_part(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    digits(text)
        || text
            .split_once(['-', '~'])
            .is_some_and(|(first, last)| digits(first.trim()) && digits(last.trim()))
}

fn append_title_parts(
    name: &str,
    original: &Original<'_>,
    title: &mut String,
    mut end: usize,
) -> usize {
    loop {
        let start = name.len() - name[end..].trim_start().len();
        if start == name.len() {
            break;
        }
        let segment = segments::next(name, start);
        let text = name[segment.body.clone()].trim();
        let is_part = match segment.kind {
            Kind::Round => is_numbered_part(text) || is_title_part(text),
            Kind::Square | Kind::Corner => is_title_part(text),
            _ => false,
        };
        if segment.malformed || !is_part {
            break;
        }
        // 贴着标题的圆括号仍沿用原有空格规则，在主循环中处理。
        if matches!(segment.kind, Kind::Round) && segment.tolerant(name, start) {
            break;
        }
        title.push_str(&name[end..start]);
        title.push_str(original.bracketed(start, &segment));
        end = segment.end;
    }
    title.truncate(title.trim_end().len());
    end
}

fn split_filename_credit(text: &str, tolerant: bool) -> Option<(&str, &str)> {
    if let Some(body) = text.strip_suffix(')') {
        let mut depth = 0_usize;
        let open = body.char_indices().rev().find_map(|(index, ch)| match ch {
            '(' if depth == 0 => Some(index),
            '(' => {
                depth -= 1;
                None
            }
            ')' => {
                depth += 1;
                None
            }
            _ => None,
        });
        open.map(|index| (&body[..index], &body[index + 1..]))
    } else if tolerant {
        text.split_once('(')
    } else {
        None
    }
}

fn is_date_or_number(text: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if digits(text) {
        return true;
    }
    let mut parts = text
        .trim_end_matches(['月', '日'])
        .split(['.', '-', '/', '年', '月']);
    let (Some(year), Some(month)) = (parts.next(), parts.next()) else {
        return false;
    };
    let component = |part: &str, max: u8| {
        part.len() <= 2
            && digits(part)
            && part
                .parse::<u8>()
                .is_ok_and(|value| (1..=max).contains(&value))
    };
    year.len() == 4
        && digits(year)
        && component(month, 12)
        && parts.next().is_none_or(|day| component(day, 31))
        && parts.next().is_none()
}

fn take_credit(parsed: &mut ParsedName, text: &str, tolerant: bool) -> bool {
    if is_date_or_number(text) {
        return false;
    }
    let pair = split_filename_credit(text, tolerant)
        .filter(|(circle, authors)| trimmed_pair(circle, authors).is_some());
    let authors = pair.map_or(text, |(_, authors)| authors);
    for author in authors
        .split(['、', ',', '&', '×'])
        .map(str::trim)
        .filter(|author| !author.is_empty())
    {
        push_unique(&mut parsed.authors, author);
    }
    if parsed.authors.is_empty() {
        return false;
    }
    if let Some((circle, _)) = pair {
        parsed.circle = Some(circle.trim().to_owned());
        parsed.tolerant |= !circle.ends_with(char::is_whitespace);
    }
    true
}

fn strip_numbered_issue(text: &str) -> Option<&str> {
    let mut stem = text.strip_suffix(['号', '號'])?;
    let mut found_number = false;
    for marker in ['日', '月', '年'] {
        if let Some(prefix) = stem
            .trim_end()
            .strip_suffix(marker)
            .and_then(before_ascii_digits)
        {
            stem = prefix;
            found_number = true;
        }
    }
    if let Some(prefix) = before_ascii_digits(stem) {
        return Some(prefix.strip_suffix('第').unwrap_or(prefix).trim_end());
    }
    found_number.then_some(stem)
}

fn magazine_name(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    if lower.starts_with("weekly") {
        if let Some((stem, issue)) = lower.rsplit_once(" no.") {
            if !issue.trim().is_empty() && issue.trim().bytes().all(|b| b.is_ascii_digit()) {
                let name = text[..stem.len()].trim_end();
                return Some(
                    name.rsplit_once(char::is_whitespace)
                        .filter(|(_, year)| {
                            year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit())
                        })
                        .map_or(name, |(prefix, _)| prefix.trim_end()),
                );
            }
        }
    }
    if !lower.contains("comic")
        && !lower.contains("vol")
        && !text.contains("コミック")
        && !text.contains(['号', '號'])
    {
        return None;
    }
    for (index, marker) in lower.rmatch_indices("vol") {
        let suffix = lower[index + marker.len()..]
            .trim_end_matches(['号', '號'])
            .trim()
            .trim_start_matches('.')
            .trim_start();
        if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            return Some(text[..index].trim_end());
        }
    }
    Some(strip_numbered_issue(text).unwrap_or(text))
}

fn without_archive_suffix<'a>(raw: &'a str, normalized: &'a str) -> (&'a str, &'a str) {
    let Some((stem, extension)) = normalized.rsplit_once('.') else {
        return (raw, normalized);
    };
    if !["zip", "cbz", "rar", "7z"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
    {
        return (raw, normalized);
    }
    let suffix = &normalized[stem.len()..];
    // 同时裁掉原文扩展名，避免未知片段取原文时带回后缀。
    let original_stem = raw
        .char_indices()
        .rev()
        .take(suffix.len())
        .find_map(|(index, _)| {
            raw[index..]
                .nfkc()
                .eq(suffix.chars())
                .then_some(&raw[..index])
        })
        .unwrap_or(raw);
    (original_stem, stem)
}

/// 解析版本名，忽略已知的压缩包扩展名。
pub fn parse(name: &str) -> ParsedName {
    parse_with(name, &mut |_, _, _, _| {})
}

fn parse_with(name: &str, emit: &mut Metadata<'_>) -> ParsedName {
    let normalized: String = name.nfkc().collect();
    let (name, normalized) = without_archive_suffix(name, &normalized);
    let original = Original::new(name, normalized);
    let mut parsed = ParsedName::default();
    let mut prefix_parts = Vec::new();
    let mut saw_credit = false;
    let mut skipped_unknown_after_credit = false;
    let mut start = 0;
    while start < normalized.len() {
        let segment_start = start;
        let segment = segments::next(normalized, start);
        let tolerant = segment.tolerant(normalized, start);
        start = segment.end;
        parsed.tolerant |= tolerant;
        let text = normalized[segment.body.clone()].trim();
        let before_title = parsed.title.is_empty();
        let leading = before_title && !saw_credit;
        if text.is_empty() {
            saw_credit |= leading && matches!(segment.kind, Kind::Square);
            continue;
        }
        match segment.kind {
            Kind::Text => {
                let (end, malformed) = segments::title_end(normalized, start);
                for part in prefix_parts.drain(..) {
                    parsed.title.push_str(part);
                    parsed.title.push(' ');
                }
                parsed
                    .title
                    .push_str(normalized[segment.body.start..end].trim_start());
                parsed.tolerant |= malformed || skipped_unknown_after_credit;
                start = append_title_parts(normalized, &original, &mut parsed.title, end);
            }
            Kind::Round | Kind::Square | Kind::Corner
                if leading && machine_translation(&mut parsed, text, emit) => {}
            Kind::Round if leading => {
                if let Some(event) = FILENAME.event(text) {
                    if parsed.event.is_none() {
                        emit(TagNamespace::Source, text, &event, 0.9);
                        parsed.event = Some(event);
                    } else {
                        parsed.unknown.push(original.fragment(&segment).to_owned());
                    }
                } else if FILENAME.is_group(text) {
                    push_unique(&mut parsed.groups, text);
                } else if is_numbered_part(text) && segments::title_end(normalized, start).0 > start
                {
                    // 有正文的前缀编号也属于标题，单独的数字片段仍记为未知。
                    prefix_parts.push(original.bracketed(segment_start, &segment));
                } else if parsed.personal.is_none() && personal_mark(text) {
                    parsed.personal = Some(text.to_owned());
                } else {
                    parsed.unknown.push(original.fragment(&segment).to_owned());
                }
            }
            Kind::Square | Kind::Corner if leading && FILENAME.is_group(text) => {
                push_unique(&mut parsed.groups, text);
            }
            Kind::Square if leading => {
                saw_credit = true;
                if !take_credit(&mut parsed, text, tolerant) {
                    parsed.unknown.push(original.fragment(&segment).to_owned());
                }
            }
            Kind::Round if !before_title => {
                if let Some(event) = FILENAME.event(text) {
                    if parsed.event.is_none() {
                        emit(TagNamespace::Source, text, &event, 0.9);
                        parsed.event = Some(event);
                    } else {
                        parsed.unknown.push(original.fragment(&segment).to_owned());
                    }
                } else if is_numbered_part(text) || is_title_part(text) {
                    if normalized[..segment_start].ends_with(char::is_whitespace) {
                        parsed.title.push(' ');
                    }
                    parsed
                        .title
                        .push_str(original.bracketed(segment_start, &segment));
                } else if text.eq_ignore_ascii_case("original")
                    || text.eq_ignore_ascii_case("various")
                    || matches!(
                        text,
                        "オリジナル" | "オリ" | "原创" | "よろず" | "別スキャン"
                    )
                {
                    parsed.unknown.push(original.fragment(&segment).to_owned());
                } else if take_metadata(&mut parsed, text, emit) {
                    continue;
                } else if let Some(name) = magazine_name(text) {
                    if !name.is_empty() && parsed.magazine.is_none() {
                        emit(TagNamespace::Source, text, name, 0.7);
                        parsed.magazine = Some(name.to_owned());
                    } else {
                        parsed.unknown.push(original.fragment(&segment).to_owned());
                    }
                } else if parsed.parody.is_none() {
                    let name = decode_ip(text);
                    emit(TagNamespace::Ip, text, &name, 0.5);
                    parsed.parody = Some(name.into_owned());
                } else {
                    parsed.unknown.push(original.fragment(&segment).to_owned());
                }
            }
            Kind::Square | Kind::Corner | Kind::Round if !leading => {
                if !take_metadata(&mut parsed, text, emit) {
                    parsed.unknown.push(original.fragment(&segment).to_owned());
                    skipped_unknown_after_credit |= before_title;
                }
            }
            _ => parsed.unknown.push(original.fragment(&segment).to_owned()),
        }
    }
    if !parsed.groups.is_empty() && parsed.languages.is_empty() {
        emit(TagNamespace::Language, "中文", "中文", 0.9);
        parsed.languages.push("中文".to_owned());
    }
    parsed
}

/// 生成文件名结构及标题关键词对应的待确认标签建议。
pub fn suggest(name: &str) -> Vec<Suggestion> {
    suggest_with(name, |_, _| None)
}

pub(crate) fn suggest_with<'a>(
    name: &str,
    // 第二个参数为 true 时允许原作推导映射；作者、社团等字段只认用户写下的别名。
    alias: impl Fn(&str, bool) -> Option<Option<(TagNamespace, &'a str)>>,
) -> Vec<Suggestion> {
    use TagNamespace as Ns;

    let mut suggestions = Vec::new();
    let mut emit = |namespace, raw: &str, name: &str, confidence| {
        // 保留公开解析器的字段顺序，原作排在展会之后、杂志之前。
        let order = match namespace {
            Ns::Source if confidence == 0.9 => 0,
            Ns::Circle => 1,
            Ns::Author => 2,
            Ns::Ip => 3,
            Ns::Source => 4,
            Ns::Language => 5,
            Ns::Group => 6,
            Ns::Attribute => 7,
            Ns::Personal => 8,
            _ => 9,
        };
        let canonical = (namespace == Ns::Ip).then(|| canonical_ip(name)).flatten();
        let ip = namespace == Ns::Ip;
        let (namespace, name, confidence) = match alias(raw, ip)
            .or_else(|| if raw == name { None } else { alias(name, ip) })
            .or_else(|| {
                canonical
                    .filter(|value| *value != name)
                    .and_then(|value| alias(value, true))
            }) {
            Some(Some((namespace, name))) => (namespace, name, 0.9),
            Some(None) => return,
            None => canonical.map_or((namespace, name, confidence), |name| (namespace, name, 0.8)),
        };
        let item = Suggestion {
            namespace,
            name: name.to_owned(),
            confidence,
            origin: Origin::Filename,
        };
        if !suggestions
            .iter()
            .any(|(_, suggestion)| suggestion == &item)
        {
            suggestions.push((order, item));
        }
    };
    let parsed = parse_with(name, &mut emit);
    for (namespace, names, confidence) in [
        (Ns::Circle, parsed.circle.into_iter().collect(), 0.8),
        (Ns::Author, parsed.authors, 0.8),
        (Ns::Group, parsed.groups, 0.7),
        (Ns::Personal, parsed.personal.into_iter().collect(), 0.5),
    ] {
        for name in names {
            emit(namespace, &name, &name, confidence);
        }
    }
    suggestions.sort_by_key(|(order, _)| *order);
    let mut suggestions: Vec<_> = suggestions.into_iter().map(|(_, item)| item).collect();
    suggestions.extend(
        content_tags(&parsed.title)
            .into_iter()
            .map(|(name, confidence)| Suggestion {
                namespace: Ns::Content,
                name,
                confidence,
                origin: Origin::Title,
            }),
    );
    if parsed.tolerant {
        for suggestion in &mut suggestions {
            suggestion.confidence *= 0.6;
        }
    }
    suggestions
}
