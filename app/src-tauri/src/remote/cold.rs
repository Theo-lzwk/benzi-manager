//! 请求级冷库读取。持有登记占位与拒写源句柄，不构造 Service，不执行恢复或维护。
use super::*;
use crate::{
    libraries::{verify_binding, ReadReservation},
    paths::ReadSource,
};
use std::{collections::HashMap, sync::Weak};

type Result<T> = std::result::Result<T, IpcError>;

pub(super) struct Reader {
    dictionary: Arc<benzi_core::online::Dictionary>,
    db: Arc<LibraryDb>,
    thumbs: Arc<ThumbsDb>,
    catalogs: Arc<CatalogCache>,
    page_thumbs: PageThumbCache,
    // 列表与详情在 db.read 内查询挂载点，不能重入单连接。
    mounts: HashMap<VolumeId, PathBuf>,
    volumes: Vec<roots::Volume>,
    active: Arc<AtomicBool>,
    app: Option<Weak<tauri::AppHandle>>,
    main: Arc<ReadSource>,
    cache: Option<Arc<ReadSource>>,
    lease: Arc<ReadReservation>,
}

impl Reader {
    pub(super) fn open(
        lease: Arc<ReadReservation>,
        vocabulary: &crate::online::Vocabulary,
        active: Arc<AtomicBool>,
        app: Option<Weak<tauri::AppHandle>>,
    ) -> Result<Arc<dyn ServerBackend>> {
        let dir = lease.record.directory(&lease.catalog.data)?;
        let (conn, main) = ReadSource::library(&dir)?;
        let main = Arc::new(main);
        let db =
            Arc::new(LibraryDb::read_only(conn, (main.clone(), lease.clone())).map_err(database)?);
        let (thumbs, cache) = match ReadSource::thumbnails(&dir)? {
            Some((conn, cache)) => {
                let cache = Arc::new(cache);
                let db =
                    ThumbsDb::read_only(conn, (cache.clone(), lease.clone())).map_err(database)?;
                (db, Some(cache))
            }
            None => (ThumbsDb::empty_cache().map_err(database)?, None),
        };
        let volumes = db.read(roots::list_volumes).map_err(database)?;
        let mut mounts = HashMap::new();
        if let Ok(live) = lease.catalog.probe.mounted_volumes() {
            for volume in &volumes {
                if let Some(v) = live.volumes.iter().find(|v| v.serial == volume.info.serial) {
                    mounts.insert(volume.id, v.mount.clone());
                }
            }
        }
        let mut reader = Self {
            dictionary: Arc::default(),
            db,
            thumbs: Arc::new(thumbs),
            catalogs: Arc::default(),
            page_thumbs: Default::default(),
            mounts,
            volumes,
            active,
            app,
            main,
            cache,
            lease,
        };
        reader.verify()?;
        reader.dictionary = vocabulary.attach_search(&reader.lease.catalog.data, &reader.db);
        Ok(Arc::new(reader))
    }

    fn verify(&self) -> Result<()> {
        if !self.active.load(Ordering::Acquire) {
            return Err(error(ErrorCode::Cancelled));
        }
        self.lease.check()?;
        let catalog = &self.lease.catalog;
        let record = &self.lease.record;
        let dir = record.directory(&catalog.data)?;
        self.db
            .read(|db| {
                Ok(verify_binding(db, record).and_then(|()| {
                    registry::checked_roots(db, &dir, &catalog.data, catalog.probe.as_ref())
                }))
            })
            .map_err(database)?
            .and_then(|roots| {
                if roots != self.lease.roots || revoking(&catalog.data, record)? {
                    return Err(error(ErrorCode::Conflict));
                }
                Ok(())
            })?;
        if let Some(cache) = &self.cache {
            cache.verify()?;
        }
        self.main.verify()
    }
}

impl ServerBackend for Reader {
    fn reading_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn reading_dictionary(&self) -> Arc<benzi_core::online::Dictionary> {
        self.dictionary.clone()
    }

    fn validate_read(&self) -> bool {
        self.verify().is_ok()
    }

    fn check_update(&self) -> Option<serde_json::Value> {
        if !self.active.load(Ordering::Acquire) || self.lease.check().is_err() {
            return None;
        }
        let app = self.app.as_ref()?.upgrade()?;
        tauri::async_runtime::block_on(crate::updater::remote_check(&app, &self.db)).ok()
    }

    fn db(&self) -> Arc<LibraryDb> {
        self.db.clone()
    }
    fn thumbs(&self) -> Arc<ThumbsDb> {
        self.thumbs.clone()
    }
    fn catalogs(&self) -> Arc<CatalogCache> {
        self.catalogs.clone()
    }
    fn page_thumbs(&self) -> &PageThumbCache {
        &self.page_thumbs
    }
    fn volume_mount(&self, id: VolumeId) -> Option<PathBuf> {
        self.mounts.get(&id).cloned()
    }
    fn root_mount(&self, source: &EditionSource) -> std::result::Result<PathBuf, ErrorCode> {
        source.validate().map_err(|e| e.code())?;
        let serial = self
            .volumes
            .iter()
            .find(|v| v.id == source.volume_id)
            .ok_or(ErrorCode::LibraryOffline)?
            .info
            .serial;
        let mounts = self
            .lease
            .catalog
            .probe
            .mounted_volumes()
            .map_err(|e| ErrorCode::parse(e.code()).unwrap_or(ErrorCode::Io))?;
        let mount = mounts
            .volumes
            .into_iter()
            .find(|v| v.serial == serial)
            .ok_or(ErrorCode::LibraryOffline)?
            .mount;
        crate::state::checked_mount(mount, &source.root_rel_path)
    }
    fn notify_work_updated(&self, _: WorkId) {}
    fn notify_favorites_changed(&self) {}
}
