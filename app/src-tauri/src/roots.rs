use crate::{
    dto,
    error::{database, error, io as io_error, job, path_string, platform},
    jobs, paths,
    state::{now_ms, work_ids, Service},
};
use benzi_core::{
    db::repo::{jobs as repo_jobs, roots, JobId, RootId, VolumeId},
    error::{DbError, ErrorCode},
};
use benzi_ipc as wire;
use rusqlite::{params, OptionalExtension};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

impl Service {
    pub(crate) fn roots_list(&self) -> Result<Vec<wire::RootDto>, wire::IpcError> {
        let (roots, volumes, running) = self
            .db
            .read(|conn| {
                let view = conn.unchecked_transaction()?;
                let mut stmt = view.prepare_cached(
                "SELECT DISTINCT target_id FROM jobs WHERE state='running' AND target_kind='root'
                 AND kind IN ('scan_full','scan_incremental','verify')",
            )?;
                let running = stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<HashSet<RootId>>>()?;
                Ok((roots::list(&view)?, roots::list_volumes(&view)?, running))
            })
            .map_err(database)?;
        let volumes: HashMap<_, _> = volumes.iter().map(|v| (v.id, v)).collect();
        let monitor = self.monitor().ok();
        roots
            .into_iter()
            .map(|root| {
                let volume = volumes
                    .get(&root.volume_id)
                    .ok_or_else(|| error(ErrorCode::Database))?;
                let path = monitor.as_ref().and_then(|m| m.resolve_root_path(root.id));
                let scanning = running.contains(&root.id);
                root_dto(
                    root,
                    volume.info.last_mount.as_deref(),
                    path.as_deref(),
                    scanning,
                )
            })
            .collect()
    }

    pub(crate) fn volumes_list(&self) -> Result<Vec<wire::VolumeDto>, wire::IpcError> {
        let monitor = self.monitor().ok();
        self.db
            .read(roots::list_volumes)
            .map_err(database)?
            .into_iter()
            .map(|v| {
                let mount = monitor.as_ref().and_then(|m| m.mount(v.id));
                dto::volume(v, mount.as_deref())
            })
            .collect()
    }

    pub(crate) fn roots_add(
        &self,
        args: wire::AddRootArgs,
    ) -> Result<wire::RootDto, wire::IpcError> {
        let path = Path::new(&args.path);
        if !path.is_absolute() {
            return Err(error(ErrorCode::InvalidArgument).with_detail("根目录必须是绝对路径"));
        }
        let path = path.canonicalize().map_err(io_error)?;
        if !path.metadata().map_err(io_error)?.is_dir() {
            return Err(error(ErrorCode::InvalidArgument).with_detail("指定路径须为目录"));
        }
        paths::listable(&path).map_err(io_error)?;
        if paths::overlaps(&path, &self.data_dir) {
            return Err(error(ErrorCode::PathNotAllowed));
        }

        let _gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let (mount, rel) = benzi_platform::split_volume_path(&path).map_err(platform)?;
        let info = self.probe.volume_of(&path).map_err(platform)?;
        // 按规范化的实际卷身份判断，即使根目录已暂时离线。
        let mounts = self.probe.mounted_volumes().map_err(platform)?;
        let mount = mounts
            .volumes
            .into_iter()
            .find(|v| v.serial == info.serial)
            .map(|v| v.mount)
            .unwrap_or(mount);
        let locations = self.db.read(|conn| {
            let mut stmt = conn.prepare_cached("SELECT rel_path FROM roots JOIN volumes ON volumes.id=roots.volume_id WHERE serial=?1")?;
            let rows = stmt.query_map([info.serial], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        }).map_err(database)?;
        for existing in locations {
            let known = benzi_platform::volume_path(&mount, &existing).map_err(platform)?;
            let known = paths::resolve(&known).map_err(io_error)?;
            if paths::within(&known, &path) && paths::within(&path, &known) {
                return Err(error(ErrorCode::AlreadyExists));
            }
            if paths::overlaps(&path, &known) {
                return Err(error(ErrorCode::PathNotAllowed));
            }
        }
        let name = path
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| mount.clone());
        let display_name = path_string(&name)?;
        let last_mount = path_string(&mount)?;
        let stored_mount = last_mount.clone();
        let root = self
            .db
            .write(move |tx| {
                let now = now_ms();
                let volume_id = roots::upsert_volume(
                    tx,
                    &roots::VolumeInfo {
                        serial: info.serial,
                        guid_path: info.guid_path,
                        label: info.label,
                        fs_name: info.fs_name,
                        bus_type: bus_type(info.bus_type),
                        seek_penalty: info.seek_penalty,
                        last_mount: Some(stored_mount),
                        last_seen_at: now,
                    },
                )?;
                let id = roots::insert(
                    tx,
                    &roots::NewRoot {
                        volume_id,
                        rel_path: rel,
                        display_name,
                        enabled: true,
                        added_at: now,
                    },
                )?;
                repo_jobs::enqueue(
                    tx,
                    &jobs::scan_job(id, volume_id, wire::ScanMode::Full, None),
                    now,
                )?;
                roots::get(tx, id)?.ok_or(DbError::NotFound)
            })
            .map_err(database)?;
        self.watch_online(root.id, root.volume_id, path.clone());
        self.refresh_volume_status();
        self.wake();
        root_dto(root, Some(&last_mount), Some(&path), false)
    }

    pub(crate) fn roots_remove(&self, args: wire::RemoveRootArgs) -> Result<(), wire::IpcError> {
        let root = RootId(args.root_id.0);
        let _gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let (volume, running) = self.db.read(|conn| {
            let volume = conn.query_row("SELECT volume_id FROM roots WHERE id=?1", [root], |r| r.get::<_, VolumeId>(0))
                .optional()?.ok_or(DbError::NotFound)?;
            let mut stmt = conn.prepare_cached(
                "SELECT id FROM jobs WHERE state='running' AND ((target_kind='root' AND target_id=?1)
                 OR (target_kind='edition' AND target_id IN (SELECT id FROM editions WHERE root_id=?1)))",
            )?;
            let running = stmt.query_map([root], |r| r.get::<_, JobId>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((volume, running))
        }).map_err(database)?;
        self.stop_watching(root)?;
        let result = (|| {
            if let Ok(scheduler) = self.scheduler() {
                for id in running {
                    scheduler.cancel_id(id).map_err(job)?;
                }
            }
            let changes = self
                .db
                .write(move |tx| {
                    let works = work_ids(tx, root)?;
                    tx.execute(
                        "UPDATE jobs SET state='cancelled',updated_at=?2,finished_at=?2
                     WHERE state='queued' AND target_kind='edition'
                     AND target_id IN (SELECT id FROM editions WHERE root_id=?1)",
                        params![root, now_ms()],
                    )?;
                    if !roots::delete(tx, root)? {
                        return Err(DbError::NotFound);
                    }
                    repo_jobs::enqueue(tx, &jobs::gc_job(), now_ms())?;
                    let mut updated = Vec::new();
                    let mut removed = Vec::new();
                    let mut exists =
                        tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)")?;
                    for work in works {
                        let kept = exists.query_row([work], |r| r.get::<_, bool>(0))?;
                        if kept { &mut updated } else { &mut removed }.push(wire::WorkId(work.0));
                    }
                    Ok((updated, removed))
                })
                .map_err(database)?;
            self.events.changes(vec![], changes.0, changes.1);
            self.refresh_volume_status();
            self.wake();
            Ok(())
        })();
        if result.is_err() {
            if let Some(path) = self.monitor().ok().and_then(|m| m.resolve_root_path(root)) {
                self.watch_online(root, volume, path);
            }
        }
        result
    }

    pub(crate) fn roots_rescan(
        &self,
        args: wire::RescanArgs,
    ) -> Result<wire::JobId, wire::IpcError> {
        let id = RootId(args.root_id.0);
        let _gate = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let job = self
            .db
            .write(move |tx| {
                let volume = tx
                    .query_row("SELECT volume_id FROM roots WHERE id=?1", [id], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .ok_or(DbError::NotFound)?;
                repo_jobs::enqueue(tx, &jobs::scan_job(id, volume, args.mode, None), now_ms())
            })
            .map_err(database)?;
        self.wake();
        Ok(wire::JobId(job.0))
    }
}

fn root_dto(
    root: roots::Root,
    last_mount: Option<&str>,
    path: Option<&Path>,
    scanning: bool,
) -> Result<wire::RootDto, wire::IpcError> {
    let last_known_path = last_mount
        .map(|mount| {
            let path =
                benzi_platform::volume_path(Path::new(mount), &root.rel_path).map_err(platform)?;
            path_string(&path)
        })
        .transpose()?
        .unwrap_or_else(|| root.rel_path.clone());
    Ok(wire::RootDto {
        id: wire::RootId(root.id.0),
        volume_id: wire::VolumeId(root.volume_id.0),
        display_name: root.display_name,
        path: path.map(path_string).transpose()?,
        last_known_path,
        online: path.is_some(),
        enabled: root.enabled,
        edition_count: root.edition_count as u64,
        missing_count: root.missing_count as u64,
        last_full_scan_at: root.last_full_scan_at,
        last_check_at: root.last_check_at,
        scanning,
    })
}

fn bus_type(bus: benzi_platform::BusType) -> roots::BusType {
    use benzi_platform::BusType as Platform;
    use roots::BusType as Core;
    match bus {
        Platform::Usb => Core::Usb,
        Platform::Sata => Core::Sata,
        Platform::Nvme => Core::Nvme,
        Platform::Sas => Core::Sas,
        Platform::Scsi => Core::Scsi,
        Platform::Virtual => Core::Virtual,
        Platform::Unknown => Core::Unknown,
    }
}
