use crate::db::repo::tags::TagNamespace;
use unicode_normalization::UnicodeNormalization;

/// 归一化查询词和数据库搜索键。标签及标题的身份键使用独立规则。
pub fn search_fold(text: &str) -> String {
    let normalized = text.nfkc().collect::<String>().to_lowercase();
    let mut result = String::with_capacity(normalized.len());
    let mut space = false;
    for ch in normalized.chars() {
        if ch.is_whitespace() {
            space = !result.is_empty();
            continue;
        }
        if space {
            result.push(' ');
            space = false;
        }
        result.push(if ('ァ'..='ヶ').contains(&ch) {
            char::from_u32(ch as u32 - 0x60).unwrap_or(ch)
        } else {
            ch
        });
    }
    result
}

// 元组依次表示匹配值、范围和是否排除，与查询读取的 JSON 数组一致。
pub(super) fn parse_search(text: &str) -> Vec<(String, &'static str, bool)> {
    parse_tokens(text, false)
}

// 补全时保留最后的空词，以区别范围前缀、已结束的词和正在输入的词。
pub(super) fn parse_tokens(text: &str, assist: bool) -> Vec<(String, &'static str, bool)> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut negative = false;
    let mut colon = None;

    for ch in text.chars() {
        if ch.is_whitespace() && !quoted {
            push_word(&mut tokens, &word, colon, negative, false);
            word.clear();
            started = false;
            negative = false;
            colon = None;
            continue;
        }
        match ch {
            '-' if !started => negative = true,
            '"' => quoted = !quoted,
            ':' | '：' if !quoted && colon.is_none() => {
                colon = Some((word.len(), ch.len_utf8()));
                word.push(ch);
            }
            _ => word.push(ch),
        }
        started = true;
    }
    // 输入未闭合的引号时，把已输入的内容作为同一个词。
    push_word(&mut tokens, &word, colon, negative, assist);
    tokens
}

fn push_word(
    tokens: &mut Vec<(String, &'static str, bool)>,
    word: &str,
    colon: Option<(usize, usize)>,
    negative: bool,
    keep_empty: bool,
) {
    let (scope, value) = colon
        .and_then(|(index, width)| {
            let prefix = word[..index].to_ascii_lowercase();
            let scope = match prefix.as_str() {
                "tag" => "tag",
                "series" => "series",
                "title" => "title",
                prefix => TagNamespace::parse(prefix)?.as_str(),
            };
            Some((scope, &word[index + width..]))
        })
        .unwrap_or(("any", word));
    let value = search_fold(value);
    if keep_empty || !value.is_empty() {
        tokens.push((value, scope, negative));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_width_case_kana_and_whitespace() {
        for value in ["  ＡＢ１２　 カタカナ\t ", "ab12 かたかな", "AB12\nｶﾀｶﾅ"]
        {
            assert_eq!(search_fold(value), "ab12 かたかな");
        }
        assert_eq!(search_fold("ヶヵヷ・ー"), "ゖゕヷ・ー");
    }

    #[test]
    fn parses_spaces_quotes_exclusions_and_scopes() {
        assert_eq!(
            parse_search(
                "Alpha　 \"B C\" -TAG：\"D E\" Title:x series:Y what:z author: - \"\" -ip:"
            ),
            [
                ("alpha".into(), "any", false),
                ("b c".into(), "any", false),
                ("d e".into(), "tag", true),
                ("x".into(), "title", false),
                ("y".into(), "series", false),
                ("what:z".into(), "any", false),
            ]
        );
        for scope in [
            "author",
            "circle",
            "ip",
            "character",
            "content",
            "language",
            "group",
            "attribute",
            "source",
            "type",
            "personal",
        ] {
            assert_eq!(
                parse_search(&format!("-{scope}:猫")),
                [("猫".into(), scope, true)]
            );
        }
        assert!(parse_search("　\t\n").is_empty());
        assert_eq!(
            parse_search("\"-title:x\""),
            [("-title:x".into(), "any", false)]
        );
        assert_eq!(
            parse_search("title:\"in progress"),
            [("in progress".into(), "title", false)]
        );
    }
}
