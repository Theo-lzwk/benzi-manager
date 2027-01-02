//! 仅显式投影移动端字段，不序列化仓库对象。
use super::*;
use benzi_core::{
    db::repo::{
        editions::{EditionFormat, EditionStatus, Progress},
        *,
    },
    error::DbError,
    gloss,
    query::{self, LibraryQuery, SortKey, StatusFilter},
};
use routes::{parse, ApiError, Params};
use rusqlite::Connection;
use serde_json::{json, Value};
type ResultValue = Result<Value, ApiError>;
pub(super) fn rev(
    f: &editions::EditionFile,
    fp: Option<editions::Fingerprint>,
    s: &settings::Settings,
) -> String {
    benzi_core::thumbs::cover_rev(
        fp,
        f.size_bytes,
        f.mtime_ns,
        s.thumb_size,
        s.thumb_quality as u8,
    )
}
pub(super) fn progress(p: Option<Progress>) -> Value {
    p.map(|p| json!({"page":p.page,"pageCount":p.page_count,"updatedAt":p.updated_at}))
        .unwrap_or_default()
}
pub(super) fn media(p: Option<Progress>, kind: &str) -> Value {
    let mut v = progress(p);
    if v.is_null() || kind != "comic" {
        return Value::Null;
    }
    v["kind"] = json!(kind);
    v
}
pub(super) fn filename(name: &str) -> &str {
    name.rsplit(['\\', '/']).next().unwrap_or_default()
}
fn tag(t: &tags::Tag) -> Value {
    json!({"id":t.id.0,"name":t.name,"namespace":t.namespace,"workCount":t.work_count})
}
fn collection_query(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| {
            matches!(
                k.as_str(),
                "expandAliases"
                    | "text"
                    | "rootId"
                    | "includeTags"
                    | "excludeTags"
                    | "ratingMin"
                    | "ratingMax"
                    | "unrated"
                    | "formats"
                    | "seriesId"
                    | "status"
                    | "sort"
                    | "descending"
                    | "randomSeed"
            )
        })
    }
    v
}
fn card(app: &Business<'_>, c: editions::CardFields, s: &settings::Settings) -> Value {
    json!({
    "workId": c.work_id.0,
    "editionId": c.edition_id.0,
    "kind": c.kind,
    "title": c.title,
    "rating": c.rating,
    "pageCount": c.file.page_count,
    "format": c.format.as_str(),
    "available": c.status==EditionStatus::Ok&&app.backend.volume_mount(c.volume_id).is_some(),
    "coverRev": benzi_core::thumbs::page_cover_rev(rev(&c.file,c.fingerprint,s),c.cover_page),
    "addedAt": c.added_at,
    "progress": progress(c.progress),
    "mediaProgress": media(c.progress,&c.kind),
    "tags": c.tags.iter().map(|t|json!({
    "id": t.id.0,
    "namespace": t.namespace,
    "name": t.name
    })).collect::<Vec<_>>()
    })
}
fn opt<T: std::str::FromStr>(p: &Params, key: &str) -> Result<Option<T>, ApiError> {
    p.get(key).map(|v| parse(v)).transpose()
}
fn limit(p: &Params, default: u32, max: u32) -> Result<u32, ApiError> {
    let n = opt(p, "limit")?.unwrap_or(default);
    if n == 0 || n > max {
        Err(ApiError::Bad)
    } else {
        Ok(n)
    }
}
fn filtered(app: &Business<'_>, p: &Params, facets: bool) -> ResultValue {
    let db = app.backend.db();
    let base = if let Some(id) = opt::<i64>(p, "collectionId")? {
        db.read(collections::list)?
            .into_iter()
            .find(|x| x.id == id)
            .ok_or(ApiError::Missing)?
            .query
    } else {
        Value::Null
    };
    filtered_query(app, p, facets, &base, false)
}
fn filtered_query(
    app: &Business<'_>,
    p: &Params,
    facets: bool,
    base: &Value,
    preview: bool,
) -> ResultValue {
    let db = app.backend.db();
    let text = [base["text"].as_str(), p.get("q").map(String::as_str)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let ids = |k: &str| -> Result<Vec<TagId>, ApiError> {
        if let Some(v) = p.get(k) {
            return v
                .split(',')
                .filter(|s| !s.is_empty())
                .map(|s| parse(s).map(TagId))
                .collect();
        }
        Ok(base[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_i64().map(TagId))
            .collect())
    };
    let include = ids("includeTags")?;
    let exclude = ids("excludeTags")?;
    let formats = base["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| match v.as_str() {
            Some("folder") => Ok(EditionFormat::Folder),
            Some("zip") => Ok(EditionFormat::Zip),
            Some("cbz") => Ok(EditionFormat::Cbz),
            _ => Err(ApiError::Bad),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let field = |k: &str| p.get(k).map(String::as_str).or_else(|| base[k].as_str());
    let min = opt(p, "ratingMin")?.or(base["ratingMin"].as_i64());
    let max = opt(p, "ratingMax")?.or(base["ratingMax"].as_i64());
    if [min, max]
        .into_iter()
        .flatten()
        .any(|n| !(1..=10).contains(&n))
        || min.zip(max).is_some_and(|(a, b)| a > b)
    {
        return Err(ApiError::Bad);
    }
    let q = LibraryQuery {
        text: (!text.is_empty()).then_some(text.as_str()),
        root: base["rootId"].as_i64().map(RootId),
        include: &include,
        exclude: &exclude,
        rating_min: min,
        rating_max: max,
        unrated: opt(p, "unrated")?
            .or(base["unrated"].as_bool())
            .unwrap_or(false),
        formats: &formats,
        series_id: opt(p, "seriesId")?
            .or(base["seriesId"].as_i64())
            .map(SeriesId),
        status: match field("status").unwrap_or("ok") {
            "ok" => StatusFilter::Ok,
            "missing" => StatusFilter::Missing,
            "all" => StatusFilter::All,
            _ => return Err(ApiError::Bad),
        },
        sort: match field("sort").unwrap_or("added") {
            "added" => SortKey::Added,
            "title" => SortKey::Title,
            "rating" => SortKey::Rating,
            "last_read" => SortKey::LastRead,
            "page_count" => SortKey::PageCount,
            "random" => SortKey::Random,
            _ => return Err(ApiError::Bad),
        },
        descending: opt(p, "desc")?
            .or(base["descending"].as_bool())
            .unwrap_or(true),
        seed: opt(p, "randomSeed")?
            .or(base["randomSeed"].as_u64())
            .unwrap_or(0),
    };
    let expand = opt(p, "expandAliases")?
        .or(base["expandAliases"].as_bool())
        .unwrap_or(true);
    if preview {
        return Ok(previews(
            &db.read(|c| query::collection_preview(c, &q, expand))?,
        ));
    }
    let offset = opt(p, "offset")?.unwrap_or(0usize);
    let n = limit(p, 40, 100)? as usize;
    Ok(db.read(|c| {
        let tx = c.unchecked_transaction()?;
        let mut ids = query::library_query_with_aliases(&tx, &q, expand)?;
        if let Some(kind) = p.get("kind") {
            let mut stmt = tx.prepare("SELECT id FROM works WHERE kind=?")?;
            let allowed = stmt
                .query_map([kind], |r| r.get::<_, WorkId>(0))?
                .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
            ids.retain(|id| allowed.contains(id));
        }
        if facets {
            return counts(&tx, &ids);
        }
        let mut ordinals = std::collections::HashMap::new();
        if let Some(series) = q.series_id {
            let mut stmt =
                tx.prepare("SELECT work_id, ordinal FROM work_series WHERE series_id=?")?;
            for row in stmt.query_map([series], |r| {
                Ok((r.get::<_, WorkId>(0)?, r.get::<_, Option<f64>>(1)?))
            })? {
                let (id, ordinal) = row?;
                ordinals.insert(id, ordinal);
            }
            ids.sort_by(|a, b| {
                let ordinal =
                    |id: &WorkId| ordinals.get(id).copied().flatten().unwrap_or(f64::INFINITY);
                ordinal(a).total_cmp(&ordinal(b)).then(a.0.cmp(&b.0))
            });
        }
        let total = ids.len();
        let s = settings::get(&tx)?;
        let page = ids.into_iter().skip(offset).take(n).collect::<Vec<_>>();
        let items = editions::cards_by_work_ids(&tx, &page)?
            .into_iter()
            .map(|c| {
                let id = c.work_id;
                let mut item = card(app, c, &s);
                if q.series_id.is_some() {
                    item["ordinal"] = json!(ordinals.get(&id));
                }
                item
            })
            .collect::<Vec<_>>();
        Ok(json!({"items":items,"total":total,"seriesOrdinals":q.series_id.is_some()}))
    })?)
}
fn counts(c: &Connection, ids: &[WorkId]) -> Result<Value, DbError> {
    let list = json!(ids.iter().map(|i| i.0).collect::<Vec<_>>()).to_string();
    let rows = |sql: &str,
                convert: fn(&rusqlite::Row<'_>) -> rusqlite::Result<Value>|
     -> rusqlite::Result<Vec<Value>> {
        let mut s = c.prepare(sql)?;
        let rows = s.query_map([&list], convert)?;
        rows.collect()
    };
    let tags = rows(
        "WITH hits AS (
            SELECT t.id,t.namespace,t.name,count(*) n FROM json_each(?) i
            JOIN work_tags w ON w.work_id=i.value JOIN tags t ON t.id=w.tag_id GROUP BY t.id
         ) SELECT * FROM (
            SELECT *,row_number() OVER(PARTITION BY namespace ORDER BY n DESC,id) pos FROM hits
         ) WHERE pos<=30 ORDER BY namespace,pos",
        |r| {
            Ok(json!({
            "id": r.get::<_,i64>(0)?,
            "namespace": r.get::<_,String>(1)?,
            "name": r.get::<_,String>(2)?,
            "count": r.get::<_,i64>(3)?
            }))
        },
    )?;
    let series = rows(
        "SELECT s.id,s.name,count(*) FROM json_each(?) i
         JOIN work_series w ON w.work_id=i.value JOIN series s ON s.id=w.series_id
         GROUP BY s.id ORDER BY 3 DESC LIMIT 30",
        |r| {
            Ok(json!({
            "id": r.get::<_,i64>(0)?,
            "name": r.get::<_,String>(1)?,
            "count": r.get::<_,i64>(2)?
            }))
        },
    )?;
    let ratings = rows(
        "SELECT rating,count(*) FROM json_each(?) i JOIN works w ON w.id=i.value GROUP BY 1",
        |r| Ok(json!({"rating":r.get::<_,Option<i64>>(0)?,"count":r.get::<_,i64>(1)?})),
    )?;
    Ok(json!({"total":ids.len(),"tags":tags,"series":series,"ratings":ratings}))
}
fn previews(rows: &[tags::PreviewCover]) -> Value {
    Value::Array(
        rows.iter()
            .map(|r| json!({"editionId":r.edition_id.0,"coverRev":r.cover_rev}))
            .collect(),
    )
}

pub(super) fn delete_history(app: &Business<'_>, id: i64) -> Result<(), ApiError> {
    app.backend
        .db()
        .write(move |tx| history::delete_session(tx, id))?;
    Ok(())
}

pub(super) fn remove_tag(app: &Business<'_>, id: i64, tag: i64) -> Result<(), ApiError> {
    let work = WorkId(id);
    app.backend.db().write(move |tx| {
        if !tags::remove(tx, work, TagId(tag), now())? {
            return Err(DbError::NotFound);
        }
        Ok(())
    })?;
    app.backend.notify_work_updated(work);
    app.backend.notify_suggestions_changed();
    Ok(())
}

pub(super) fn decide_tag(
    app: &Business<'_>,
    id: i64,
    tag: i64,
    accept: bool,
) -> Result<(), ApiError> {
    let work = WorkId(id);
    app.backend.db().write(move |tx| {
        if !suggestions::for_work(tx, work)?
            .iter()
            .any(|item| item.id == tag)
        {
            return Err(DbError::NotFound);
        }
        if accept {
            suggestions::accept(tx, &[tag], now())?;
        } else {
            suggestions::reject(tx, &[tag], now())?;
        }
        Ok(())
    })?;
    app.backend.notify_work_updated(work);
    app.backend.notify_suggestions_changed();
    Ok(())
}

pub(super) fn delete_series(app: &Business<'_>, id: i64) -> Result<(), ApiError> {
    let ids = app
        .backend
        .db()
        .write(move |tx| tags::series_delete(tx, SeriesId(id)))?;
    for work in ids {
        app.backend.notify_work_updated(work);
    }
    Ok(())
}
pub(super) fn series_cover(app: &Business<'_>, id: i64, data: Value) -> ResultValue {
    let edition = match data.get("editionId").ok_or(ApiError::Bad)? {
        Value::Null => None,
        n => Some(EditionId(n.as_i64().ok_or(ApiError::Bad)?)),
    };
    let (row, ids) = app.backend.db().write(move |tx| {
        let series = SeriesId(id);
        Ok((
            tags::series_set_cover(tx, series, edition)?,
            tags::series_members(tx, series)?,
        ))
    })?;
    for work in ids {
        app.backend.notify_work_updated(work);
    }
    Ok(
        json!({"seriesId":id,"coverEditionId":row.cover_edition_id.map(|e|e.0),"coverRev":row.cover_rev}),
    )
}
pub(super) fn rename_series(app: &Business<'_>, id: i64, data: Value) -> ResultValue {
    let name = data["name"]
        .as_str()
        .ok_or(ApiError::Bad)?
        .trim()
        .to_owned();
    let input = name.clone();
    let ids = app
        .backend
        .db()
        .write(move |tx| tags::rename_series(tx, SeriesId(id), &input))?;
    for work in ids {
        app.backend.notify_work_updated(work);
    }
    Ok(json!({"seriesId":id,"name":name}))
}
pub(super) fn library(app: &Business<'_>, what: &str, p: &Params, data: Value) -> ResultValue {
    let db = app.backend.db();
    match what {
        "series" => {
            let n = limit(p, 50, 200)?;
            let rows = db.read(|c| tags::list_series(c, p.get("q").map(String::as_str), n))?;
            Ok(
                json!({"items":rows.iter().map(|r|json!({"seriesId":r.id.0,"name":r.name,"workCount":r.work_count,"coverEditionId":r.cover_edition_id.map(|id|id.0),"coverRev":r.cover_rev,"previewCovers":previews(&r.preview_covers)})).collect::<Vec<_>>()}),
            )
        }
        "works" | "facets" => filtered(app, p, what == "facets"),
        "collections" => Ok(json!({
               "items": db.read(collections::list)?.into_iter().map(|x|{
        let covers=filtered_query(app,&Params::new(),false,&x.query,true)?;
        Ok(json!({
        "previewCovers":covers,
               "id": x.id,
               "name": x.name,
               "query": collection_query(x.query),
               "tags": x.tags.iter().map(tag).collect::<Vec<_>>(),
               "seriesName": x.series_name
               }))}).collect::<Result<Vec<_>,ApiError>>()?
               })),
        "tags" => {
            let n = limit(p, 50, 200)?;
            let ns = p
                .get("namespace")
                .map(|v| serde_json::from_value(json!(v)))
                .transpose()
                .map_err(|_| ApiError::Bad)?;
            let tags = db.read(|c| tags::list(c, ns, p.get("q").map(String::as_str), n as u16))?;
            Ok(json!({"items":tags.iter().map(tag).collect::<Vec<_>>()}))
        }
        "history" => {
            let before = match (opt(p, "beforeEndedAt")?, opt(p, "beforeId")?) {
                (Some(ended_at), Some(id)) => Some(history::HistoryCursor { ended_at, id }),
                (None, None) => None,
                _ => return Err(ApiError::Bad),
            };
            let n = limit(p, 40, 100)?;
            let page = db.read(|c| {
                history::list(c, before, n.into(), |v| {
                    app.backend.volume_mount(v).is_some()
                })
            })?;
            Ok(json!({
            "entries": page.entries.iter().map(|e|json!({
            "id": e.session_id,
            "sessionId": e.session_id,
            "workId": e.work_id.0,
            "editionId": e.edition_id.0,
            "title": e.title,
            "coverRev": e.cover_rev,
            "startedAt": e.started_at,
            "endedAt": e.ended_at,"sessionCount":e.session_count,
            "startPage": e.start_page,
            "endPage": e.end_page,
            "maxPage": e.max_page,
            "pageCount": e.page_count,
            "pagesTurned": e.pages_turned,
            "available": e.available
            })).collect::<Vec<_>>(),
            "next": page.next.map(|x|json!({
            "endedAt": x.ended_at,
            "id": x.id
            }))
            }))
        }
        "favorites" => {
            let offset = opt(p, "offset")?.unwrap_or(0);
            if p.get("groupBy").is_some_and(|v| v == "work") {
                let work = opt(p, "workId")?.map(WorkId);
                let max = if work.is_some() { 60 } else { 20 };
                let n = limit(p, max, max)?;
                return Ok(db.read(|c| {
                    let tx = c.unchecked_transaction()?;
                    let page = favorites::grouped(&tx, work, offset, n)?;
                    let mut by_work = std::collections::HashMap::<i64, Vec<Value>>::new();
                    for item in favorite_items(app, &tx, page.items)? {
                        if let Some(id) = item["workId"].as_i64() {
                            by_work.entry(id).or_default().push(item);
                        }
                    }
                    let groups = page
                        .groups
                        .into_iter()
                        .map(|(id, count)| {
                            let items = by_work.remove(&id.0).unwrap_or_default();
                            json!({"workId":id.0,"count":count,"items":items})
                        })
                        .collect::<Vec<_>>();
                    Ok(json!({"groupedByWork":true,"workCount":page.work_count,
                        "favoriteCount":page.favorite_count,"groups":groups}))
                })?);
            }
            let n = limit(p, 60, 200)?;
            Ok(db.read(|c| {
                let (total, items) = favorites::list(c, offset, n)?;
                Ok(json!({"total":total,"items":favorite_items(app,c,items)?}))
            })?)
        }
        "gloss" => {
            let texts: Vec<String> =
                serde_json::from_value(data["texts"].clone()).map_err(|_| ApiError::Bad)?;
            if texts.len() > 64 || texts.iter().any(|s| s.chars().count() > 512) {
                return Err(ApiError::Bad);
            }
            Ok(db.read(|c| {
                let items = texts
                    .iter()
                    .map(|text| {
                        let segments = gloss::annotate_with(text, |word| {
                            gloss::cache::lookup(c, word).ok().flatten().flatten()
                        });
                        segments
                            .into_iter()
                            .flat_map(|s| {
                                if s.gloss.is_none() {
                                    gloss::annotate(&s.text)
                                } else {
                                    vec![s]
                                }
                            })
                            .map(|s| json!({"text":s.text,"gloss":s.gloss}))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>();
                Ok(json!({"items":items}))
            })?)
        }
        _ => Err(ApiError::Missing),
    }
}
pub(super) fn work(app: &Business<'_>, id: WorkId, rest: &[&str], data: Value) -> ResultValue {
    let db = app.backend.db();
    let result = match rest {
        ["rating" | "rating-v2"] => {
            if data["ratingVersion"] != 2 {
                return Err(ApiError::Bad);
            }
            let rating: Option<i64> =
                serde_json::from_value(data.get("rating").ok_or(ApiError::Bad)?.clone())
                    .map_err(|_| ApiError::Bad)?;
            if rating.is_some_and(|r| !(1..=10).contains(&r)) {
                return Err(ApiError::Bad);
            }
            if db
                .write(move |tx| {
                    works::set_rating(tx, &works::WorkSelection::new(vec![id])?, rating, now())
                })?
                .is_empty()
            {
                return Err(ApiError::Missing);
            }
            json!({"workId":id.0,"rating":rating,"ratingVersion":2})
        }
        ["notes"] => {
            let notes: Option<String> =
                serde_json::from_value(data.get("notes").ok_or(ApiError::Bad)?.clone())
                    .map_err(|_| ApiError::Bad)?;
            let (notes, time) =
                db.write(move |tx| works::set_notes(tx, id, notes.as_deref(), now()))?;
            json!({"notes":notes,"notesUpdatedAt":time})
        }
        [] => {
            return Ok(db.read(|c| {
                let tx = c.unchecked_transaction()?;
                let d = query::work_detail(&tx, id)?;
let last_read:Option<i64>=tx.query_row("SELECT max(p.updated_at) FROM progress p JOIN editions e ON e.id=p.edition_id WHERE e.work_id=?",[id],|r|r.get(0))?;
                let s = settings::get(&tx)?;
                let mut editions = vec![];
                for (e, v) in d.editions {
                    let p = editions::get_progress(&tx, e.id)?;
                    let reason = if e.status != EditionStatus::Ok {
                        Some(e.status.as_str())
                    } else if app.backend.volume_mount(v).is_none() {
                        Some("volume_offline")
                    } else {
                        None
                    };
                    editions.push(json!({
                    "id": e.id.0,
                    "adPages":benzi_core::ads::pages(&tx,e.id)?,
                    "name": filename(&e.location.name),
                    "format": e.format.as_str(),
                    "pageCount": e.file.page_count,
                    "sizeBytes": e.file.size_bytes,
                    "available": reason.is_none(),
                    "unavailableReason": reason,
                    "coverRev": benzi_core::thumbs::page_cover_rev(rev(&e.file,e.fingerprint,&s),benzi_core::thumbs::cover_page(&tx,e.id,e.file.page_count)?),
                    "progress": progress(p),
                    "mediaProgress": media(p,&d.kind)
                    }))
                }
                Ok(json!({
                "workId": id.0,
                "kind": d.kind,
                "title": d.card.title,"addedAt":d.card.added_at,"lastReadAt":last_read,
                "rating": d.card.rating,
                "ratingSource": d.rating_source,
                "acquiredAt": d.acquired_at,
                "notes": d.notes,
                "notesUpdatedAt": d.notes_updated_at,
                "suggestions": suggestions::for_work(&tx,id)?.iter().map(|item|json!({
                    "id":item.id,"namespace":item.namespace,"name":item.name,"source":item.origin.as_str(),"confidence":item.confidence
                })).collect::<Vec<_>>(),
                "editions": editions,
                "tags": d.tags.iter().map(|t|json!({
                "id": t.tag.id.0,
                "namespace": t.tag.namespace,
                "name": t.tag.name,
                "source": t.source.as_str(),
                "confirmed": t.confirmed
                })).collect::<Vec<_>>(),
                "series": d.series.iter().map(|s|json!({
                "id": s.id,
                "name": s.name,
                "ordinal": s.ordinal
                })).collect::<Vec<_>>()
                }))
            })?)
        }
        _ => return Err(ApiError::Missing),
    };
    app.backend.notify_work_updated(id);
    Ok(result)
}

pub(super) fn manage(app: &Business<'_>, op: &str, data: Value) -> ResultValue {
    let raw = data["workIds"].as_array().ok_or(ApiError::Bad)?;
    if raw.is_empty() || raw.len() > if op == "trash" { 100 } else { 200 } {
        return Err(ApiError::Bad);
    }
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for value in raw {
        let id = value.as_i64().filter(|id| *id > 0).ok_or(ApiError::Bad)?;
        if seen.insert(id) {
            ids.push(WorkId(id))
        }
    }
    if op == "trash" {
        let (trashed, failed) = app
            .backend
            .trash_works(&ids)
            .map_err(|_| ApiError::Internal)?;
        return Ok(json!({"trashed":trashed,"failed":failed}));
    }
    let name = data["name"]
        .as_str()
        .ok_or(ApiError::Bad)?
        .trim()
        .to_owned();
    if !(1..=128).contains(&name.chars().count()) {
        return Err(ApiError::Bad);
    }
    let auto = match data.get("autoOrdinal") {
        Some(v) => v.as_bool().ok_or(ApiError::Bad)?,
        None => false,
    };
    let (row, assigned) = app.backend.db().write(move |tx| {
        works::add_series_batch(
            tx,
            &works::WorkSelection::new(ids.clone())?,
            &ids,
            &name,
            auto,
            now(),
        )
    })?;
    for id in &assigned {
        app.backend.notify_work_updated(*id)
    }
    Ok(json!({"seriesId":row.id.0,"name":row.name,"assigned":assigned.len()}))
}

fn favorite_items(
    app: &Business<'_>,
    c: &Connection,
    items: Vec<favorites::Favorite>,
) -> Result<Vec<Value>, DbError> {
    let settings = settings::get(c)?;
    let mut out = vec![];
    let ids = items.iter().filter_map(|f| f.edition).collect::<Vec<_>>();
    let cards = editions::cards_by_edition_ids(c, &ids)?
        .into_iter()
        .map(|c| (c.edition_id, c))
        .collect::<std::collections::HashMap<_, _>>();
    for f in items {
        let card = f.edition.and_then(|id| cards.get(&id));
        let available = card.is_some_and(|x| {
            x.status == EditionStatus::Ok && app.backend.volume_mount(x.volume_id).is_some()
        });
        out.push(json!({
                    "id": f.id,
                    "workId": f.work.0,
                    "editionId": f.edition.map(|e|e.0),
                    "pageIndex": f.page,
                    "title": f.title,
                    "pageName": filename(&f.name),
                    "createdAt": f.created,
                    "available": available,
                    "coverRev": card.map(|x|benzi_core::thumbs::page_cover_rev(rev(&x.file,x.fingerprint,&settings),x.cover_page))
                    }));
    }
    Ok(out)
}
