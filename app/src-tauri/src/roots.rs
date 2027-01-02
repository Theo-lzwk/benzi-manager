use crate::{
    dto,
    error::{database, error, io as io_error, job, path_string, platform},
    jobs, paths,
    state::{now_ms, work_ids, RootRemoval, Service},
};
use benzi_core::{
    db::repo::{editions, jobs as repo_jobs, roots, JobId, RootId, VolumeId},
    error::{DbError, ErrorCode},
    index_copy::{self, CopySummary},
};
use benzi_ipc as wire;
use rusqlite::{params, OptionalExtension, Transaction};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

impl Service {
    pub(crate) fn roots_list(&self) -> Result<Vec<wire::RootDto>, wire::IpcError> {
        let (roots, volumes, running, undecided, protected) = self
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
                let protected = view.prepare("SELECT id FROM roots JOIN settings ON key='index.restore.'||roots.id WHERE value='blocked'")?
                        .query_map([], |r| r.get::<_, RootId>(0))?.collect::<rusqlite::Result<HashSet<_>>>()?;
                Ok((
                    roots::list(&view)?,
                    roots::list_volumes(&view)?,
                    running,
                    index_copy::undecided_copies(&view)?,
                    protected,
                ))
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
                let availability = monitor
                    .as_ref()
                    .map_or(Err(ErrorCode::LibraryOffline), |m| {
                        m.root_availability(root.id, root.volume_id)
                    });
                let path = availability.as_ref().ok().map(PathBuf::as_path);
                let reason = availability.as_ref().err().map(|code| match *code {
                    ErrorCode::RootMissing => wire::RootOfflineReason::RootMissing,
                    _ => wire::RootOfflineReason::VolumeOffline,
                });
                let scanning = running.contains(&root.id);
                let pending = undecided.get(&root.id).and_then(|summary| {
                    summary.or_else(|| path.and_then(|p| load_index_copy_info(p).ok().flatten()))
                });
                let blocked = protected.contains(&root.id);
                let mut dto = root_dto(
                    root,
                    volume.info.last_mount.as_deref(),
                    path,
                    reason,
                    scanning,
                )?;
                dto.index_copy_protected = blocked.then_some(true);
                dto.pending_index_copy = pending.map(index_copy_dto);
                Ok(dto)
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
        if paths::physical_overlap(&path, &self.catalog.data)? {
            return Err(error(ErrorCode::PathNotAllowed));
        }

        let mut manifest = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let (_, rel) = benzi_platform::split_volume_path(&path).map_err(platform)?;
        let info = self.probe.volume_of(&path).map_err(platform)?;
        let mut registry = self.catalog.guard()?;
        let candidate = paths::RegisteredRoot {
            path: path.clone(),
            volume_serial: info.serial,
            rel_path: rel.clone(),
        };
        registry.verify_assignment(&self.record, std::slice::from_ref(&candidate))?;
        // 按规范化的实际卷身份判断，即使根目录已暂时离线。
        let mounts = self.probe.mounted_volumes().map_err(platform)?;
        let mut matches = mounts
            .volumes
            .into_iter()
            .filter(|v| v.serial == info.serial);
        let mount = matches
            .next()
            .ok_or_else(|| error(ErrorCode::LibraryOffline))?
            .mount;
        let registered = benzi_platform::volume_path(&mount, &rel).map_err(platform)?;
        if matches.next().is_some()
            || paths::identity(&registered).map_err(io_error)?
                != paths::identity(&path).map_err(io_error)?
        {
            return Err(error(ErrorCode::Conflict).with_detail("无法确认根目录的卷和文件身份"));
        }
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
            if paths::physical_overlap(&path, &known)? {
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
        let serial = info.serial;
        let result = load_index_copy_info(&path);
        let blocked = result.is_err();
        let index_copy = result.ok().flatten();
        let root =
            self.write_root_change(&mut manifest, &mut registry, Some(candidate), move |tx| {
                let now = now_ms();
                let volume_id = roots::upsert_volume(
                    tx,
                    &roots::VolumeInfo {
                        serial,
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
                if let Some(summary) = index_copy {
                    index_copy::hold_registration(tx, id, summary)?;
                } else if blocked {
                    index_copy::protect(tx, id)?;
                }
                repo_jobs::enqueue(
                    tx,
                    &jobs::scan_job(id, volume_id, wire::ScanMode::Full, None),
                    now,
                )?;
                roots::get(tx, id)?.ok_or(DbError::NotFound)
            })?;
        drop(registry);
        log::info!("添加根目录 root={} serial={serial:08x}", root.id.0);
        self.watch_online(root.id, root.volume_id, path.clone());
        self.refresh_volume_status();
        self.wake();
        let mut dto = root_dto(root, Some(&last_mount), Some(&path), None, false)?;
        dto.index_copy_protected = blocked.then_some(true);
        dto.index_copy = index_copy.map(index_copy_dto);
        Ok(dto)
    }

    pub(crate) fn roots_remove(&self, args: wire::RemoveRootArgs) -> Result<(), wire::IpcError> {
        self.remove_root(RootId(args.root_id.0), || {})
    }

    pub(crate) fn roots_prune_missing(
        &self,
        args: wire::PruneMissingArgs,
    ) -> Result<wire::PruneMissingResult, wire::IpcError> {
        let root = args.root_id.map(|id| RootId(id.0));
        let (editions_removed, works_removed) = self
            .db
            .write(move |tx| {
                let busy: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE state='running'
                     AND kind IN ('scan_full','scan_incremental','verify','restore_index')
                     AND (?1 IS NULL OR (target_kind='root' AND target_id=?1)))",
                    [root.map(|id| id.0)],
                    |row| row.get(0),
                )?;
                if busy {
                    return Ok(None);
                }
                let counts = editions::prune_missing(tx, root)?;
                if counts.0 > 0 {
                    repo_jobs::enqueue(tx, &jobs::gc_job(), now_ms())?;
                }
                Ok(Some(counts))
            })
            .map_err(database)?
            .ok_or_else(|| {
                wire::IpcError::new(wire::ErrorCode::Busy, "扫描进行中，请稍后再清理失效记录")
            })?;
        if editions_removed > 0 {
            self.events.reset();
            self.events.suggestions_changed(&self.db);
            self.wake();
            log::info!("清理失效版本 {editions_removed}，孤儿作品 {works_removed}");
        }
        Ok(wire::PruneMissingResult {
            editions_removed,
            works_removed,
        })
    }

    pub(crate) fn remove_root(
        &self,
        root: RootId,
        after_running_query: impl FnOnce(),
    ) -> Result<(), wire::IpcError> {
        self.remove_root_with_timeout(root, after_running_query, Duration::from_secs(10))
    }

    pub(crate) fn remove_root_with_timeout(
        &self,
        root: RootId,
        after_running_query: impl FnOnce(),
        timeout: Duration,
    ) -> Result<(), wire::IpcError> {
        let deadline = Instant::now() + timeout;
        let _ownership = self.wait_for_copy(deadline).map_err(error)?;
        let mut manifest = self
            .roots_gate
            .lock()
            .map_err(|_| error(ErrorCode::Internal))?;
        let removal = RootRemoval::mark(self, root)?;
        let (volume, serial, running) = self.db.read(|conn| {
            let (volume, serial) = conn.query_row("SELECT r.volume_id,v.serial FROM roots r JOIN volumes v ON v.id=r.volume_id WHERE r.id=?1", [root], |r| Ok((r.get::<_, VolumeId>(0)?, r.get::<_, u32>(1)?)))
                .optional()?.ok_or(DbError::NotFound)?;
            let mut stmt = conn.prepare_cached(
                "SELECT id FROM jobs WHERE state='running' AND ((target_kind='root' AND target_id=?1)
                 OR (target_kind='edition' AND target_id IN (SELECT id FROM editions WHERE root_id=?1)))",
            )?;
            let running = stmt.query_map([root], |r| r.get::<_, JobId>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((volume, serial, running))
        }).map_err(database)?;
        after_running_query();
        self.stop_watching(root)?;
        let changes = (|| {
            if !running.is_empty() {
                let scheduler = self.scheduler()?;
                for &id in &running {
                    scheduler.cancel_id(id).map_err(job)?;
                }
                for id in running {
                    self.wait_for_job(id, deadline)?;
                }
            }
            let mut registry = self.catalog.guard()?;
            self.write_root_change(&mut manifest, &mut registry, None, move |tx| {
                let works = work_ids(tx, root)?;
                let affected_roots = roots::roots_sharing_works(tx, root)?;
                tx.execute(
                    "UPDATE jobs SET state='cancelled',updated_at=?2,finished_at=?2
                     WHERE state='queued' AND target_kind='edition'
                     AND target_id IN (SELECT id FROM editions WHERE root_id=?1)",
                    params![root, now_ms()],
                )?;
                tx.execute(
                    "DELETE FROM settings WHERE key IN ('index.pending.'||?1,'index.restore.'||?1)",
                    [root],
                )?;
                let has_favorites: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM page_favorites f JOIN editions e
                     ON e.work_id=f.work_id WHERE e.root_id=?1 AND
                     (e.id=f.edition_id OR NOT EXISTS(SELECT 1 FROM editions other
                      WHERE other.work_id=f.work_id AND other.root_id<>?1)))",
                    [root],
                    |row| row.get(0),
                )?;
                if !roots::delete(tx, root)? {
                    return Err(DbError::NotFound);
                }
                for affected in affected_roots {
                    repo_jobs::enqueue_folder_rules(tx, affected, now_ms())?;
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
                Ok((updated, removed, has_favorites))
            })
        })();
        drop(removal);
        match changes {
            Ok((updated, removed, has_favorites)) => {
                log::info!("删除根目录 root={} serial={serial:08x}", root.0);
                self.events.changes(vec![], updated, removed);
                if has_favorites {
                    self.events.send(crate::events::Event::Favorites);
                }
                self.refresh_volume_status();
                self.wake();
                Ok(())
            }
            Err(e) => {
                if let Some(path) = self.monitor().ok().and_then(|m| m.resolve_root_path(root)) {
                    self.watch_online(root, volume, path);
                }
                Err(e)
            }
        }
    }

    fn wait_for_job(&self, id: JobId, deadline: Instant) -> Result<(), wire::IpcError> {
        while self
            .db
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND state='running')",
                    [id],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .map_err(database)?
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                log::warn!("取消根目录任务 {} 超时，保留原登记", id.0);
                return Err(error(ErrorCode::Busy).with_detail("任务仍在停止中，请稍后重试"));
            }
            thread::sleep(remaining.min(Duration::from_millis(20)));
        }
        Ok(())
    }

    fn write_root_change<R: Send + 'static>(
        &self,
        manifest: &mut paths::RootsManifest,
        registry: &mut crate::registry::CatalogGuard<'_>,
        added: Option<paths::RegisteredRoot>,
        change: impl FnOnce(&Transaction<'_>) -> Result<R, DbError> + Send + 'static,
    ) -> Result<R, wire::IpcError> {
        let published = registry.roots_mut(&self.record)?;
        let mut known = published.clone();
        known.extend(added);
        let probe = self.probe.clone();
        let record = self.record.clone();
        manifest.invalidate(&self.data_dir)?;
        let result = self
            .db
            .write(move |tx| {
                crate::libraries::verify_binding(tx, &record)
                    .map_err(|_| DbError::InvalidArgument("资料库身份或代次已变化"))?;
                let value = change(tx)?;
                // 在提交前取得本次事务的准确根集合。无法对应已核验的路径就回滚，
                // 不能等提交后再依赖一次可能失败的查询或清单写入。
                let entries = paths::registered_roots(tx, probe.as_ref(), &known)
                    .map_err(|_| DbError::InvalidArgument("无法确认变更后的根归属"))?;
                if entries.iter().any(|entry| !known.contains(entry)) {
                    return Err(DbError::InvalidArgument("出现未核验的根目录"));
                }
                Ok((value, entries))
            })
            .map_err(database);
        match result {
            Ok((value, entries)) => {
                published.clone_from(&entries);
                manifest.committed(entries, &self.data_dir);
                Ok(value)
            }
            Err(e) => {
                manifest.committed(published.clone(), &self.data_dir);
                Err(e)
            }
        }
    }

    pub(crate) fn roots_restore_index(
        &self,
        args: wire::RestoreIndexArgs,
    ) -> Result<wire::JobId, wire::IpcError> {
        let id = RootId(args.root_id.0);
        let job = self
            .db
            .write(move |tx| {
                let root = roots::get(tx, id)?.ok_or(DbError::NotFound)?;
                let mut spec = jobs::scan_job(id, root.volume_id, wire::ScanMode::Full, None);
                spec.kind = repo_jobs::JobKind::RestoreIndex;
                spec.payload = Some(serde_json::json!({"restore":args.restore.unwrap_or(true)}));
                spec.dedupe_key = Some(format!("restore_index:{}", id.0));
                repo_jobs::enqueue(tx, &spec, now_ms())
            })
            .map_err(database)?;
        self.wake();
        Ok(wire::JobId(job.0))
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
    offline_reason: Option<wire::RootOfflineReason>,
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
        index_copy: None,
        pending_index_copy: None,
        id: wire::RootId(root.id.0),
        volume_id: wire::VolumeId(root.volume_id.0),
        display_name: root.display_name,
        path: path.map(path_string).transpose()?,
        last_known_path,
        online: path.is_some(),
        offline_reason,
        enabled: root.enabled,
        edition_count: root.edition_count as u64,
        missing_count: root.missing_count as u64,
        last_full_scan_at: root.last_full_scan_at,
        last_check_at: root.last_check_at,
        index_copy_protected: None,
        index_copy_at: Some(path.and_then(index_copy::modified_at)),
        scanning,
    })
}

fn load_index_copy_info(path: &Path) -> std::io::Result<Option<CopySummary>> {
    match index_copy::load(path) {
        Ok(copy) => Ok(copy.map(|copy| {
            let (works, editions) = copy.counts();
            CopySummary {
                written_at: copy.written_at,
                works: works as u32,
                editions: editions as u32,
            }
        })),
        Err(error) => {
            log::warn!("无法解析索引副本，已保留原件 kind={:?}", error.kind());
            Err(error)
        }
    }
}

fn index_copy_dto(summary: CopySummary) -> wire::IndexCopyInfo {
    wire::IndexCopyInfo {
        written_at: summary.written_at,
        works: summary.works,
        editions: summary.editions,
    }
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

#[cfg(test)]
mod index_copy_tests {
    use super::{root_dto, roots, wire, Path, RootId, VolumeId};

    fn index_copy_at(path: Option<&Path>) -> serde_json::Value {
        let root = roots::Root {
            id: RootId(1),
            volume_id: VolumeId(1),
            rel_path: String::new(),
            display_name: "示例".into(),
            enabled: true,
            added_at: 0,
            last_full_scan_at: None,
            last_check_at: None,
            edition_count: 0,
            missing_count: 0,
        };
        let dto = root_dto(root, None, path, None, false).unwrap();
        let json = serde_json::to_value(&dto).unwrap();
        let decoded: wire::RootDto = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(dto, decoded);
        json.get("indexCopyAt").unwrap().clone()
    }

    #[test]
    fn index_copy_at_handles_missing_present_and_offline() {
        let root = tempfile::tempdir().unwrap();
        let online = Some(root.path());
        assert_eq!(index_copy_at(online), serde_json::Value::Null);

        let directory = root.path().join(".benzi");
        std::fs::create_dir(&directory).unwrap();
        let file = std::fs::File::create(directory.join("index.json.gz")).unwrap();
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123);
        file.set_modified(time).unwrap();
        drop(file);
        assert_eq!(index_copy_at(online), 1_700_000_000_123_i64);
        assert_eq!(index_copy_at(None), serde_json::Value::Null);
    }
}
