use crate::{
    error::{core_code, database, error, job},
    state::Service,
};
use benzi_core::{
    ads,
    db::repo::{
        editions::{self, EditionStatus},
        EditionId,
    },
    error::{DbError, ErrorCode},
    jobs::{JobContext, JobError},
    pages::{read_raw_page, PageRead},
    thumbs,
};
use benzi_ipc::{
    AdDeleteArgs, AdEnableArgs, AdImportArgs, AdSettings, AdSignature, EditionArgs, IpcError,
    ProgressArgs,
};

impl Service {
    pub(crate) fn ads_reasons(
        &self,
        args: EditionArgs,
    ) -> Result<Vec<benzi_ipc::AdReason>, IpcError> {
        self.db
            .read(|conn| ads::reasons(conn, EditionId(args.edition_id.0)))
            .map(|rows| {
                rows.into_iter()
                    .map(|(page, reason)| benzi_ipc::AdReason { page, reason })
                    .collect()
            })
            .map_err(database)
    }

    pub(crate) fn ads_pages(&self, args: EditionArgs) -> Result<Vec<u32>, IpcError> {
        self.db
            .read(|conn| ads::pages(conn, EditionId(args.edition_id.0)))
            .map_err(database)
    }

    pub(crate) fn check_ads(
        &self,
        id: EditionId,
        ctx: Option<&JobContext>,
    ) -> Result<Vec<u32>, JobError> {
        let (edition, source) = self
            .edition_now(id)?
            .ok_or(JobError::Code(ErrorCode::NotFound))?;
        if edition.status != EditionStatus::Ok {
            return Ok(self.db.read(|conn| ads::pages(conn, id))?);
        }
        let location = self
            .edition_location(&source)
            .map_err(|e| JobError::Code(core_code(e.code)))?;
        let work = edition.work_id;
        let before = self.db.read(|c| ads::pages(c, id))?;
        let pages = ads::check(&self.db, &self.thumbs, edition, &location, ctx)?;
        // 全广告版本回退第零页，但会影响系列默认封面的选择。
        if before != pages {
            self.events.updated(benzi_ipc::WorkId(work.0));
            self.wake();
        }
        Ok(pages)
    }

    pub(crate) fn ads_check(&self, args: EditionArgs) -> Result<Vec<u32>, IpcError> {
        if !self.db.read(ads::enabled).map_err(database)? {
            return self.ads_pages(args);
        }
        self.check_ads(EditionId(args.edition_id.0), None)
            .map_err(job)
    }

    pub(crate) fn ads_mark(&self, args: ProgressArgs) -> Result<Vec<u32>, IpcError> {
        let id = EditionId(args.edition_id.0);
        let page = args.page;
        let (edition, source) = self
            .edition_now(id)
            .map_err(database)?
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let location = self.edition_location(&source)?;
        let raw = read_raw_page(&location, page, PageRead::Full).map_err(|e| error(e.code()))?;
        let hash = thumbs::page_hash(&raw.bytes).map_err(|e| error(e.code()))?;
        let page_hash = ads::page_content_hash(&raw.bytes);
        let related = ads::related(&self.db, &self.thumbs, id).map_err(database)?;
        let pages = self
            .db
            .write(move |tx| {
                let current = editions::get(tx, id)?.ok_or(DbError::NotFound)?;
                if current.location != edition.location
                    || current.file != edition.file
                    || current.fingerprint != edition.fingerprint
                {
                    return Err(DbError::Conflict("读取广告页期间版本已变化"));
                }
                let pages = ads::mark(tx, id, page, hash, &raw.name, &page_hash)?;
                ads::enqueue_related(tx, id, &related)?;
                Ok(pages)
            })
            .map_err(database)?;
        self.events.updated(benzi_ipc::WorkId(edition.work_id.0));
        self.wake();
        Ok(pages)
    }

    pub(crate) fn ads_unmark(&self, args: ProgressArgs) -> Result<Vec<u32>, IpcError> {
        let id = EditionId(args.edition_id.0);
        let (work, pages) = self
            .db
            .write(move |tx| {
                let edition = editions::get(tx, id)?.ok_or(DbError::NotFound)?;
                Ok((edition.work_id, ads::unmark(tx, id, args.page)?))
            })
            .map_err(database)?;
        self.events.updated(benzi_ipc::WorkId(work.0));
        self.wake();
        Ok(pages)
    }

    pub(crate) fn ads_settings(&self) -> Result<AdSettings, IpcError> {
        self.db
            .read(|conn| {
                Ok(AdSettings {
                    enabled: ads::enabled(conn)?,
                    qr: ads::qr_enabled(conn)?,
                    signatures: ads::signatures(conn)?
                        .into_iter()
                        .map(|s| AdSignature {
                            id: s.id,
                            group: s.group,
                            sample_edition_id: s.sample.map(|id| benzi_ipc::EditionId(id.0)),
                            sample_page: s.page,
                            created_at: s.created,
                            hits: s.hits,
                        })
                        .collect(),
                })
            })
            .map_err(database)
    }

    pub(crate) fn ads_enable(&self, args: AdEnableArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| {
                ads::enable_qr(tx, args.qr)?;
                ads::enable(tx, args.enabled)
            })
            .map_err(database)
    }

    pub(crate) fn ads_delete(&self, args: AdDeleteArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| ads::delete(tx, args.id))
            .map_err(database)
    }

    pub(crate) fn ads_export(&self) -> Result<String, IpcError> {
        self.db.read(ads::export).map_err(database)
    }

    pub(crate) fn ads_import(&self, args: AdImportArgs) -> Result<(), IpcError> {
        self.db
            .write(move |tx| ads::import(tx, &args.json))
            .map_err(database)
    }

    pub(crate) fn ads_scan(&self) -> Result<(), IpcError> {
        self.scheduler()?
            .enqueue_many(self.db.read(ads::jobs).map_err(database)?)
            .map_err(job)
    }

    pub(crate) fn ads_cancel(&self) -> Result<(), IpcError> {
        let scheduler = self.scheduler()?;
        for id in self.db.write(ads::cancel).map_err(database)? {
            scheduler.cancel_id(id).map_err(job)?;
        }
        scheduler.wake();
        Ok(())
    }
}
