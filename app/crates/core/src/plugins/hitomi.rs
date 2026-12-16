use super::*;
pub(super) struct Hitomi;
fn identifier(input: &str) -> ResultOf<u64> {
    let input = input.trim();
    let Some(path) = input.strip_prefix("https://hitomi.la/") else {
        return number(input);
    };
    let path = path.strip_suffix(".html").ok_or(InvalidInput)?;
    let id = path
        .strip_prefix("galleries/")
        .or_else(|| path.rsplit('/').next()?.rsplit_once('-').map(|(_, id)| id))
        .ok_or(InvalidInput)?;
    number(id)
}
fn marked(v: &Value) -> bool {
    v == true || v == 1 || v == "1"
}
impl Plugin for Hitomi {
    fn info(&self) -> &'static PluginInfo {
        &PluginInfo {
            id: "hitomi",
            name: "Hitomi",
            description: "按画廊编号或链接直查",
            supported_kinds: &[WorkKind::Comic],
            allowed_hosts: &["ltn.gold-usergeneratedcontent.net"],
            supports_search: false,
            supports_direct_lookup: true,
            offline: false,
            default_enabled: false,
        }
    }
    fn lookup(&self, input: &str) -> ResultOf<PluginRequest> {
        let id = identifier(input)?;
        Ok(PluginRequest::get(format!(
            "https://ltn.gold-usergeneratedcontent.net/galleries/{id}.js"
        )))
    }
    fn metadata(&self, input: &str, body: &str) -> ResultOf<PluginMetadata> {
        let id = identifier(input)?;
        if body.trim().is_empty() {
            return Err(NotFound);
        }
        let data = body
            .trim()
            .strip_prefix("var galleryinfo")
            .and_then(|s| s.trim_start().strip_prefix('='))
            .ok_or(ParseFailed)?
            .trim()
            .trim_end_matches(';');
        let row: Value = serde_json::from_str(data).map_err(|_| ParseFailed)?;
        if row.is_null() || row.get("id").is_some_and(|v| numeric(v) != Some(id)) {
            return Err(NotFound);
        }
        let title = row["title"].as_str().ok_or(NotFound)?;
        let mut tags = vec![];
        for (list, key) in [
            ("artists", "artist"),
            ("groups", "group"),
            ("parodys", "parody"),
            ("characters", "character"),
            ("tags", "tag"),
        ] {
            for item in row[list].as_array().into_iter().flatten() {
                let name = item[key].as_str().ok_or(ParseFailed)?;
                let ns = if key != "tag" {
                    key
                } else if marked(&item["female"]) {
                    "female"
                } else if marked(&item["male"]) {
                    "male"
                } else {
                    "other"
                };
                tags.push(format!("{ns}:{name}"));
            }
        }
        if let Some(lang) = row["language"].as_str() {
            tags.push(format!("language:{lang}"))
        }
        Ok(PluginMetadata {
            provider: "hitomi".into(),
            external_id: id.to_string(),
            title: title.into(),
            title_jpn: row["japanese_title"].as_str().map(str::to_owned),
            category: row["type"].as_str().map(str::to_owned),
            page_count: row["files"]
                .as_array()
                .and_then(|a| a.len().try_into().ok()),
            raw_tags: tags,
            extra_json: None,
        })
    }
}
