use super::*;
pub(super) struct Chaika;

fn key(input: &str) -> ResultOf<(&'static str, u64)> {
    let input = input.trim();
    if let Some(gid) = input.strip_prefix("eh:") {
        return Ok(("gid", number(gid)?));
    }
    let id = input
        .strip_prefix("https://panda.chaika.moe/gallery/")
        .map(|s| s.strip_suffix('/').unwrap_or(s))
        .unwrap_or(input);
    Ok(("gallery", number(id)?))
}
#[derive(Deserialize)]
struct Row {
    id: Value,
    gid: Option<Value>,
    provider: Option<String>,
    title: String,
    title_jpn: Option<String>,
    category: Option<String>,
    filecount: Option<Value>,
    posted: Option<Value>,
    #[serde(default)]
    tags: Vec<String>,
}
fn candidate(v: &Value) -> ResultOf<PluginCandidate> {
    let row: Row = serde_json::from_value(v.clone()).map_err(|_| ParseFailed)?;
    let id = numeric(&row.id).filter(|n| *n > 0).ok_or(ParseFailed)?;
    let origin_gid = row.gid.as_ref().and_then(|v| match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        _ => numeric(v).map(|n| n.to_string()),
    });
    let extra = serde_json::json!({"origin_provider": row.provider, "origin_gid": origin_gid});
    Ok(PluginCandidate {
        provider: "chaika".into(),
        external_id: id.to_string(),
        extra_json: Some(extra.to_string()),
        title: row.title,
        title_jpn: row.title_jpn,
        category: row.category,
        page_count: row
            .filecount
            .as_ref()
            .and_then(numeric)
            .and_then(|n| n.try_into().ok()),
        posted_at: row
            .posted
            .as_ref()
            .and_then(numeric)
            .and_then(|n| n.try_into().ok()),
        language: row
            .tags
            .iter()
            .find_map(|s| s.strip_prefix("language:").map(str::to_owned)),
        tags_preview: row.tags,
    })
}
impl Plugin for Chaika {
    fn info(&self) -> &'static PluginInfo {
        &PluginInfo {
            id: "chaika",
            name: "Chaika / Panda Backup",
            description: "标题搜索、画廊编号或 E-Hentai 编号",
            supported_kinds: &[WorkKind::Comic],
            allowed_hosts: &["panda.chaika.moe"],
            supports_search: true,
            supports_direct_lookup: true,
            offline: false,
            default_enabled: true,
        }
    }
    fn search(&self, q: &str) -> ResultOf<PluginRequest> {
        query_url("https://panda.chaika.moe/jsearch/?gsp=&title=", q)
    }
    fn candidates(&self, body: &str) -> ResultOf<Vec<PluginCandidate>> {
        let json: Value = serde_json::from_str(body).map_err(|_| ParseFailed)?;
        let rows = json["galleries"].as_array().ok_or(ParseFailed)?;
        rows.iter().take(15).map(candidate).collect()
    }
    fn lookup(&self, input: &str) -> ResultOf<PluginRequest> {
        let (param, id) = key(input)?;
        Ok(PluginRequest::get(format!(
            "https://panda.chaika.moe/api/?{param}={id}"
        )))
    }
    fn metadata(&self, input: &str, body: &str) -> ResultOf<PluginMetadata> {
        let (param, id) = key(input)?;
        let field = if param == "gid" { "gid" } else { "id" };
        let json: Value = serde_json::from_str(body).map_err(|_| ParseFailed)?;
        let rows = json
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_else(|| std::slice::from_ref(&json));
        if !rows.iter().any(|r| numeric(&r[field]).is_some()) {
            return Err(ParseFailed);
        }
        let row = rows
            .iter()
            .find(|r| numeric(&r[field]) == Some(id))
            .ok_or(NotFound)?;
        let c = candidate(row)?;
        Ok(PluginMetadata {
            provider: c.provider,
            external_id: c.external_id,
            extra_json: c.extra_json,
            title: c.title,
            title_jpn: c.title_jpn,
            category: c.category,
            page_count: c.page_count,
            raw_tags: c.tags_preview,
        })
    }
}
