//! 严格限定已验证的结构，不按扩展名猜测来源，不返回原文或链接。

use super::{Check, Issue, MAX_TAGS};
use quick_xml::{events::Event, Reader};
use serde::Deserialize;
use std::collections::BTreeSet;

const INVALID: Issue = Issue::Failed("invalid_metadata");
const LIMIT: Issue = Issue::Failed("field_limit");
const MAX_TEXT: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Format {
    ComicInfo,
    GalleryInfo,
    GalleryJson,
    InfoJson,
    Ehdl,
}

pub(super) struct Record {
    pub source: &'static str,
    pub gallery: Option<i64>,
    pub pages: Option<i64>,
    pub tags: BTreeSet<String>,
}

impl Format {
    pub fn detect(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "comicinfo.xml" => Some(Self::ComicInfo),
            "galleryinfo.txt" => Some(Self::GalleryInfo),
            "galleryinfo.json" | "metadata.json" => Some(Self::GalleryJson),
            "info.json" => Some(Self::InfoJson),
            "info.txt" => Some(Self::Ehdl),
            _ => None,
        }
    }

    pub fn parse(self, bytes: &[u8]) -> Check<Record> {
        let text = std::str::from_utf8(bytes).map_err(|_| Issue::Failed("encoding"))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        if text.contains('\0') {
            return Err(INVALID);
        }
        match self {
            Self::ComicInfo => comic_info(text),
            Self::GalleryInfo => gallery_info(text),
            Self::GalleryJson | Self::InfoJson => gallery_json(text, self == Self::InfoJson),
            Self::Ehdl => ehdl(text),
        }
    }
}

fn count(text: &str) -> Check<i64> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(INVALID);
    }
    text.parse::<i64>().ok().filter(|n| *n > 0).ok_or(INVALID)
}

fn tags<'a>(input: impl Iterator<Item = &'a str>) -> Check<BTreeSet<String>> {
    let mut tags = BTreeSet::new();
    for (index, term) in input.enumerate() {
        if index >= MAX_TAGS || term.len() > 256 {
            return Err(LIMIT);
        }
        let term = term.trim();
        if term.is_empty() || term.contains(char::is_control) || term.contains("://") {
            return Err(INVALID);
        }
        // 保留完整原词，分类和用户规则延至只读差异计算。
        if let Some((ns, raw)) = term.split_once(':') {
            let ns = ns.trim().to_ascii_lowercase();
            let raw = raw.trim();
            if ns.is_empty()
                || raw.is_empty()
                || matches!(ns.as_str(), "token" | "url" | "web" | "link")
            {
                return Err(INVALID);
            }
            tags.insert(format!("{ns}:{raw}"));
        } else {
            tags.insert(term.to_string());
        }
    }
    Ok(tags)
}

fn csv(text: &str) -> Check<BTreeSet<String>> {
    if text.trim().is_empty() {
        return Ok(BTreeSet::new());
    }
    tags(text.split(','))
}

fn gallery_info(text: &str) -> Check<Record> {
    let mut lines = text.lines();
    for label in ["Title:", "Upload Time:", "Uploaded By:", "Downloaded:"] {
        let field = lines
            .next()
            .and_then(|v| v.strip_prefix(label))
            .ok_or(INVALID)?;
        if field.trim().is_empty() || field.len() > 4096 {
            return Err(INVALID);
        }
    }
    let list = lines
        .next()
        .and_then(|v| v.strip_prefix("Tags:"))
        .ok_or(INVALID)?;
    if list.len() > MAX_TEXT || lines.next().is_some_and(|v| !v.trim().is_empty()) {
        return Err(INVALID);
    }
    Ok(Record {
        source: "hath",
        gallery: None,
        pages: None,
        tags: csv(list)?,
    })
}

// 下载器的 info.txt 有严格的头部和标签块。说明文字不参与解析。
fn ehdl(text: &str) -> Check<Record> {
    let mut lines = text.lines();
    if lines
        .next()
        .is_none_or(|t| t.trim().is_empty() || t.len() > 4096)
        || lines.next().is_none_or(|t| t.len() > 4096)
    {
        return Err(INVALID);
    }
    let link = lines.next().ok_or(INVALID)?.trim();
    let path = link
        .strip_prefix("https://e-hentai.org/g/")
        .or_else(|| link.strip_prefix("https://exhentai.org/g/"))
        .ok_or(INVALID)?;
    let (gid, token) = path
        .strip_suffix('/')
        .unwrap_or(path)
        .split_once('/')
        .ok_or(INVALID)?;
    let gid = count(gid)?;
    if token.is_empty()
        || token.len() > 128
        || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        || lines.next().is_none_or(|s| !s.trim().is_empty())
    {
        return Err(INVALID);
    }
    let mut pages = None;
    for label in [
        "Category:",
        "Uploader:",
        "Posted:",
        "Parent:",
        "Visible:",
        "Language:",
        "File Size:",
        "Length:",
        "Favorited:",
        "Rating:",
    ] {
        let rest = lines
            .next()
            .and_then(|s| s.strip_prefix(label))
            .ok_or(INVALID)?
            .trim();
        if rest.len() > 4096 {
            return Err(LIMIT);
        }
        if label == "Length:" {
            let mut parts = rest.split_whitespace();
            pages = Some(count(parts.next().ok_or(INVALID)?)?);
            if !matches!(parts.next(), Some("page" | "pages")) || parts.next().is_some() {
                return Err(INVALID);
            }
        }
    }
    if lines.next().is_none_or(|s| !s.trim().is_empty())
        || lines.next().map(str::trim) != Some("Tags:")
    {
        return Err(INVALID);
    }
    let mut terms = Vec::new();
    for line in lines.take_while(|s| !s.trim().is_empty()) {
        let (ns, words) = line
            .strip_prefix('>')
            .and_then(|s| s.split_once(':'))
            .ok_or(INVALID)?;
        append_words(&mut terms, ns.trim(), words.split(','))?;
    }
    Ok(Record {
        source: "ehdl",
        gallery: Some(gid),
        pages,
        tags: tags(terms.iter().map(String::as_str))?,
    })
}

fn append_words<'a>(
    dest: &mut Vec<String>,
    ns: &str,
    words: impl Iterator<Item = &'a str>,
) -> Check<()> {
    if ns.is_empty() || ns.len() > 32 || ns.contains([':', ',']) || ns.contains(char::is_control) {
        return Err(INVALID);
    }
    for word in words {
        if dest.len() >= MAX_TAGS || word.len() > 256 {
            return Err(LIMIT);
        }
        dest.push(format!("{ns}:{}", word.trim()));
    }
    Ok(())
}

// 读取数组时即限制数量，避免先按攻击者给出的长度分配整份标签。
struct Terms(Vec<String>);

impl<'de> Deserialize<'de> for Terms {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Terms;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("受限的标签数组")
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Terms, A::Error> {
                let mut terms = Vec::new();
                while let Some(term) = seq.next_element::<String>()? {
                    if terms.len() >= MAX_TAGS || term.len() > 256 {
                        return Err(serde::de::Error::custom("标签数量或长度超限"));
                    }
                    terms.push(term);
                }
                Ok(Terms(terms))
            }
        }
        deserializer.deserialize_seq(Visitor)
    }
}

struct Namespaced(Vec<String>);

impl<'de> Deserialize<'de> for Namespaced {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Namespaced;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("按命名空间分组的标签")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Namespaced, A::Error> {
                let mut names = BTreeSet::new();
                let mut terms = Vec::new();
                while let Some((ns, words)) = map.next_entry::<String, Terms>()? {
                    if names.len() >= 32 || !names.insert(ns.trim().to_ascii_lowercase()) {
                        return Err(serde::de::Error::custom("命名空间过多或重复"));
                    }
                    append_words(&mut terms, ns.trim(), words.0.iter().map(String::as_str))
                        .map_err(|_| serde::de::Error::custom("标签字段无效"))?;
                }
                Ok(Namespaced(terms))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

#[derive(Deserialize)]
struct EzeLite {
    source: EzeSource,
    tags: Namespaced,
}
#[derive(Deserialize)]
struct EzeSource {
    site: String,
    gid: i64,
}
#[derive(Deserialize)]
struct EzeFull {
    gallery: EzeGallery,
    image_count: i64,
    tags: Namespaced,
}
#[derive(Deserialize)]
struct EzeGallery {
    gid: i64,
}

fn eze(lite: EzeLite, full: Option<EzeFull>) -> Check<Record> {
    let id = lite.source.gid;
    if id < 1
        || !matches!(
            lite.source.site.as_str(),
            "exhentai" | "e-hentai" | "website" | "e-hentai.org" | "exhentai.org"
        )
    {
        return Err(INVALID);
    }
    let raw = tags(lite.tags.0.iter().map(String::as_str))?;
    let mut pages = None;
    if let Some(full) = full {
        if full.gallery.gid != id || raw != tags(full.tags.0.iter().map(String::as_str))? {
            return Err(Issue::Conflict("source_conflict"));
        }
        if full.image_count < 1 {
            return Err(INVALID);
        }
        pages = Some(full.image_count);
    }
    Ok(Record {
        source: "eze",
        gallery: Some(id),
        pages,
        tags: raw,
    })
}

fn gallery_json(text: &str, allow_single: bool) -> Check<Record> {
    #[derive(Deserialize)]
    struct Response {
        gmetadata: Option<[Gallery; 1]>,
        gid: Option<i64>,
        filecount: Option<PageCount>,
        tags: Option<Terms>,
        gallery_info: Option<EzeLite>,
        gallery_info_full: Option<EzeFull>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum PageCount {
        Decimal(String),
        Number(i64),
    }
    #[derive(Deserialize)]
    struct Gallery {
        gid: i64,
        filecount: PageCount,
        tags: Terms,
    }
    let root: Response = serde_json::from_str(text).map_err(|_| INVALID)?;
    if root.gallery_info.is_some() || root.gallery_info_full.is_some() {
        if !allow_single
            || root.gmetadata.is_some()
            || root.gid.is_some()
            || root.filecount.is_some()
            || root.tags.is_some()
        {
            return Err(INVALID);
        }
        return eze(root.gallery_info.ok_or(INVALID)?, root.gallery_info_full);
    }
    let data = match (root.gmetadata, root.gid, root.filecount, root.tags) {
        (Some([item]), None, None, None) => item,
        (None, Some(gid), Some(filecount), Some(tags)) if allow_single => Gallery {
            gid,
            filecount,
            tags,
        },
        _ => return Err(INVALID),
    };
    if data.gid < 1 {
        return Err(INVALID);
    }
    Ok(Record {
        source: "eh_json",
        gallery: Some(data.gid),
        pages: Some(match data.filecount {
            PageCount::Decimal(s) => count(&s)?,
            PageCount::Number(n) if n > 0 => n,
            _ => return Err(INVALID),
        }),
        tags: tags(data.tags.0.iter().map(String::as_str))?,
    })
}

// 不使用通用反序列化器。只接受根节点下唯一的 Tags 和 PageCount。
// Reader 不访问网络，遇到 DTD、处理指令、自定义实体或复合值立即拒绝。
fn comic_info(text: &str) -> Check<Record> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().expand_empty_elements = true;
    reader.config_mut().check_comments = true;
    let mut depth = 0usize;
    let (mut root, mut declaration) = (false, false);
    let (mut list, mut pages) = (None, None);
    let mut field = None;
    let mut value = String::new();
    loop {
        match reader.read_event().map_err(|_| INVALID)? {
            Event::Decl(d) if !root && !declaration => {
                declaration = true;
                if d.version().map_err(|_| INVALID)? != "1.0"
                    || d.encoding()
                        .transpose()
                        .map_err(|_| INVALID)?
                        .is_some_and(|s| !s.eq_ignore_ascii_case("utf-8"))
                {
                    return Err(Issue::Failed("encoding"));
                }
            }
            Event::Start(e) => {
                if field.is_some() || depth >= 12 {
                    return Err(INVALID);
                }
                let name = e.name().0;
                for (n, attr) in e.attributes().enumerate() {
                    let attr = attr.map_err(|_| INVALID)?;
                    if n >= 32 || attr.value.len() > 4096 || attr.value.contains('<') {
                        return Err(INVALID);
                    }
                    quick_xml::escape::unescape(&attr.value).map_err(|_| INVALID)?;
                }
                if depth == 0 {
                    if root || name != "ComicInfo" {
                        return Err(INVALID);
                    }
                    root = true;
                } else if depth == 1 && matches!(name, "PageCount" | "Tags") {
                    field = Some(name == "Tags");
                    value.clear();
                }
                depth += 1;
            }
            Event::End(_) => {
                if let Some(is_tags) = field.take() {
                    if is_tags {
                        if list.is_some() {
                            return Err(INVALID);
                        }
                        list = Some(csv(&value)?);
                    } else if pages.replace(count(value.trim())?).is_some() {
                        return Err(INVALID);
                    }
                }
                depth = depth.checked_sub(1).ok_or(INVALID)?;
            }
            Event::Text(t) if depth == 0 && t.trim().is_empty() => {}
            Event::Text(t) if depth > 0 => {
                if field.is_some() {
                    value.push_str(&t);
                }
            }
            Event::CData(t) if depth > 0 => {
                if field.is_some() {
                    value.push_str(&t);
                }
            }
            Event::GeneralRef(reference) if depth > 0 => {
                let escaped = format!("&{};", &*reference);
                let decoded = quick_xml::escape::unescape(&escaped).map_err(|_| INVALID)?;
                if field.is_some() {
                    value.push_str(&decoded);
                }
            }
            Event::Comment(_) => {}
            Event::Eof if root && depth == 0 => break,
            _ => return Err(INVALID),
        }
        if value.len() > MAX_TEXT {
            return Err(LIMIT);
        }
    }
    let tags = list.unwrap_or_default();
    if !tags.is_empty() && pages.is_none() {
        return Err(INVALID);
    }
    Ok(Record {
        source: "comic_info",
        gallery: None,
        pages,
        tags,
    })
}
