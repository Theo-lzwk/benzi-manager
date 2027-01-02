use super::*;
use crate::routes::{output, parse, ApiError, Params, Reply};
use axum::response::IntoResponse;
use benzi_core::{
    ads,
    db::repo::{
        editions::{self, EditionFormat, EditionStatus, Progress},
        favorites, history, thumbs, EditionId,
    },
    error::DbError,
    pages::{self, EditionLocation, ImageMime},
    query,
    thumbs::{page_dimensions, render_page_webp, PageThumbKey},
};
use bytes::Bytes;
use http::{header, HeaderMap, StatusCode};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::collections::VecDeque;

#[derive(Clone)]
struct Image {
    bytes: Bytes,
    mime: &'static str,
    mode: &'static str,
}
#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<(String, Image)>,
    size: usize,
    #[cfg(test)]
    pub hits: usize,
}
impl Cache {
    fn get(&mut self, key: &str) -> Option<Image> {
        let i = self.entries.iter().position(|(k, _)| k == key)?;
        let item = self.entries.remove(i)?;
        let result = item.1.clone();
        self.entries.push_front(item);
        #[cfg(test)]
        {
            self.hits += 1;
        }
        Some(result)
    }
    fn add(&mut self, key: String, image: Image) {
        const MAX: usize = 64 * 1024 * 1024;
        if image.bytes.len() > MAX || self.entries.iter().any(|(k, _)| *k == key) {
            return;
        }
        self.size += image.bytes.len();
        while self.size > MAX || self.entries.len() >= 4096 {
            if let Some((_, old)) = self.entries.pop_back() {
                self.size -= old.bytes.len()
            } else {
                break;
            }
        }
        self.entries.push_front((key, image))
    }
}
fn names(loc: &EditionLocation) -> Result<Vec<String>, ApiError> {
    match loc.format {
        EditionFormat::Folder => {
            pages::list_folder_pages(&loc.path).map(|p| p.into_iter().map(|x| x.name).collect())
        }
        _ => pages::zip_index(&loc.path)
            .map(|z| z.pages.iter().map(|&i| z.entries[i].name.clone()).collect()),
    }
    .map_err(|_| ApiError::Missing)
}
fn sync(app: &Business<'_>, c: &editions::CardFields, data: Value) -> Reply {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Input {
        page: u32,
        client_updated_at: Option<i64>,
        #[serde(default)]
        force: bool,
    }
    let input: Input = serde_json::from_value(data).map_err(|_| ApiError::Bad)?;
    let id = c.edition_id;
    let work = c.work_id;
    let (p, applied) = app.backend.db().write(move |tx| {
        let e = editions::get(tx, id)?
            .filter(|e| e.work_id == work && e.file.page_count > 0)
            .ok_or(DbError::NotFound)?;
        if let Some(old) = editions::get_progress(tx, id)? {
            if !input.force && input.client_updated_at.is_some_and(|t| old.updated_at > t) {
                return Ok((old, false));
            }
        }
        let p = Progress {
            edition_id: id,
            page: i64::from(input.page).min(e.file.page_count - 1),
            page_count: e.file.page_count,
            updated_at: now(),
        };
        history::set_progress(tx, p)?;
        Ok((p, true))
    })?;
    if applied {
        app.backend.notify_work_updated(work)
    }
    let mut v = dto::progress(Some(p));
    v["applied"] = json!(applied);
    Ok(output(v))
}
pub(super) fn comic(
    app: &Business<'_>,
    id: EditionId,
    rest: &[&str],
    params: Params,
    data: Value,
    h: &HeaderMap,
    can_record_open: bool,
) -> Reply {
    let db = app.backend.db();
    let (c, source, settings) = db.read(|conn| {
        let c = editions::cards_by_edition_ids(conn, &[id])?
            .pop()
            .filter(|c| c.kind == "comic")
            .ok_or(DbError::NotFound)?;
        Ok((
            c,
            query::edition_source(conn, id)?.ok_or(DbError::NotFound)?,
            settings::get(conn)?,
        ))
    })?;
    let rev = dto::rev(&c.file, c.fingerprint, &settings);
    if rest == ["progress"] {
        return sync(app, &c, data);
    }
    let work = c.work_id;
    let location = || {
        if c.status != EditionStatus::Ok {
            return Err(ApiError::Missing);
        }
        let mount = app
            .backend
            .root_mount(&source)
            .map_err(|_| ApiError::Missing)?;
        source.resolve(&mount).map_err(|_| ApiError::Missing)
    };
    if rest == ["pages"] || rest == ["favorites"] {
        let names = names(&location()?)?;
        let count = names.len() as u32;
        if count == 0 {
            return Err(ApiError::Missing);
        }
        let indexed_count = c.file.page_count;
        let verify = move |conn: &Connection| {
            if query::edition_source(conn, id)?.as_ref() != Some(&source)
                || editions::get(conn, id)?.is_none_or(|e| e.work_id != work || e.file != c.file)
            {
                return Err(DbError::NotFound);
            }
            Ok(())
        };
        if rest == ["favorites"] {
            let value = db.write(move |tx| {
                verify(tx)?;
                let i = data["page"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n < count)
                    .ok_or(DbError::InvalidArgument("page"))?;
                let name = &names[i as usize];
                favorites::insert(tx, work, Some(id), name, i, now())?;
                let f = favorites::by_name(tx, work, name)?;
                Ok(json!({
                    "id": f.id,
                    "workId": work.0,
                    "editionId": f.edition.map(|e|e.0),
                    "pageIndex": f.page,
                    "pageName": dto::filename(&f.name),
                    "createdAt": f.created
                }))
            })?;
            app.backend.notify_favorites_changed();
            return Ok(output(value));
        }
        let list = move |conn: &Connection| -> Result<Value, DbError> {
            let mut p = editions::get_progress(conn, id)?;
            if let Some(p) = &mut p {
                p.page_count = i64::from(count);
                p.page = p.page.clamp(0, p.page_count - 1)
            }
            let favorites = favorites::for_edition(conn, id)?
                .into_iter()
                .filter_map(|f| {
                    let index = names.iter().position(|n| n == &f.name)?;
                    Some(json!({"id":f.id,"pageName":dto::filename(&f.name),"pageIndex":index}))
                })
                .collect::<Vec<_>>();
            Ok(json!({
                "workId": work.0,
                "editionId": id.0,
                "kind": "comic",
                "title": c.title,
                "pageCount": count,
                "rev": rev,
                "currentPage": p.map_or(0,|p|p.page),
                "progressUpdatedAt": p.map(|p|p.updated_at),
                "mediaProgress": dto::media(p, "comic"),
                "adPages": ads::pages(conn,id)?,
                "favoritePages": favorites
            }))
        };
        let preview = params
            .get("preview")
            .is_some_and(|v| v == "1" || v == "true");
        let value = if can_record_open && !preview {
            let value = db.write(move |tx| {
                verify(tx)?;
                if indexed_count != i64::from(count) {
                    tx.execute("UPDATE editions SET page_count=?1 WHERE id=?2", (count, id))?;
                }
                history::open(tx, id, count, now())?;
                list(tx)
            })?;
            app.backend.notify_work_updated(work);
            value
        } else {
            // 访客、HEAD 和预览只在只读快照中回显实际页数，不校准索引或建立阅读历史。
            db.read(|conn| {
                let tx = conn.unchecked_transaction()?;
                verify(&tx)?;
                list(&tx)
            })?
        };
        return Ok(output(value));
    }
    let (index, mode) = match rest {
        ["cover"] => (0, "cover".to_owned()),
        ["thumb", i] => {
            let w: u32 = parse(params.get("w").map_or("192", String::as_str))?;
            if !matches!(w, 128 | 192 | 256 | 384 | 512) {
                return Err(ApiError::Bad);
            }
            (parse(i)?, format!("thumb{w}"))
        }
        ["pages", i] => {
            let q = params.get("quality").map_or("medium", String::as_str);
            if !matches!(q, "original" | "high" | "medium" | "data_saver") {
                return Err(ApiError::Bad);
            }
            (parse(i)?, q.to_owned())
        }
        _ => return Err(ApiError::Missing),
    };
    let rev = if mode == "cover" {
        benzi_core::thumbs::page_cover_rev(rev, c.cover_page)
    } else {
        rev
    };
    if app.version_required && params.get("v") != Some(&rev) {
        return Err(ApiError::Stale);
    }
    let key = format!("\"{}-{}-{rev}-{index}-{mode}\"", app.cache_scope, id.0);
    let cache = "no-store";
    let headers = [(header::CACHE_CONTROL, cache), (header::ETAG, &key)];
    if h.get(header::IF_NONE_MATCH)
        .and_then(|s| s.to_str().ok())
        .is_some_and(|s| {
            s.split(',')
                .any(|v| v.trim().trim_start_matches("W/") == key)
        })
    {
        return Ok((StatusCode::NOT_MODIFIED, headers).into_response());
    }
    let webp = |b: Bytes| Image {
        bytes: b,
        mime: "image/webp",
        mode: "webp",
    };
    let image = if mode == "cover" {
        let cover = app
            .backend
            .thumbs()
            .read(|conn| thumbs::get_for_page(conn, id, c.cover_page))?
            .filter(|x| x.rev == rev)
            .ok_or(ApiError::Missing)?;
        webp(cover.bytes.into())
    } else {
        let loc = location()?;
        let read =
            || pages::read_page_cached(&loc, index, &app.backend.catalogs()).map_err(|e| e.code());
        if let Some(w) = mode.strip_prefix("thumb") {
            let key = PageThumbKey {
                id,
                rev,
                index,
                width: parse(w)?,
            };
            let b = app
                .backend
                .page_thumbs()
                .get(key, read)
                .map_err(|_| ApiError::Missing)?;
            webp(Bytes::from_owner(b))
        } else {
            let cached = app
                .shared
                .images
                .lock()
                .map_err(|_| ApiError::Internal)?
                .get(&key);
            if let Some(img) = cached {
                img
            } else {
                let page = read().map_err(|_| ApiError::Missing)?;
                let (edge, quality) = match mode.as_str() {
                    "high" => (2200, 88),
                    "medium" => (1600, 80),
                    "data_saver" => (1200, 72),
                    _ => (0, 0),
                };
                let img = if edge == 0
                    || page.mime == ImageMime::Gif
                    || matches!(page.mime, ImageMime::Jpeg | ImageMime::WebP)
                        && page.bytes.len() <= 200 * 1024
                        && page_dimensions(&page.bytes).is_some_and(|(w, h)| w.max(h) <= edge)
                {
                    Image {
                        bytes: page.bytes.into(),
                        mime: page.mime.as_str(),
                        mode: "original",
                    }
                } else {
                    webp(
                        render_page_webp(&page.bytes, edge, quality)
                            .map_err(|_| ApiError::Missing)?
                            .into(),
                    )
                };
                app.shared
                    .images
                    .lock()
                    .map_err(|_| ApiError::Internal)?
                    .add(key.clone(), img.clone());
                img
            }
        }
    };
    Ok((
        headers,
        [
            ("content-type", image.mime),
            ("x-benzi-image-mode", image.mode),
        ],
        image.bytes,
    )
        .into_response())
}
