//! 文件夹含义建议和已确认规则的投影。
mod apply;
mod dates;

pub use apply::apply_rules;

use crate::{
    db::repo::folders::{DirKind, FolderMeaning, RuleSource},
    error::DbError,
};
use unicode_normalization::UnicodeNormalization;

/// 供界面比较的文件夹规则值。
#[derive(Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub meaning: FolderMeaning,
    pub value: Option<String>,
    pub source: RuleSource,
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn event(name: &str) -> bool {
    matches!(name, "例大祭" | "紅楼夢")
        || name
            .strip_prefix('C')
            .is_some_and(|n| (2..=3).contains(&n.len()) && digits(n))
        || ["COMIC1☆", "コミティア"]
            .iter()
            .any(|prefix| name.strip_prefix(prefix).is_some_and(digits))
}

fn heart_count(name: &str) -> Option<usize> {
    let mut count = 0;
    let mut can_select_variant = false;
    for ch in name.chars() {
        match ch {
            '♥' | '❤' | '♡' => {
                count += 1;
                can_select_variant = true;
            }
            '\u{fe0e}' | '\u{fe0f}' if can_select_variant => can_select_variant = false,
            _ => return None,
        }
    }
    (count > 0).then_some(count)
}

fn type_name(name: &str) -> Option<&str> {
    let (prefix, value) = name.split_once(['.', '．', '﹒', '․'])?;
    (!prefix.is_empty() && prefix.nfkc().all(|ch| ch.is_ascii_digit()))
        .then(|| value.trim())
        .filter(|value| !value.is_empty())
}

fn author_pair(name: &str) -> Option<(&str, &str)> {
    let (circle, author) = name
        .strip_suffix([')', '）', '﹚', '⁾', '₎'])?
        .rsplit_once(['(', '（', '﹙', '⁽', '₍'])?;
    let pair = (circle.trim(), author.trim());
    (!pair.0.is_empty() && !pair.1.is_empty()).then_some(pair)
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// 按已知命名模式生成建议。上级含义优先使用已保存的规则。
pub fn suggest(
    kind: DirKind,
    path: &str,
    root_name: &str,
    parent_meaning: Option<FolderMeaning>,
    scanned_at: i64,
    heart_ratings: [u32; 3],
) -> Option<Suggestion> {
    use FolderMeaning as Meaning;
    if !matches!(kind, DirKind::Category | DirKind::Multivolume) {
        return None;
    }
    let original_name = leaf(path);
    let name: String = original_name.nfkc().collect();
    let parent_name = if parent(path).is_empty() {
        root_name
    } else {
        leaf(parent(path))
    };
    let in_author_container = parent_meaning.map_or_else(
        || parent_name.nfkc().eq("作者".chars()),
        |meaning| meaning == Meaning::AuthorContainer,
    );
    let mut value = None;
    let meaning = match name.as_str() {
        "作者" => Meaning::AuthorContainer,
        "主题" => Meaning::TopicContainer,
        "散本" => Meaning::Single,
        _ if in_author_container => {
            if author_pair(original_name).is_some() {
                Meaning::Circle
            } else {
                Meaning::Author
            }
        }
        _ => {
            if let Some(count) = heart_count(&name) {
                value = Some(heart_ratings[count.min(3) - 1].to_string());
                Meaning::Rating
            } else if dates::range(path, root_name, scanned_at).is_some() {
                Meaning::Acquired
            } else if event(&name) {
                Meaning::Event
            } else if !dates::looks_like_date(&name) && type_name(original_name).is_some() {
                Meaning::Type
            } else {
                return None;
            }
        }
    };
    Some(Suggestion {
        meaning,
        value,
        source: RuleSource::Suggested,
    })
}

fn rating(value: Option<&str>) -> Option<i64> {
    value
        .filter(|s| digits(s))?
        .parse()
        .ok()
        .filter(|n| (0..=20).contains(n))
}

/// 校验并规范化用户输入的规则值。
pub fn validate_value(
    meaning: FolderMeaning,
    value: Option<&str>,
) -> Result<Option<String>, DbError> {
    match meaning {
        FolderMeaning::Rating => rating(value)
            .map(|n| Some(n.to_string()))
            .ok_or(DbError::InvalidArgument("评分须为 0 至 20 的整数字符串")),
        FolderMeaning::PersonalTag | FolderMeaning::Series => Ok(value
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)),
        _ if value.is_none() => Ok(None),
        _ => Err(DbError::InvalidArgument("此含义无需填写值")),
    }
}
