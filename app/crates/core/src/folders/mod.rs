//! 文件夹含义建议和已确认规则的投影。
mod apply;
mod dates;
mod series;

pub use apply::apply_rules;

use crate::{
    db::repo::{
        folders::{self, DirKind, FolderMeaning, RuleSource},
        tags::TagNamespace,
        RootId,
    },
    error::DbError,
};
use rusqlite::Connection;
use unicode_normalization::UnicodeNormalization;

/// 供界面比较的文件夹规则值。
#[derive(Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub meaning: FolderMeaning,
    pub value: Option<String>,
    pub source: RuleSource,
    pub tags: Vec<(TagNamespace, String)>,
}

/// 建议时使用直属入库本数，以及上级路径是否受单本规则影响。
#[derive(Default)]
pub struct SuggestionContents {
    pub direct_books: u64,
    pub in_single: bool,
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

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |path| (!path.is_empty()).then(|| parent(path)))
}

/// 检查包含 parent 在内的各级上级目录；未设置规则时识别标准的散本目录名。
pub fn inside_single(
    conn: &Connection,
    root: RootId,
    parent: &str,
    root_name: &str,
) -> Result<bool, DbError> {
    for dir in ancestors(parent) {
        let name = if dir.is_empty() { root_name } else { leaf(dir) };
        let manual = folders::get_rule(conn, root, dir)?
            .filter(|(_, _, source)| *source == RuleSource::Manual);
        if manual.map_or_else(
            || name.nfkc().eq("散本".chars()),
            |(meaning, _, _)| meaning == FolderMeaning::Single,
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 检查压缩包容器的目录名能否作为系列规则的标题来源。
pub fn has_series_heading(path: &str) -> bool {
    series::heading(leaf(path)).is_some()
}

fn attribution(meaning: FolderMeaning, name: &str) -> Vec<(TagNamespace, String)> {
    if let Some((circle, author)) = author_pair(name) {
        return vec![
            (TagNamespace::Circle, circle.to_owned()),
            (TagNamespace::Author, author.to_owned()),
        ];
    }
    let namespace = if meaning == FolderMeaning::Author {
        TagNamespace::Author
    } else {
        TagNamespace::Circle
    };
    vec![(namespace, name.to_owned())]
}

/// 按已知命名模式生成建议。上级含义优先使用已保存的规则。
pub fn suggest(
    kind: DirKind,
    path: &str,
    root_name: &str,
    parent_meaning: Option<FolderMeaning>,
    scanned_at: i64,
    heart_ratings: [u32; 3],
    contents: SuggestionContents,
) -> Option<Suggestion> {
    use FolderMeaning as Meaning;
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
    if matches!(kind, DirKind::Category | DirKind::Multivolume) {
        let mut value = None;
        let meaning = match name.as_str() {
            "作者" => Some(Meaning::AuthorContainer),
            "主题" => Some(Meaning::TopicContainer),
            "散本" => Some(Meaning::Single),
            _ if in_author_container => Some(if author_pair(original_name).is_some() {
                Meaning::Circle
            } else {
                Meaning::Author
            }),
            _ => {
                if let Some(count) = heart_count(&name) {
                    value = Some(heart_ratings[count.min(3) - 1].to_string());
                    Some(Meaning::Rating)
                } else if dates::range(path, root_name, scanned_at).is_some() {
                    Some(Meaning::Acquired)
                } else if event(&name) {
                    Some(Meaning::Event)
                } else if !dates::looks_like_date(&name) && type_name(original_name).is_some() {
                    Some(Meaning::Type)
                } else {
                    None
                }
            }
        };
        if let Some(meaning) = meaning {
            return Some(Suggestion {
                meaning,
                value,
                source: RuleSource::Suggested,
                tags: Vec::new(),
            });
        }
    }
    if contents.direct_books < 2 || contents.in_single || in_author_container {
        return None;
    }
    let (credit, title) = series::heading(original_name)?;
    Some(Suggestion {
        meaning: Meaning::Series,
        value: Some(title),
        source: RuleSource::Suggested,
        tags: attribution(Meaning::Author, &credit),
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
