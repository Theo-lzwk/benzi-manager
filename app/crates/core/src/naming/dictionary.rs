use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

#[derive(Default, Deserialize)]
pub(super) struct FilenameDictionary {
    pub(super) version: u32,
    events: Vec<EventRule>,
    group_suffixes: Vec<String>,
    languages: BTreeMap<String, Vec<String>>,
    attributes: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct EventRule {
    prefix: String,
    min_digits: usize,
    folder_digits: Option<(usize, Option<usize>)>,
    #[serde(default)]
    word_suffix: bool,
    #[serde(default)]
    space_before_digits: bool,
    #[serde(default)]
    no_digits: bool,
}

impl EventRule {
    fn suffix<'a>(&self, name: &'a str, exact_case: bool) -> Option<&'a str> {
        let (prefix, digits) = name.split_at_checked(self.prefix.len())?;
        let matches_prefix = if exact_case {
            prefix == self.prefix
        } else {
            prefix.eq_ignore_ascii_case(&self.prefix)
        };
        matches_prefix.then_some(digits)
    }

    fn matches_filename(&self, suffix: &str) -> bool {
        let suffix = if self.space_before_digits {
            suffix.strip_prefix(' ').unwrap_or(suffix)
        } else {
            suffix
        };
        let (digits, word) = if self.word_suffix {
            suffix
                .split_once(' ')
                .map_or((suffix, None), |(a, b)| (a, Some(b)))
        } else {
            (suffix, None)
        };
        digits.len() >= self.min_digits
            && (!self.no_digits || digits.is_empty())
            && digits.bytes().all(|b| b.is_ascii_digit())
            && word.is_none_or(|word| {
                !word.is_empty() && word.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            })
    }
}

pub(super) static FILENAME: LazyLock<FilenameDictionary> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../dictionaries/filename.json")).unwrap_or_default()
});

// 只用于本地元数据。全局词典的比较键已用于旧批次、待选、否决与撤销，不能改写。
static LOCAL_LANGUAGES: LazyLock<BTreeMap<String, Vec<String>>> = LazyLock::new(|| {
    let mut names = FILENAME.languages.clone();
    names
        .entry("中文".into())
        .or_default()
        .extend(["汉语".into(), "漢語".into()]);
    names
});

impl FilenameDictionary {
    pub(super) fn event(&self, name: &str) -> Option<String> {
        self.events.iter().find_map(|rule| {
            let suffix = rule.suffix(name, false)?;
            rule.matches_filename(suffix)
                .then(|| format!("{}{suffix}", rule.prefix))
        })
    }

    pub(super) fn language(&self, name: &str) -> Option<&str> {
        canonical_name(&self.languages, name)
    }

    pub(crate) fn local_language(&self, name: &str) -> Option<&str> {
        canonical_name(&LOCAL_LANGUAGES, name)
    }

    pub(crate) fn synonyms(
        &self,
        ns: crate::db::repo::tags::TagNamespace,
        name: &str,
    ) -> Option<&[String]> {
        use crate::db::repo::tags::TagNamespace as Ns;
        match ns {
            Ns::Language => LOCAL_LANGUAGES.get(name),
            Ns::Attribute => self.attributes.get(name),
            _ => None,
        }
        .map(Vec::as_slice)
    }

    pub(super) fn attribute(&self, name: &str) -> Option<&str> {
        canonical_name(&self.attributes, name)
    }

    pub(super) fn is_group(&self, name: &str) -> bool {
        self.language(name).is_none()
            && self
                .group_suffixes
                .iter()
                .any(|suffix| name.ends_with(suffix))
    }
}

fn canonical_name<'a>(
    dictionary: &'a BTreeMap<String, Vec<String>>,
    name: &str,
) -> Option<&'a str> {
    dictionary.iter().find_map(|(canonical, aliases)| {
        (name.eq_ignore_ascii_case(canonical)
            || aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
        .then_some(canonical.as_str())
    })
}

pub(crate) fn is_folder_event(name: &str) -> bool {
    FILENAME.events.iter().any(|rule| {
        let Some((min, max)) = rule.folder_digits else {
            return false;
        };
        rule.suffix(name, true).is_some_and(|digits| {
            digits.len() >= min
                && max.is_none_or(|max| digits.len() <= max)
                && digits.bytes().all(|b| b.is_ascii_digit())
        })
    })
}

#[derive(Default, Deserialize)]
struct IpFile {
    names: BTreeMap<String, Official>,
    version: u32,
    aliases: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Official {
    zh: String,
    ja: String,
}

/// 内置原作的三种官方名字。
#[derive(Clone, Debug)]
pub struct IpNames {
    pub en: String,
    pub zh: String,
    pub ja: String,
}

pub(super) struct IpDictionary {
    pub(super) entries: Vec<(IpNames, Vec<String>)>,
    pub(super) version: u32,
    pub(super) names: HashMap<String, String>,
}

pub(super) static IP: LazyLock<IpDictionary> = LazyLock::new(|| {
    let file: IpFile =
        serde_json::from_str(include_str!("../../../../dictionaries/ip.json")).unwrap_or_default();
    let mut names = HashMap::new();
    let mut entries = Vec::new();
    for (canonical, mut aliases) in file.aliases {
        if let Some(pair) = file.names.get(&canonical) {
            aliases.extend([pair.zh.clone(), pair.ja.clone()]);
            entries.push((
                IpNames {
                    en: canonical.clone(),
                    zh: pair.zh.clone(),
                    ja: pair.ja.clone(),
                },
                aliases.clone(),
            ));
        }
        for alias in std::iter::once(&canonical).chain(&aliases) {
            names.insert(super::ip_key(alias), canonical.clone());
        }
    }
    IpDictionary {
        entries,
        version: file.version,
        names,
    }
});

#[derive(Default, Deserialize)]
struct ContentFile {
    version: u32,
    tags: Vec<ContentEntry>,
}

#[derive(Deserialize)]
struct ContentEntry {
    name: String,
    ja: Vec<String>,
    en: Vec<String>,
}

pub(super) struct ContentDictionary {
    pub(super) version: u32,
    tags: Vec<(String, Vec<Alias>)>,
    pub(super) synonyms: HashMap<String, Vec<String>>,
}

struct Alias {
    text: String,
    word_boundary: bool,
    short: bool,
}

impl Alias {
    fn new(text: &str) -> Self {
        let text = content_key(text);
        Self {
            word_boundary: text.bytes().any(|b| b.is_ascii_alphabetic()),
            short: text.chars().count() <= 2,
            text,
        }
    }

    fn matches(&self, title: &str) -> bool {
        title.match_indices(&self.text).any(|(start, matched)| {
            !self.word_boundary
                || (!title[..start].ends_with(is_word_char)
                    && !title[start + matched.len()..].starts_with(is_word_char))
        })
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || is_combining_mark(ch)
}

fn content_key(text: &str) -> String {
    let folded: String = text.nfkc().collect::<String>().to_lowercase();
    let mut result = String::with_capacity(folded.len());
    for ch in folded.chars() {
        match ch {
            'ァ'..='ヶ' | 'ヽ' | 'ヾ' => {
                result.push(char::from_u32(ch as u32 - 0x60).unwrap_or(ch));
            }
            'ヷ' => result.push_str("わ\u{3099}"),
            'ヸ' => result.push_str("ゐ\u{3099}"),
            'ヹ' => result.push_str("ゑ\u{3099}"),
            'ヺ' => result.push_str("を\u{3099}"),
            _ => result.push(ch),
        }
    }
    result
}

pub(super) static CONTENT: LazyLock<ContentDictionary> = LazyLock::new(|| {
    let file: ContentFile =
        serde_json::from_str(include_str!("../../../../dictionaries/content.json"))
            .unwrap_or_default();
    ContentDictionary {
        version: file.version,
        synonyms: file
            .tags
            .iter()
            .map(|t| (t.name.clone(), t.ja.iter().chain(&t.en).cloned().collect()))
            .collect(),
        tags: file
            .tags
            .into_iter()
            .map(|entry| {
                let mut aliases: Vec<_> = std::iter::once(&entry.name)
                    .chain(&entry.ja)
                    .chain(&entry.en)
                    .map(|alias| Alias::new(alias))
                    .collect();
                aliases.sort_by(|a, b| (a.short, &a.text).cmp(&(b.short, &b.text)));
                aliases.dedup_by(|a, b| a.text == b.text);
                (entry.name, aliases)
            })
            .collect(),
    }
});

/// 只接受完整的内容标签写法。
pub(crate) fn canonical_content(name: &str) -> Option<&'static str> {
    let key = content_key(name);
    CONTENT
        .tags
        .iter()
        .find(|(_, aliases)| aliases.iter().any(|a| a.text == key))
        .map(|(name, _)| name.as_str())
}

/// 匹配标题中的内置内容标签，每个规范名保留最强的命中。
pub fn content_tags(title: &str) -> Vec<(String, f32)> {
    let title = content_key(title);
    CONTENT
        .tags
        .iter()
        .filter_map(|(name, aliases)| {
            let alias = aliases.iter().find(|alias| alias.matches(&title))?;
            Some((name.clone(), if alias.short { 0.4 } else { 0.7 }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn dictionaries_load_with_complete_versioned_vocabularies() {
        let file: ContentFile =
            serde_json::from_str(include_str!("../../../../dictionaries/content.json")).unwrap();
        assert!(file.version > 0);
        assert_eq!(file.tags.len(), 96);
        let mut names = BTreeSet::new();
        for entry in file.tags {
            assert!(names.insert(entry.name));
            assert!(!entry.ja.is_empty() && !entry.en.is_empty());
            assert!(entry.ja.iter().chain(&entry.en).all(|s| !s.is_empty()));
        }
        assert!(FILENAME.version > 0);
        assert_eq!(FILENAME.events.len(), 12);
        assert_eq!(FILENAME.group_suffixes.len(), 14);
        assert_eq!(FILENAME.languages.len(), 4);
        assert_eq!(FILENAME.attributes.len(), 6);
        let ip: IpFile =
            serde_json::from_str(include_str!("../../../../dictionaries/ip.json")).unwrap();
        assert_eq!(ip.aliases.len(), 33);
        for (name, aliases) in ip.aliases {
            for alias in std::iter::once(&name).chain(&aliases) {
                assert_eq!(super::super::canonical_ip(alias), Some(name.as_str()));
            }
        }
    }

    #[test]
    fn folder_events_keep_the_existing_matching_scope() {
        for name in ["C12", "C123", "COMIC1☆1", "コミティア1", "例大祭", "紅楼夢"] {
            assert!(is_folder_event(name));
        }
        for name in ["C1", "C1234", "c12", "COMIC1☆", "例大祭1", "サンクリ1"] {
            assert!(!is_folder_event(name));
        }
    }
}
