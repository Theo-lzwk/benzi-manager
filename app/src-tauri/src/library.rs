use crate::{
    dto,
    error::{database, error, job, with_cause},
    state::{cpu_limit, now_ms, Service},
};
use benzi_core::{
    db::repo::{editions, settings, tags, EditionId, TagId, WorkId},
    error::{DbError, ErrorCode},
    pages::{self, EditionLocation, EditionSource},
    query,
};
use benzi_ipc as wire;
use benzi_ipc::IpcError;
use rusqlite::{params, Transaction};
use std::path::Path;

impl Service {
    pub(crate) fn library_query(
        &self,
        args: wire::LibraryQuery,
    ) -> Result<wire::LibraryQueryResult, IpcError> {
        let include = args
            .include_tags
            .into_iter()
            .map(|id| TagId(id.0))
            .collect::<Vec<_>>();
        let exclude = args
            .exclude_tags
            .into_iter()
            .map(|id| TagId(id.0))
            .collect::<Vec<_>>();
        let query = query::LibraryQuery {
            text: args.text.as_deref(),
            root: args.root_id.map(|id| benzi_core::db::repo::RootId(id.0)),
            include: &include,
            exclude: &exclude,
            rating_min: dto::rating(args.rating_min)?,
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
        let ids = self
            .db
            .read(|conn| query::library_query(conn, &query))
            .map_err(database)?;
        Ok(wire::LibraryQueryResult {
            total: ids.len() as u64,
            ids: ids.into_iter().map(|id| wire::WorkId(id.0)).collect(),
        })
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
            rating_source: row
                .rating_source
                .as_deref()
                .map(dto::enum_value)
                .transpose()?,
        })
    }

    pub(crate) fn work_set_rating(&self, args: wire::SetRatingArgs) -> Result<(), IpcError> {
        let rating = dto::rating(args.rating)?;
        self.db.write(move |tx| {
            let changed = tx.execute(
                "UPDATE works SET rating=?2,rating_source=CASE WHEN ?2 IS NULL THEN NULL ELSE 'manual' END,
                 updated_at=?3 WHERE id=?1", params![args.work_id.0, rating, now_ms()],
            )?;
            if changed == 0 {
                return Err(DbError::NotFound);
            }
            Ok(())
        }).map_err(database)?;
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
                tags::add(
                    tx,
                    tags::WorkTag {
                        work_id: id,
                        tag_id,
                        source: tags::TagSource::Manual,
                        confidence: 1.0,
                        confirmed: true,
                        created_at: now,
                    },
                )?;
                query::work_tags(tx, id)?
                    .into_iter()
                    .find(|t| t.tag.id == tag_id)
                    .ok_or(DbError::NotFound)
            })
            .map_err(database)?;
        self.events.updated(args.work_id);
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
        }
        Ok(())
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

    pub(crate) fn edition_open(
        &self,
        args: wire::EditionArgs,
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
        let (progress, opts) = self
            .db
            .read(|conn| Ok((editions::get_progress(conn, id)?, settings::get(conn)?)))
            .map_err(database)?;
        self.scheduler()?.set_reader_active(true);
        Ok(wire::OpenEditionResult {
            edition_id: args.edition_id,
            page_count: count,
            start_page: progress
                .map_or(0, |p| p.page as u32)
                .min(count.saturating_sub(1)),
            rev: dto::rev(&edition.file, edition.fingerprint, &opts),
        })
    }

    fn reader_location(&self, source: &EditionSource) -> Result<EditionLocation, IpcError> {
        let mount = self
            .root_mount(source)
            .map_err(error)?
            .ok_or_else(|| error(ErrorCode::LibraryOffline))?;
        source.resolve(&mount).map_err(|e| {
            if self.root_mount(source).ok().flatten().as_ref() == Some(&mount) {
                with_cause(e.code(), &e)
            } else {
                error(ErrorCode::LibraryOffline)
            }
        })
    }

    fn reader_page_count(&self, source: &EditionSource) -> Result<u32, IpcError> {
        let location = self.reader_location(source)?;
        match page_count(&location) {
            Err(error) if error.code == wire::ErrorCode::NotFound => {
                self.reader_location(source)?;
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
        self.db
            .write(move |tx| {
                if query::edition_source(tx, id)?.as_ref() != Some(&source) {
                    return Err(DbError::NotFound);
                }
                editions::set_progress(
                    tx,
                    editions::Progress {
                        edition_id: id,
                        page,
                        page_count: count,
                        updated_at: now_ms(),
                    },
                )
            })
            .map_err(database)?;
        scheduler.set_reader_active(true);
        self.events.updated(wire::WorkId(edition.work_id.0));
        Ok(())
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

        let paused = match self.scheduler() {
            Ok(scheduler) => scheduler.summary().map_err(job)?.paused,
            Err(_) => false,
        };
        self.db
            .read(|conn| {
                let snapshot = conn.unchecked_transaction()?;
                let summary = repo_jobs::summary(&snapshot, paused)?;
                let applying_folder_rules = repo_jobs::folder_rules_active(&snapshot)?;
                Ok(dto::jobs(summary, applying_folder_rules))
            })
            .map_err(database)
    }

    pub(crate) fn jobs_set_paused(&self, args: wire::PauseArgs) -> Result<(), IpcError> {
        self.scheduler()?.set_paused(args.paused);
        Ok(())
    }

    pub(crate) fn settings_get(&self) -> Result<wire::Settings, IpcError> {
        self.db
            .read(settings::get)
            .map(dto::settings)
            .map_err(database)
    }

    pub(crate) fn settings_set(&self, args: wire::Settings) -> Result<wire::Settings, IpcError> {
        let opts = dto::core_settings(args);
        let saved = opts.clone();
        let _gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let previous = self
            .db
            .write(move |tx| {
                let previous = settings::get(tx)?;
                settings::set(tx, &saved, now_ms())?;
                Ok(previous)
            })
            .map_err(database)?;
        if opts.thumb_threads != previous.thumb_threads {
            if let Ok(scheduler) = self.scheduler() {
                scheduler.set_cpu_limit(cpu_limit(&opts)).map_err(job)?;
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
        Ok(dto::settings(opts))
    }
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

fn core_namespace(namespace: wire::TagNamespace) -> tags::TagNamespace {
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
