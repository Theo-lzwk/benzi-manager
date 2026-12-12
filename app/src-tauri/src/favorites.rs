use crate::{
    error::{database, error, with_cause},
    events::Event,
    library::check_reader_edition,
    state::{now_ms, Service},
};
use benzi_core::{
    db::repo::{
        editions::{self, EditionFormat, EditionStatus},
        favorites::{self, Favorite},
        EditionId, WorkId,
    },
    error::ErrorCode,
    pages::{self, EditionLocation},
    query,
};
use benzi_ipc::{self as wire, IpcError};
use std::collections::HashMap;

fn names(location: &EditionLocation) -> Result<Vec<String>, IpcError> {
    match location.format {
        EditionFormat::Folder => pages::list_folder_pages(&location.path)
            .map(|rows| rows.into_iter().map(|p| p.name).collect()),
        EditionFormat::Zip | EditionFormat::Cbz => pages::zip_index(&location.path).map(|zip| {
            zip.pages
                .iter()
                .map(|&i| zip.entries[i].name.clone())
                .collect()
        }),
    }
    .map_err(|e| with_cause(e.code(), &e))
}

fn dto(f: Favorite, available: bool) -> wire::FavoriteDto {
    wire::FavoriteDto {
        id: f.id,
        work_id: wire::WorkId(f.work.0),
        work_title: f.title,
        edition_id: f.edition.map(|id| wire::EditionId(id.0)),
        page: f.page,
        page_name: f.name,
        created_at: f.created,
        available,
    }
}

impl Service {
    pub(crate) fn favorites_add(
        &self,
        args: wire::ProgressArgs,
    ) -> Result<wire::FavoriteDto, IpcError> {
        let id = EditionId(args.edition_id.0);
        let (edition, source) = self
            .edition_now(id)
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let name = names(&self.edition_location(&source)?)?
            .into_iter()
            .nth(args.page as usize)
            .ok_or_else(|| error(ErrorCode::InvalidArgument))?;
        let (item, added) = self
            .db
            .write(move |tx| {
                let work = check_reader_edition(tx, &edition, &source)?.work_id;
                let added = favorites::insert(tx, work, Some(id), &name, args.page, now_ms())?;
                Ok((favorites::by_name(tx, work, &name)?, added))
            })
            .map_err(database)?;
        if added {
            self.events.send(Event::Favorites);
        }
        Ok(dto(item, true))
    }

    pub(crate) fn favorites_remove(&self, args: wire::FavoriteArgs) -> Result<(), IpcError> {
        if self
            .db
            .write(move |tx| favorites::remove(tx, args.id))
            .map_err(database)?
        {
            self.events.send(Event::Favorites);
        }
        Ok(())
    }

    fn candidates(&self, work: WorkId) -> Result<Vec<(EditionId, pages::EditionSource)>, IpcError> {
        self.db
            .read(|c| {
                let view = c.unchecked_transaction()?;
                let mut result = Vec::new();
                for (e, _) in editions::list_for_work(&view, work)? {
                    if e.status == EditionStatus::Ok {
                        if let Some(source) = query::edition_source(&view, e.id)? {
                            result.push((e.id, source));
                        }
                    }
                }
                Ok(result)
            })
            .map_err(database)
    }

    pub(crate) fn favorites_list(
        &self,
        args: wire::FavoritesListArgs,
    ) -> Result<wire::FavoritesPage, IpcError> {
        let (total, rows) = self
            .db
            .read(|c| favorites::list(c, args.offset, args.limit))
            .map_err(database)?;
        let mut availability = HashMap::new();
        let mut items = Vec::new();
        for f in rows {
            let available = match availability.entry(f.work) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    *entry.insert(self.candidates(f.work)?.iter().any(|(_, s)| {
                        self.edition_location(s)
                            .and_then(|l| names(&l))
                            .is_ok_and(|p| !p.is_empty())
                    }))
                }
            };
            items.push(dto(f, available));
        }
        Ok(wire::FavoritesPage { total, items })
    }

    pub(crate) fn favorites_open(
        &self,
        args: wire::FavoriteArgs,
    ) -> Result<Option<wire::FavoriteTarget>, IpcError> {
        let Some(f) = self
            .db
            .read(|c| favorites::get(c, args.id))
            .map_err(database)?
        else {
            return Ok(None);
        };
        let mut candidates = self.candidates(f.work)?;
        candidates.sort_by_key(|(id, _)| Some(*id) != f.edition);
        let mut fallback = None;
        for (id, source) in candidates {
            let Ok(pages) = self.edition_location(&source).and_then(|l| names(&l)) else {
                continue;
            };
            if pages.is_empty() {
                continue;
            }
            let target = |page| wire::FavoriteTarget {
                edition_id: wire::EditionId(id.0),
                page,
            };
            if let Some(index) = pages.iter().position(|name| *name == f.name) {
                return Ok(Some(target(index as u32)));
            }
            fallback.get_or_insert_with(|| target(f.page.min((pages.len() - 1) as u32)));
        }
        Ok(fallback)
    }

    pub(crate) fn favorites_of_edition(
        &self,
        args: wire::EditionArgs,
    ) -> Result<Vec<wire::FavoritePage>, IpcError> {
        let id = EditionId(args.edition_id.0);
        let rows = self
            .db
            .read(|c| favorites::for_edition(c, id))
            .map_err(database)?;
        if rows.is_empty() {
            return Ok(vec![]);
        }
        let (_, source) = self
            .edition_now(id)
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let pages = names(&self.edition_location(&source)?)?;
        if pages.is_empty() {
            return Ok(vec![]);
        }
        let indices: HashMap<_, _> = pages
            .iter()
            .enumerate()
            .map(|(i, n)| (n, i as u32))
            .collect();
        let mut items: Vec<_> = rows
            .into_iter()
            .map(|f| wire::FavoritePage {
                id: f.id,
                page: indices
                    .get(&f.name)
                    .copied()
                    .unwrap_or_else(|| f.page.min((pages.len() - 1) as u32)),
            })
            .collect();
        items.sort_by_key(|f| (f.page, f.id));
        Ok(items)
    }
}
