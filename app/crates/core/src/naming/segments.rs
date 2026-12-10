use std::{cell::OnceCell, collections::HashMap, ops::Range};
use unicode_normalization::char::decompose_compatible;

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Text,
    Round,
    Square,
    Corner,
    StrayClose,
}

pub(super) struct Segment {
    pub(super) kind: Kind,
    pub(super) body: Range<usize>,
    pub(super) end: usize,
    pub(super) malformed: bool,
}

impl Segment {
    pub(super) fn tolerant(&self, name: &str, start: usize) -> bool {
        self.malformed || (!matches!(self.kind, Kind::Text) && missing_space(name, start, self.end))
    }
}

const BRACKETS: [char; 6] = ['(', ')', '[', ']', '【', '】'];

pub(super) fn next(name: &str, start: usize) -> Segment {
    let rest = &name[start..];
    let (open, kind, close) = match rest.chars().next() {
        Some('(') => ('(', Kind::Round, ")"),
        Some('[') => ('[', Kind::Square, "]"),
        Some('【') => ('【', Kind::Corner, "】"),
        Some(ch @ (')' | ']' | '】')) => {
            let end = start + ch.len_utf8();
            return Segment {
                kind: Kind::StrayClose,
                body: start..end,
                end,
                malformed: true,
            };
        }
        _ => {
            let end = rest.find(BRACKETS).map_or(name.len(), |i| start + i);
            return Segment {
                kind: Kind::Text,
                body: start..end,
                end,
                malformed: false,
            };
        }
    };
    let body_start = start + open.len_utf8();
    let mut round_depth = 0_usize;
    let mut credit_end = None;
    let mut interrupted = name.len();
    for (offset, ch) in name[body_start..].match_indices(BRACKETS) {
        let index = body_start + offset;
        if ch == close && (close != ")" || round_depth == 0) {
            let end = index + ch.len();
            return Segment {
                kind,
                body: body_start..index,
                end,
                malformed: round_depth != 0,
            };
        }
        match ch {
            "(" => round_depth += 1,
            ")" if round_depth > 0 => {
                round_depth -= 1;
                if matches!(kind, Kind::Square) && round_depth == 0 {
                    credit_end.get_or_insert(index + 1);
                }
            }
            "[" | "【" => {
                interrupted = index;
                break;
            }
            _ => {
                return Segment {
                    kind,
                    body: body_start..index,
                    end: index + ch.len(),
                    malformed: true,
                };
            }
        }
    }
    // 缺少方括号时，完整的内层署名可作为题名的起点。
    let end = credit_end.unwrap_or(interrupted);
    Segment {
        kind,
        body: body_start..end,
        end,
        malformed: true,
    }
}

/// 正文之间的括号属于标题，只有真正残缺的括号才触发容错。
pub(super) fn title_end(name: &str, mut start: usize) -> (usize, bool) {
    let mut end = start;
    let mut malformed = false;
    let mut title_malformed = false;
    let mut pairs = None;
    while start < name.len() {
        let segment = next(name, start);
        if segment.malformed {
            let pairs = pairs.get_or_insert_with(|| balanced_brackets(name, start));
            if let Some(&end) = pairs.get(&start) {
                start = end;
                continue;
            }
        }
        start = segment.end;
        malformed |= segment.malformed;
        if matches!(segment.kind, Kind::Text) && !name[segment.body].trim().is_empty() {
            end = start;
            title_malformed = malformed;
        }
    }
    (end, title_malformed)
}

fn balanced_brackets(name: &str, start: usize) -> HashMap<usize, usize> {
    let mut stack = Vec::new();
    let mut pairs = HashMap::new();
    for (offset, bracket) in name[start..].match_indices(BRACKETS) {
        let index = start + offset;
        match bracket {
            "(" => stack.push((index, ")")),
            "[" => stack.push((index, "]")),
            "【" => stack.push((index, "】")),
            _ if stack.last().is_some_and(|&(_, close)| close == bracket) => {
                if let Some((open, _)) = stack.pop() {
                    pairs.insert(open, index + bracket.len());
                }
            }
            _ => stack.clear(),
        }
    }
    pairs
}

fn missing_space(name: &str, start: usize, end: usize) -> bool {
    let adjacent_text = |ch: char| !ch.is_whitespace() && !BRACKETS.contains(&ch);
    name[..start].ends_with(adjacent_text) || name[end..].starts_with(adjacent_text)
}

/// 只在有未知片段且 NFKC 改变了字节内容时定位原文边界。
pub(super) struct Original<'a> {
    raw: Option<&'a str>,
    normalized: &'a str,
    brackets: OnceCell<Vec<(usize, Range<usize>)>>,
}

impl<'a> Original<'a> {
    pub(super) fn new(raw: &'a str, normalized: &'a str) -> Self {
        Self {
            raw: (raw != normalized).then_some(raw),
            normalized,
            brackets: OnceCell::new(),
        }
    }

    fn delimiter(&self, source: &str, offset: usize) -> Option<&Range<usize>> {
        let brackets = self.brackets.get_or_init(|| {
            let mut raw = Vec::new();
            for (index, ch) in source.char_indices() {
                decompose_compatible(ch, |part| {
                    if BRACKETS.contains(&part) {
                        raw.push(index..index + ch.len_utf8());
                    }
                });
            }
            self.normalized
                .match_indices(BRACKETS)
                .map(|(index, _)| index)
                .zip(raw)
                .collect()
        });
        brackets
            .binary_search_by_key(&offset, |(index, _)| *index)
            .ok()
            .map(|index| &brackets[index].1)
    }

    pub(super) fn bracketed(&self, start: usize, segment: &Segment) -> &str {
        if let Some(source) = self.raw {
            if let (Some(open), Some(close)) = (
                self.delimiter(source, start),
                self.delimiter(source, segment.body.end),
            ) {
                if let Some(original) = source.get(open.start..close.end) {
                    return original;
                }
            }
        }
        &self.normalized[start..segment.end]
    }

    pub(super) fn fragment(&self, segment: &Segment) -> &str {
        let body = segment.body.clone();
        let normalized = &self.normalized[body.clone()];
        let Some(source) = self.raw else {
            return normalized;
        };
        let delimiter = |offset| self.delimiter(source, offset);
        let previous_delimiter = |offset| {
            self.normalized[..offset]
                .char_indices()
                .next_back()
                .and_then(|(index, _)| delimiter(index))
        };
        if matches!(segment.kind, Kind::StrayClose) {
            return delimiter(body.start)
                .and_then(|range| source.get(range.clone()))
                .unwrap_or(normalized);
        }
        let opening = previous_delimiter(body.start);
        let closing = delimiter(body.end);
        // 带括号的兼容字符只有一个原文字元，无法单独取出括号内的文字。
        if let (Some(opening), Some(closing)) = (opening, closing) {
            if opening == closing {
                return source.get(opening.clone()).unwrap_or(normalized);
            }
        }
        let start = if body.start == 0 {
            Some(0)
        } else {
            opening.map(|raw| raw.end)
        };
        let end = if body.end == self.normalized.len() {
            Some(source.len())
        } else {
            closing
                .map(|raw| raw.start)
                .or_else(|| previous_delimiter(body.end).map(|raw| raw.end))
        };
        start
            .zip(end)
            .and_then(|(start, end)| source.get(start..end))
            .filter(|fragment| !fragment.is_empty())
            .unwrap_or(normalized)
    }
}
