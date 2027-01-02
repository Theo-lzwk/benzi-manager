use crate::{
    dto,
    error::{database, error, job, with_cause},
    state::{cover_limit, now_ms, Service},
};
use benzi_core::{
    db::repo::{
        duplicates, editions, history, settings, tag_aliases, tags, works, EditionId, RootId,
        SeriesId, TagId, WorkId,
    },
    error::{DbError, ErrorCode},
    pages::{self, EditionLocation, EditionSource},
    query,
};
use benzi_ipc as wire;
use benzi_ipc::IpcError;
use rusqlite::{params, Transaction};
use std::{collections::HashSet, path::Path, sync::Mutex};

pub(crate) mod tag_operations;

fn duplicate_kind(kind: wire::DuplicateKind) -> duplicates::Kind {
    match kind {
        wire::DuplicateKind::Exact => duplicates::Kind::Exact,
        wire::DuplicateKind::Versions => duplicates::Kind::Versions,
        wire::DuplicateKind::Suspected => duplicates::Kind::Suspected,
    }
}

// 两类删除共用版本互斥。不同运行对象中的同号版本互不阻塞。
struct RemovalGuard<'a>(&'a Mutex<HashSet<i64>>, i64);
impl<'a> RemovalGuard<'a> {
    fn acquire(removing: &'a Mutex<HashSet<i64>>, id: i64) -> Result<Self, IpcError> {
        if !removing
            .lock()
            .map_err(|_| error(ErrorCode::Busy))?
            .insert(id)
        {
            return Err(error(ErrorCode::Busy));
        }
        Ok(Self(removing, id))
    }
}
impl Drop for RemovalGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut ids) = self.0.lock() {
            ids.remove(&self.1);
        }
    }
}
#[test]
fn removal_guard_blocks_concurrent_trash_and_releases() {
    let first = Mutex::default();
    let other = Mutex::default();
    let guard = RemovalGuard::acquire(&first, -100).unwrap();
    assert!(RemovalGuard::acquire(&first, -100).is_err());
    assert!(RemovalGuard::acquire(&other, -100).is_ok());
    drop(guard);
    assert!(RemovalGuard::acquire(&first, -100).is_ok());
}
fn removal_error(e: DbError) -> IpcError {
    match e {
        DbError::Recycle(code, message) => IpcError::new(crate::error::wire_code(code), message),
        _ => database(e),
    }
}

impl Service {
    pub(crate) fn ads_removal_preview(
        &self,
        args: wire::EditionArgs,
    ) -> Result<wire::AdRemoval, IpcError> {
        let probe = self.probe.clone();
        let plan = self
            .db
            .read(move |conn| {
                benzi_core::ad_removal::preview(conn, EditionId(args.edition_id.0), |serial| {
                    probe
                        .mounted_volumes()
                        .ok()?
                        .volumes
                        .into_iter()
                        .find(|v| v.serial == serial)
                        .map(|v| v.mount)
                })
            })
            .map_err(removal_error)?;
        Ok(wire::AdRemoval {
            edition_id: wire::EditionId(plan.id.0),
            path: plan
                .path
                .to_str()
                .ok_or_else(|| error(ErrorCode::InvalidArgument))?
                .into(),
            folder: plan.folder,
            pages: plan.pages,
            revision: plan.revision,
        })
    }
    pub(crate) fn ads_remove_pages(&self, args: wire::AdRemoval) -> Result<u32, IpcError> {
        let _guard = RemovalGuard::acquire(&self.removing_editions, args.edition_id.0)?;
        let probe = self.probe.clone();
        let plan = benzi_core::ad_removal::Plan {
            id: EditionId(args.edition_id.0),
            path: args.path.into(),
            folder: args.folder,
            pages: args.pages,
            revision: args.revision,
        };
        let removal = self
            .db
            .write(move |tx| {
                benzi_core::ad_removal::execute(
                    tx,
                    plan,
                    |serial| {
                        probe
                            .mounted_volumes()
                            .ok()?
                            .volumes
                            .into_iter()
                            .find(|v| v.serial == serial)
                            .map(|v| v.mount)
                    },
                    &benzi_platform::recycle::SystemRecycle,
                )
            })
            .map_err(removal_error)?;
        self.wake();
        self.events.updated(wire::WorkId(removal.work.0));
        removal
            .result()
            .map_err(|message| IpcError::new(crate::error::wire_code(ErrorCode::Io), message))
    }
    pub(crate) fn edition_trash(&self, args: wire::EditionArgs) -> Result<(), IpcError> {
        self.edition_trash_for(args, None)
    }
    pub(crate) fn edition_trash_for(
        &self,
        args: wire::EditionArgs,
        expected: Option<WorkId>,
    ) -> Result<(), IpcError> {
        let _guard = RemovalGuard::acquire(&self.removing_editions, args.edition_id.0)?;
        let probe = self.probe.clone();
        let (work, removed) = self
            .db
            .write(move |tx| {
                // 远程批处理枚举版本后，作品归属可能已经改变。与回收操作在同一写事务中复核。
                if let Some(work) = expected {
                    let same: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM editions WHERE id=? AND work_id=?)",
                        (args.edition_id.0, work),
                        |row| row.get(0),
                    )?;
                    if !same {
                        return Err(DbError::NotFound);
                    }
                }
                benzi_core::db::repo::recycle::trash(
                    tx,
                    EditionId(args.edition_id.0),
                    |serial| {
                        probe
                            .mounted_volumes()
                            .ok()?
                            .volumes
                            .into_iter()
                            .find(|v| v.serial == serial)
                            .map(|v| v.mount)
                    },
                    &benzi_platform::recycle::SystemRecycle,
                )
            })
            .map_err(|e| match e {
                DbError::Recycle(code, message) => {
                    IpcError::new(crate::error::wire_code(code), message)
                }
                _ => error(e.code()),
            })?;
        let id = wire::WorkId(work.0);
        if removed {
            self.events.changes(vec![], vec![], vec![id]);
        } else {
            self.events.updated(id);
        }
        Ok(())
    }

    pub(crate) fn duplicates_list(
        &self,
        args: wire::DuplicatesListArgs,
    ) -> Result<Vec<wire::DuplicateGroup>, IpcError> {
        duplicates::list(
            &self.db,
            &self.thumbs,
            args.kind.map(duplicate_kind),
            args.include_ignored,
        )
        .map_err(database)?
        .into_iter()
        .map(|group| {
            Ok(wire::DuplicateGroup {
                kind: dto::enum_value(group.kind.as_str())?,
                key: group.key,
                member_ids: group.member_ids.into_iter().map(wire::EditionId).collect(),
                ignored: group.ignored,
                suggested: wire::EditionId(group.suggested.0),
                members: group
                    .members
                    .into_iter()
                    .map(|m| {
                        Ok(wire::DuplicateMember {
                            edition_id: wire::EditionId(m.id.0),
                            work_id: wire::WorkId(m.work.0),
                            title: m.title,
                            format: dto::enum_value(m.format.as_str())?,
                            page_count: m.pages,
                            size_bytes: m.size,
                            languages: m.languages,
                            attributes: m.attributes,
                            root_name: m.root,
                            rel_path: m.path,
                            added_at: m.added,
                            rating: m.rating.map(|n| n as i32),
                            cover_rev: m.rev,
                        })
                    })
                    .collect::<Result<_, IpcError>>()?,
            })
        })
        .collect()
    }

    pub(crate) fn duplicates_ignore(
        &self,
        args: wire::DuplicatesIgnoreArgs,
    ) -> Result<(), IpcError> {
        self.db
            .write(move |tx| {
                duplicates::ignore(
                    tx,
                    duplicate_kind(args.kind),
                    &args.key,
                    args.members.into_iter().map(|id| id.0).collect(),
                    now_ms(),
                )
            })
            .map_err(database)
    }

    pub(crate) fn duplicates_unignore(
        &self,
        args: wire::DuplicatesUnignoreArgs,
    ) -> Result<(), IpcError> {
        self.db
            .write(move |tx| {
                let members = args.members.iter().map(|id| id.0).collect::<Vec<_>>();
                duplicates::unignore(tx, duplicate_kind(args.kind), &args.key, &members)
            })
            .map_err(database)
    }

    pub(crate) fn stats_overview(
        &self,
        args: wire::StatsArgs,
    ) -> Result<wire::StatsOverview, IpcError> {
        self.db
            .read(|conn| {
                benzi_core::db::repo::stats::overview(conn, args.utc_offset_minutes, now_ms())
            })
            .map_err(database)
            .and_then(dto::stats_overview)
    }

    pub(crate) fn library_query(
        &self,
        args: wire::LibraryQuery,
    ) -> Result<wire::LibraryQueryResult, IpcError> {
        Self::validate_search_ratings(&args)?;
        let ids = self.with_search(|view| Self::read_library(&args, |q, e| view.list(q, e)))?;
        Ok(wire::LibraryQueryResult {
            total: ids.len() as u64,
            ids: ids.into_iter().map(|id| wire::WorkId(id.0)).collect(),
        })
    }

    pub(crate) fn library_facets(
        &self,
        args: wire::LibraryQuery,
    ) -> Result<wire::LibraryFacets, IpcError> {
        Self::validate_search_ratings(&args)?;
        let facets =
            self.with_search(|view| Self::read_library(&args, |q, e| view.facets(q, e)))?;
        Ok(wire::LibraryFacets {
            total: facets.total,
            formats: facets
                .formats
                .into_iter()
                .map(|(format, count)| {
                    Ok(wire::FormatCount {
                        format: dto::enum_value(format.as_str())?,
                        count,
                    })
                })
                .collect::<Result<_, IpcError>>()?,
            statuses: facets
                .statuses
                .into_iter()
                .map(|(status, count)| wire::StatusCount {
                    status: match status {
                        query::FacetStatus::Ok => wire::FacetStatus::Ok,
                        query::FacetStatus::Missing => wire::FacetStatus::Missing,
                    },
                    count,
                })
                .collect(),
            roots: facets
                .roots
                .into_iter()
                .map(|(id, count)| wire::RootCount {
                    root_id: wire::RootId(id.0),
                    count,
                })
                .collect(),
            ratings: facets
                .ratings
                .into_iter()
                .map(|(bucket, count)| wire::RatingCount { bucket, count })
                .collect(),
            series: facets
                .series
                .into_iter()
                .map(|row| wire::SeriesCount {
                    series_id: row.series_id.0,
                    name: row.name,
                    count: row.count,
                })
                .collect(),
            tags: facets
                .tags
                .into_iter()
                .map(tag_count)
                .collect::<Result<_, _>>()?,
        })
    }

    fn validate_search_ratings(args: &wire::LibraryQuery) -> Result<(), IpcError> {
        query::LibraryQuery::validate_ratings(
            dto::rating(args.rating_min)?,
            dto::rating(args.rating_max)?,
            args.unrated,
        )
        .map_err(database)
    }

    pub(crate) fn with_search<T>(
        &self,
        read: impl FnOnce(&query::DesktopView<'_>) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        if self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        let result =
            query::DesktopView::read_saved(&self.db, |view| Ok(read(&view))).map_err(database)?;
        if self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        result
    }

    pub(crate) fn read_library<T>(
        args: &wire::LibraryQuery,
        read: impl FnOnce(&query::LibraryQuery<'_>, bool) -> Result<T, DbError>,
    ) -> Result<T, IpcError> {
        let include = args
            .include_tags
            .iter()
            .map(|id| TagId(id.0))
            .collect::<Vec<_>>();
        let exclude = args
            .exclude_tags
            .iter()
            .map(|id| TagId(id.0))
            .collect::<Vec<_>>();
        let formats = args
            .formats
            .iter()
            .map(|format| match format {
                wire::EditionFormat::Folder => editions::EditionFormat::Folder,
                wire::EditionFormat::Zip => editions::EditionFormat::Zip,
                wire::EditionFormat::Cbz => editions::EditionFormat::Cbz,
            })
            .collect::<Vec<_>>();
        let query = query::LibraryQuery {
            text: args.text.as_deref(),
            root: args.root_id.map(|id| RootId(id.0)),
            include: &include,
            exclude: &exclude,
            rating_min: dto::rating(args.rating_min)?,
            rating_max: dto::rating(args.rating_max)?,
            unrated: args.unrated,
            formats: &formats,
            series_id: args.series_id.map(SeriesId),
            status: match args.status {
                wire::StatusFilter::Ok => query::StatusFilter::Ok,
                wire::StatusFilter::Missing => query::StatusFilter::Missing,
                wire::StatusFilter::All => query::StatusFilter::All,
            },
            sort: match args.sort {
                wire::SortKey::Added => query::SortKey::Added,
                wire::SortKey::Title => query::SortKey::Title,
                wire::SortKey::Rating => query::SortKey::Rating,
                wire::SortKey::LastRead => query::SortKey::LastRead,
                wire::SortKey::PageCount => query::SortKey::PageCount,
                wire::SortKey::Random => query::SortKey::Random,
            },
            descending: args.descending,
            seed: args.random_seed.unwrap_or(0),
        };
        read(&query, args.expand_aliases).map_err(database)
    }

    pub(crate) fn text_gloss(
        &self,
        args: wire::TextGlossArgs,
    ) -> Result<Vec<Vec<wire::Segment>>, IpcError> {
        if args.texts.len() > 500 {
            return Err(error(ErrorCode::InvalidArgument).with_detail("每次最多请求 500 条注音"));
        }
        Ok(self
            .gloss
            .annotate(&self.db, &self.events, &args.texts)?
            .into_iter()
            .map(|parts| {
                parts
                    .into_iter()
                    .map(|part| wire::Segment {
                        text: part.text,
                        gloss: part.gloss,
                    })
                    .collect()
            })
            .collect())
    }

    pub(crate) fn library_cards(
        &self,
        args: wire::CardsArgs,
    ) -> Result<Vec<wire::WorkCard>, IpcError> {
        if args.ids.len() > 200 {
            return Err(error(ErrorCode::InvalidArgument).with_detail("每次最多请求 200 张卡片"));
        }
        let ids = args
            .ids
            .into_iter()
            .map(|id| WorkId(id.0))
            .collect::<Vec<_>>();
        let (cards, opts) = self
            .db
            .read(|conn| {
                let view = conn.unchecked_transaction()?;
                Ok((
                    editions::cards_by_work_ids(&view, &ids)?,
                    settings::get(&view)?,
                ))
            })
            .map_err(database)?;
        cards
            .into_iter()
            .map(|card| {
                let online = self.is_online(card.volume_id);
                dto::card(card, online, &opts)
            })
            .collect()
    }

    pub(crate) fn work_get(&self, args: wire::WorkArgs) -> Result<wire::WorkDetail, IpcError> {
        let (row, opts) = self
            .db
            .read(|conn| {
                let view = conn.unchecked_transaction()?;
                Ok((
                    query::work_detail(&view, WorkId(args.work_id.0))?,
                    settings::get(&view)?,
                ))
            })
            .map_err(database)?;
        let folder_path = row
            .editions
            .first()
            .map(|(edition, _)| {
                let dir = Path::new(&edition.location.rel_path)
                    .parent()
                    .and_then(Path::to_str)
                    .unwrap_or_default();
                dir.split('/')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let online = self.is_online(row.card.volume_id);
        Ok(wire::WorkDetail {
            card: dto::card(row.card, online, &opts)?,
            editions: row
                .editions
                .into_iter()
                .map(|(edition, volume)| dto::edition(edition, self.is_online(volume)))
                .collect::<Result<_, _>>()?,
            tags: row
                .tags
                .into_iter()
                .map(dto::work_tag)
                .collect::<Result<_, _>>()?,
            series: row
                .series
                .into_iter()
                .map(|s| {
                    Ok(wire::WorkSeriesDto {
                        series_id: s.id,
                        name: s.name,
                        ordinal: s.ordinal,
                        source: dto::enum_value(s.source.as_str())?,
                    })
                })
                .collect::<Result<_, IpcError>>()?,
            folder_path,
            acquired_at: row.acquired_at,
            notes: row.notes,
            notes_updated_at: row.notes_updated_at,
            rating_source: row
                .rating_source
                .as_deref()
                .map(dto::enum_value)
                .transpose()?,
        })
    }

    pub(crate) fn work_set_notes(
        &self,
        args: wire::SetNotesArgs,
    ) -> Result<wire::WorkNotesDto, IpcError> {
        let (notes, notes_updated_at) = self
            .db
            .write(move |tx| {
                works::set_notes(tx, WorkId(args.work_id.0), args.notes.as_deref(), now_ms())
            })
            .map_err(database)?;
        self.events.updated(args.work_id);
        Ok(wire::WorkNotesDto {
            notes,
            notes_updated_at,
        })
    }

    pub(crate) fn work_set_rating(&self, args: wire::SetRatingArgs) -> Result<(), IpcError> {
        let rating = dto::rating(args.rating)?;
        let selected = work_selection(vec![args.work_id])?;
        self.db
            .write(move |tx| {
                if works::set_rating(tx, &selected, rating, now_ms())?.is_empty() {
                    return Err(DbError::NotFound);
                }
                Ok(())
            })
            .map_err(database)?;
        self.events.updated(args.work_id);
        Ok(())
    }

    pub(crate) fn work_add_tag(
        &self,
        args: wire::AddTagArgs,
    ) -> Result<wire::WorkTagDto, IpcError> {
        let namespace = core_namespace(args.namespace);
        let id = WorkId(args.work_id.0);
        let tag = self
            .db
            .write(move |tx| {
                require_work(tx, id)?;
                let now = now_ms();
                let tag_id = tags::get_or_create(tx, namespace, &args.name, now)?;
                tags::add_manual(tx, id, tag_id, now)?;
                query::work_tags(tx, id)?
                    .into_iter()
                    .find(|t| t.tag.id == tag_id)
                    .ok_or(DbError::NotFound)
            })
            .map_err(database)?;
        self.events.updated(args.work_id);
        self.events.suggestions_changed(&self.db);
        dto::work_tag(tag)
    }

    pub(crate) fn work_remove_tag(&self, args: wire::RemoveTagArgs) -> Result<(), IpcError> {
        let changed = self
            .db
            .write(move |tx| {
                let work = WorkId(args.work_id.0);
                require_work(tx, work)?;
                tags::remove(tx, work, TagId(args.tag_id.0), now_ms())
            })
            .map_err(database)?;
        if changed {
            self.events.updated(args.work_id);
            self.events.suggestions_changed(&self.db);
        }
        Ok(())
    }

    pub(crate) fn series_members(
        &self,
        args: wire::SeriesMembersArgs,
    ) -> Result<Vec<wire::WorkId>, IpcError> {
        self.db
            .read(|c| tags::series_members(c, SeriesId(args.series_id)))
            .map(|ids| ids.into_iter().map(|id| wire::WorkId(id.0)).collect())
            .map_err(database)
    }

    pub(crate) fn series_delete(&self, args: wire::SeriesMembersArgs) -> Result<(), IpcError> {
        let ids = self
            .db
            .write(move |tx| tags::series_delete(tx, SeriesId(args.series_id)))
            .map_err(database)?;
        self.works_updated(ids);
        Ok(())
    }
    pub(crate) fn series_set_cover(&self, args: wire::SeriesCoverArgs) -> Result<(), IpcError> {
        let id = SeriesId(args.series_id);
        let ids = self
            .db
            .write(move |tx| {
                tags::series_set_cover(tx, id, args.edition_id.map(|e| EditionId(e.0)))?;
                tags::series_members(tx, id)
            })
            .map_err(database)?;
        self.works_updated(ids);
        Ok(())
    }
    pub(crate) fn series_rename(
        &self,
        mut args: wire::SeriesRenameArgs,
    ) -> Result<wire::SeriesRenameArgs, IpcError> {
        args.name = args.name.trim().to_owned();
        let input = args.clone();
        let ids = self
            .db
            .write(move |tx| tags::rename_series(tx, SeriesId(input.series_id), &input.name))
            .map_err(database)?;
        self.events.changes(
            vec![],
            ids.into_iter().map(|id| wire::WorkId(id.0)).collect(),
            vec![],
        );
        Ok(args)
    }

    pub(crate) fn series_list(
        &self,
        args: wire::SeriesListArgs,
    ) -> Result<Vec<wire::SeriesDto>, IpcError> {
        let rows = self
            .db
            .read(|conn| tags::list_series(conn, args.query.as_deref(), args.limit.unwrap_or(20)))
            .map_err(database)?;
        Ok(rows.into_iter().map(series_dto).collect())
    }

    pub(crate) fn work_set_series(
        &self,
        args: wire::WorkSetSeriesArgs,
    ) -> Result<wire::WorkSeriesDto, IpcError> {
        let (id, name, ordinal) = self
            .db
            .write(move |tx| {
                works::set_series(
                    tx,
                    WorkId(args.work_id.0),
                    &args.name,
                    args.ordinal,
                    now_ms(),
                )
            })
            .map_err(database)?;
        self.events.updated(args.work_id);
        Ok(wire::WorkSeriesDto {
            series_id: id.0,
            name,
            ordinal,
            source: wire::SeriesSource::Manual,
        })
    }

    pub(crate) fn work_remove_series(
        &self,
        args: wire::WorkRemoveSeriesArgs,
    ) -> Result<(), IpcError> {
        let work = WorkId(args.work_id.0);
        let changed = self
            .db
            .write(move |tx| {
                require_work(tx, work)?;
                let changed = tags::remove_series(tx, work, SeriesId(args.series_id))?;
                if changed {
                    tx.execute(
                        "UPDATE works SET updated_at=?2 WHERE id=?1",
                        params![work, now_ms()],
                    )?;
                }
                Ok(changed)
            })
            .map_err(database)?;
        if changed {
            self.events.updated(args.work_id);
        }
        Ok(())
    }

    pub(crate) fn works_add_series(
        &self,
        args: wire::WorksSeriesArgs,
    ) -> Result<wire::SeriesDto, IpcError> {
        let ordered = args
            .work_ids
            .into_iter()
            .map(|id| WorkId(id.0))
            .collect::<Vec<_>>();
        let selected = works::WorkSelection::new(ordered.clone()).map_err(database)?;
        let (summary, ids) = self
            .db
            .write(move |tx| {
                works::add_series_batch(
                    tx,
                    &selected,
                    &ordered,
                    &args.name,
                    args.auto_ordinal,
                    now_ms(),
                )
            })
            .map_err(database)?;
        self.works_updated(ids);
        Ok(series_dto(summary))
    }

    pub(crate) fn works_add_tag(&self, args: wire::WorksTagArgs) -> Result<wire::TagDto, IpcError> {
        let selected = work_selection(args.work_ids)?;
        let namespace = core_namespace(args.namespace);
        let (tag, ids) = self
            .db
            .write(move |tx| works::add_tag(tx, &selected, namespace, &args.name, now_ms()))
            .map_err(database)?;
        if !ids.is_empty() {
            self.events.suggestions_changed(&self.db);
        }
        self.works_updated(ids);
        dto::tag(tag)
    }

    pub(crate) fn works_remove_tag(&self, args: wire::WorksUntagArgs) -> Result<(), IpcError> {
        let selected = work_selection(args.work_ids)?;
        let ids = self
            .db
            .write(move |tx| works::remove_tag(tx, &selected, TagId(args.tag_id.0), now_ms()))
            .map_err(database)?;
        if !ids.is_empty() {
            self.events.suggestions_changed(&self.db);
        }
        self.works_updated(ids);
        Ok(())
    }

    pub(crate) fn works_set_rating(&self, args: wire::WorksRatingArgs) -> Result<(), IpcError> {
        let selected = work_selection(args.work_ids)?;
        let rating = dto::rating(args.rating)?;
        let ids = self
            .db
            .write(move |tx| works::set_rating(tx, &selected, rating, now_ms()))
            .map_err(database)?;
        self.works_updated(ids);
        Ok(())
    }

    pub(crate) fn works_tag_counts(
        &self,
        args: wire::WorksArgs,
    ) -> Result<Vec<wire::TagCount>, IpcError> {
        let selected = work_selection(args.work_ids)?;
        self.db
            .read(|conn| works::tag_counts(conn, &selected))
            .map_err(database)?
            .into_iter()
            .map(tag_count)
            .collect()
    }

    fn works_updated(&self, ids: Vec<WorkId>) {
        if !ids.is_empty() {
            self.events.changes(
                vec![],
                ids.into_iter().map(|id| wire::WorkId(id.0)).collect(),
                vec![],
            );
        }
    }

    pub(crate) fn search_assist(
        &self,
        args: wire::SearchAssistArgs,
    ) -> Result<wire::SearchAssist, IpcError> {
        let result = self
            .db
            .read(|conn| query::search_assist(conn, &args.text, args.limit))
            .map_err(database)?;
        Ok(wire::SearchAssist {
            related: result.related,
            suggestions: result
                .suggestions
                .into_iter()
                .map(|item| {
                    Ok(wire::SearchSuggestion {
                        matched_alias: item.matched_alias,
                        work_count: item.tag.work_count as u64,
                        tag: dto::tag(item.tag)?,
                    })
                })
                .collect::<Result<_, IpcError>>()?,
        })
    }

    pub(crate) fn tags_list(
        &self,
        args: wire::TagsListArgs,
    ) -> Result<Vec<wire::TagDto>, IpcError> {
        let limit = u16::try_from(args.limit).map_err(|_| error(ErrorCode::InvalidArgument))?;
        let tags = self
            .db
            .read(|conn| {
                tags::list(
                    conn,
                    args.namespace.map(core_namespace),
                    args.prefix.as_deref(),
                    limit,
                )
            })
            .map_err(database)?;
        tags.into_iter().map(dto::tag).collect()
    }

    pub(crate) fn tags_usage(
        &self,
        args: wire::TagsUsageArgs,
    ) -> Result<wire::TagUsagePage, IpcError> {
        let page = self
            .db
            .read(|conn| {
                tags::usage(
                    conn,
                    args.namespace.map(core_namespace),
                    args.query.as_deref(),
                    args.cursor,
                    args.limit,
                )
            })
            .map_err(database)?;
        Ok(wire::TagUsagePage {
            items: page
                .items
                .into_iter()
                .map(tag_operations::usage_dto)
                .collect::<Result<_, IpcError>>()?,
            next: page.next,
        })
    }

    pub(crate) fn tags_merge(&self, args: wire::TagsMergeArgs) -> Result<u32, IpcError> {
        let ids = self
            .db
            .write(move |tx| tags::merge(tx, TagId(args.from_tag_id.0), TagId(args.to_tag_id.0)))
            .map_err(database)?;
        let count = ids.len() as u32;
        self.tag_changed(ids);
        Ok(count)
    }

    pub(crate) fn tags_rename(&self, args: wire::TagsRenameArgs) -> Result<wire::TagDto, IpcError> {
        let (tag, ids) = self
            .db
            .write(move |tx| tags::rename(tx, TagId(args.tag_id.0), &args.name))
            .map_err(database)?;
        self.tag_changed(ids);
        dto::tag(tag)
    }

    pub(crate) fn tag_changed(&self, ids: Vec<WorkId>) {
        self.wake();
        self.events.suggestions_changed(&self.db);
        if ids.is_empty() {
            self.events.reset();
        } else {
            self.works_updated(ids);
        }
    }

    pub(crate) fn tag_aliases_list(&self) -> Result<Vec<wire::TagAliasDto>, IpcError> {
        self.db
            .read(tag_aliases::list)
            .map_err(database)?
            .into_iter()
            .map(alias_dto)
            .collect()
    }

    pub(crate) fn tag_aliases_upsert(
        &self,
        args: wire::TagAliasUpsertArgs,
    ) -> Result<wire::TagAliasDto, IpcError> {
        if args.namespace.is_some() != args.name.is_some() {
            return Err(error(ErrorCode::InvalidArgument));
        }
        let result = self
            .db
            .write(move |tx| {
                let target = args.namespace.map(core_namespace).zip(args.name.as_deref());
                match tag_aliases::upsert(tx, args.id, &args.pattern, target, now_ms()) {
                    Err(DbError::Conflict(message)) => {
                        if let Some((ns, name)) = target {
                            if let Some(owner) =
                                tag_aliases::conflict_owner(tx, args.id, &args.pattern, ns, name)?
                            {
                                return Ok(Err(format!(
                                    "『{}』已经是『{}』的名字",
                                    args.pattern, owner
                                )));
                            }
                        }
                        Err(DbError::Conflict(message))
                    }
                    result => result.map(Ok),
                }
            })
            .map_err(database)?;
        let alias = result.map_err(|message| error(ErrorCode::Conflict).with_detail(message))?;
        self.wake();
        alias_dto(alias)
    }

    pub(crate) fn tag_aliases_delete(
        &self,
        args: wire::TagAliasDeleteArgs,
    ) -> Result<(), IpcError> {
        self.db
            .write(move |tx| tag_aliases::delete(tx, args.id, now_ms()))
            .map_err(database)?;
        self.wake();
        Ok(())
    }

    pub(crate) fn edition_open(
        &self,
        args: wire::EditionArgs,
    ) -> Result<wire::OpenEditionResult, IpcError> {
        self.open_edition(args, true)
    }

    /// 重复作品对比只读取页数，不写阅读历史，也不进入阅读状态。
    pub(crate) fn edition_preview(
        &self,
        args: wire::EditionArgs,
    ) -> Result<wire::OpenEditionResult, IpcError> {
        self.open_edition(args, false)
    }

    fn open_edition(
        &self,
        args: wire::EditionArgs,
        reading: bool,
    ) -> Result<wire::OpenEditionResult, IpcError> {
        let id = EditionId(args.edition_id.0);
        let (edition, source) = self
            .edition_now(id)
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let count = match self.reader_page_count(&source) {
            Ok(count) => count,
            Err(e) if e.code == wire::ErrorCode::NotFound => {
                let work = edition.work_id;
                // 与扫描或删除并发时，只更新刚尝试打开的那个位置。
                let changed = self.db.write(move |tx| {
                    if query::edition_source(tx, id)?.as_ref() != Some(&source)
                        || editions::get(tx, id)?.is_none_or(|current| current.file != edition.file)
                    {
                        return Ok(false);
                    }
                    Ok(tx.execute(
                        "UPDATE editions SET status='missing',missing_since=?2,updated_at=?2,error_code=NULL
                         WHERE id=?1 AND status<>'missing'", params![id, now_ms()],
                    )? != 0)
                }).map_err(database)?;
                if changed {
                    self.events.updated(wire::WorkId(work.0));
                }
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        let scheduler = self.scheduler()?;
        let (start_page, rev, work_id) = self
            .db
            .write(move |tx| {
                let current = check_reader_edition(tx, &edition, &source)?;
                let start_page = if reading {
                    history::open(tx, id, count, now_ms())?
                } else {
                    0
                };
                let rev = dto::rev(&current.file, current.fingerprint, &settings::get(tx)?);
                Ok((start_page, rev, wire::WorkId(current.work_id.0)))
            })
            .map_err(database)?;
        if reading {
            scheduler.set_reader_active(true);
        }
        Ok(wire::OpenEditionResult {
            work_id: Some(work_id),
            edition_id: args.edition_id,
            page_count: count,
            start_page,
            rev,
        })
    }

    /// 解析阅读与资源管理器共用的版本位置，并区分离线与文件缺失。
    pub(crate) fn edition_location(
        &self,
        source: &EditionSource,
    ) -> Result<EditionLocation, IpcError> {
        let mount = self.root_mount(source).map_err(error)?;
        source
            .resolve(&mount)
            .map_err(|e| match self.root_mount(source) {
                Ok(current) if current == mount => with_cause(e.code(), &e),
                Ok(_) => error(ErrorCode::LibraryOffline),
                Err(code) => error(code),
            })
    }

    fn reader_page_count(&self, source: &EditionSource) -> Result<u32, IpcError> {
        let location = self.edition_location(source)?;
        match page_count(&location) {
            Err(error) if error.code == wire::ErrorCode::NotFound => {
                self.edition_location(source)?;
                Err(error)
            }
            result => result,
        }
    }

    pub(crate) fn progress_set(&self, args: wire::ProgressArgs) -> Result<(), IpcError> {
        let id = EditionId(args.edition_id.0);
        let (edition, source) = self
            .edition_now(id)
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let mut count = edition.file.page_count;
        let page = i64::from(args.page);
        if page >= count {
            count = i64::from(self.reader_page_count(&source)?);
        }
        if page >= count {
            return Err(error(ErrorCode::InvalidArgument).with_detail("页码超出版本页数"));
        }
        let scheduler = self.scheduler()?;
        let work = self
            .db
            .write(move |tx| {
                let current = check_reader_edition(tx, &edition, &source)?;
                history::set_progress(
                    tx,
                    editions::Progress {
                        edition_id: id,
                        page,
                        page_count: count,
                        updated_at: now_ms(),
                    },
                )?;
                Ok(current.work_id)
            })
            .map_err(database)?;
        scheduler.set_reader_active(true);
        self.events.updated(wire::WorkId(work.0));
        Ok(())
    }

    pub(crate) fn history_list(
        &self,
        args: wire::HistoryArgs,
    ) -> Result<wire::HistoryPage, IpcError> {
        let before = args.before.map(|cursor| history::HistoryCursor {
            ended_at: cursor.ended_at,
            id: cursor.id,
        });
        let monitor = self.monitor().ok();
        let page = self
            .db
            .read(|conn| {
                history::list_with_availability(conn, before, args.limit, |root, volume| {
                    match monitor
                        .as_ref()
                        .map(|monitor| monitor.root_availability(root, volume))
                    {
                        Some(Ok(_)) => None,
                        Some(Err(ErrorCode::RootMissing)) => {
                            Some(history::Unavailable::RootMissing)
                        }
                        _ => Some(history::Unavailable::VolumeOffline),
                    }
                })
            })
            .map_err(database)?;
        Ok(wire::HistoryPage {
            entries: page
                .entries
                .into_iter()
                .map(|row| wire::HistoryEntry {
                    session_id: row.session_id,
                    session_count: Some(row.session_count),
                    edition_id: wire::EditionId(row.edition_id.0),
                    work_id: wire::WorkId(row.work_id.0),
                    title: row.title,
                    cover_rev: Some(row.cover_rev),
                    started_at: row.started_at,
                    ended_at: row.ended_at,
                    start_page: row.start_page,
                    end_page: row.end_page,
                    max_page: row.max_page,
                    page_count: row.page_count,
                    pages_turned: row.pages_turned,
                    available: row.available,
                    unavailable: row.unavailable.map(|reason| match reason {
                        history::Unavailable::VolumeOffline => {
                            wire::HistoryUnavailable::VolumeOffline
                        }
                        history::Unavailable::RootMissing => wire::HistoryUnavailable::RootMissing,
                        history::Unavailable::Missing => wire::HistoryUnavailable::Missing,
                    }),
                })
                .collect(),
            next: page.next.map(|cursor| wire::HistoryCursor {
                ended_at: cursor.ended_at,
                id: cursor.id,
            }),
        })
    }

    pub(crate) fn history_delete(&self, args: wire::HistoryDeleteArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| history::delete(tx, &args.session_ids))
            .map_err(database)
    }

    pub(crate) fn history_clear(&self) -> Result<(), IpcError> {
        self.db.write(history::clear).map_err(database)
    }

    pub(crate) fn covers_set_viewport(&self, args: wire::ViewportArgs) -> Result<(), IpcError> {
        let ids = args
            .edition_ids
            .into_iter()
            .map(|id| id.0)
            .collect::<Vec<_>>();
        self.scheduler()?.set_visible("cover", &ids).map_err(job)
    }

    pub(crate) fn jobs_summary(&self) -> Result<wire::JobsSummary, IpcError> {
        use benzi_core::db::repo::jobs as repo_jobs;

        match self.scheduler() {
            Ok(scheduler) => scheduler.summary().map(dto::jobs).map_err(job),
            Err(_) => self
                .db
                .read(|conn| repo_jobs::summary(conn, false))
                .map(dto::jobs)
                .map_err(database),
        }
    }

    pub(crate) fn jobs_set_paused(&self, args: wire::PauseArgs) -> Result<(), IpcError> {
        self.scheduler()?.set_paused(args.paused);
        Ok(())
    }

    pub(crate) fn settings_get(&self) -> Result<wire::Settings, IpcError> {
        self.db
            .read(settings::get)
            .map_err(database)
            .and_then(dto::settings)
    }

    pub(crate) fn settings_set(
        &self,
        args: wire::Settings,
        keep_auto_accept: bool,
    ) -> Result<wire::Settings, IpcError> {
        let keep_index_copy = args.library_index_copy.is_none();
        let mut opts = dto::core_settings(args);
        let _gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let (opts, previous) = self
            .db
            .write(move |tx| {
                let previous = settings::get(tx)?;
                if keep_index_copy {
                    opts.library_index_copy = previous.library_index_copy;
                }
                if keep_auto_accept {
                    opts.suggest_auto_accept
                        .clone_from(&previous.suggest_auto_accept);
                }
                settings::set(tx, &opts, now_ms())?;
                Ok((opts, previous))
            })
            .map_err(database)?;
        if opts.library_index_copy != previous.library_index_copy {
            self.copies.set_enabled(opts.library_index_copy);
        }
        self.update_log_level(opts.log_level);
        if opts.thumb_threads != previous.thumb_threads {
            if let Ok(scheduler) = self.scheduler() {
                scheduler.set_cover_limit(cover_limit(&opts)).map_err(job)?;
            }
        }
        if opts.scan_threads != previous.scan_threads {
            self.refresh_volume_status();
        }
        if opts.watch_quiet_secs != previous.watch_quiet_secs {
            self.refresh_watches()?;
        }
        if opts.thumb_size != previous.thumb_size || opts.thumb_quality != previous.thumb_quality {
            self.events.reset();
        }
        dto::settings(opts)
    }
}

fn alias_dto(alias: tag_aliases::TagAlias) -> Result<wire::TagAliasDto, IpcError> {
    let (namespace, name) = alias.target.unzip();
    Ok(wire::TagAliasDto {
        id: alias.id,
        pattern: alias.pattern,
        namespace: namespace
            .map(|ns| dto::enum_value(ns.as_str()))
            .transpose()?,
        name,
    })
}

pub(crate) fn check_reader_edition(
    tx: &Transaction<'_>,
    observed: &editions::Edition,
    source: &EditionSource,
) -> Result<editions::Edition, DbError> {
    if query::edition_source(tx, observed.id)?.as_ref() != Some(source) {
        return Err(DbError::NotFound);
    }
    let current = editions::get(tx, observed.id)?.ok_or(DbError::NotFound)?;
    // 已在事务外读页。同一路径被扫描更新后，旧页数不能用于新会话或进度。
    if current.file.size_bytes != observed.file.size_bytes
        || current.file.mtime_ns != observed.file.mtime_ns
        || current.file.page_count != observed.file.page_count
    {
        return Err(DbError::Conflict("阅读期间版本文件信息已更新"));
    }
    Ok(current)
}

fn page_count(location: &EditionLocation) -> Result<u32, IpcError> {
    let count = match location.format {
        editions::EditionFormat::Folder => {
            pages::list_folder_pages(&location.path).map(|rows| rows.len())
        }
        editions::EditionFormat::Zip | editions::EditionFormat::Cbz => {
            pages::zip_index(&location.path).map(|zip| zip.pages.len())
        }
    }
    .map_err(|e| with_cause(e.code(), &e))?;
    u32::try_from(count).map_err(|_| error(ErrorCode::InvalidArgument))
}

fn require_work(tx: &Transaction<'_>, id: WorkId) -> Result<(), DbError> {
    let found = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )?;
    if found {
        Ok(())
    } else {
        Err(DbError::NotFound)
    }
}

pub(crate) fn preview_dto(row: tags::PreviewCover) -> wire::PreviewCover {
    wire::PreviewCover {
        edition_id: wire::EditionId(row.edition_id.0),
        cover_rev: Some(row.cover_rev),
    }
}

fn series_dto(row: tags::SeriesSummary) -> wire::SeriesDto {
    wire::SeriesDto {
        preview_covers: Some(row.preview_covers.into_iter().map(preview_dto).collect()),
        cover_edition_id: row.cover_edition_id.map(|id| wire::EditionId(id.0)),
        cover_rev: row.cover_rev,
        series_id: row.id.0,
        name: row.name,
        work_count: row.work_count,
    }
}

fn work_selection(ids: Vec<wire::WorkId>) -> Result<works::WorkSelection, IpcError> {
    works::WorkSelection::new(ids.into_iter().map(|id| WorkId(id.0)).collect()).map_err(database)
}

fn tag_count(row: tags::TagCount) -> Result<wire::TagCount, IpcError> {
    Ok(wire::TagCount {
        tag: dto::tag(row.tag)?,
        count: row.count,
    })
}

pub(crate) fn core_namespace(namespace: wire::TagNamespace) -> tags::TagNamespace {
    use tags::TagNamespace as Core;
    use wire::TagNamespace as Wire;
    match namespace {
        Wire::Author => Core::Author,
        Wire::Circle => Core::Circle,
        Wire::Ip => Core::Ip,
        Wire::Character => Core::Character,
        Wire::Content => Core::Content,
        Wire::Language => Core::Language,
        Wire::Group => Core::Group,
        Wire::Attribute => Core::Attribute,
        Wire::Source => Core::Source,
        Wire::Type => Core::Type,
        Wire::Personal => Core::Personal,
    }
}
