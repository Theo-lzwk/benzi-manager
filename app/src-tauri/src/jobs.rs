use crate::events::Event;
use crate::state::{now_ms, Service};
use benzi_core::{
    db::{
        repo::{editions, jobs as repo, settings, EditionId, RootId, ScanRunId, VolumeId, WorkId},
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    fingerprint::{folder_fp, FP_ALGO},
    folders,
    jobs::{
        default_io_limit, Job, JobContext, JobError, JobHandler, JobKind, JobOutcome, JobResource,
        JobSpec, JobTarget,
    },
    scan::{self, ScanOutcome, ScanRequest},
    thumbs::{self, CoverJobHandler, CoverRelabel, ThumbsGcHandler},
};
use benzi_ipc::{
    JobId, ScanMode, ScanPhase, ScanProgress, ScanStatus, ScanSummary, ThumbReady, ThumbReadyItem,
};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, TryLockError, Weak},
    time::{Duration, Instant},
};

pub(crate) fn scan_job(
    root: RootId,
    volume: VolumeId,
    mode: ScanMode,
    subtree: Option<String>,
) -> JobSpec {
    let (kind, priority) = match mode {
        ScanMode::Full => (JobKind::ScanFull, 2),
        ScanMode::Incremental => (JobKind::ScanIncremental, 2),
        ScanMode::Verify => (JobKind::Verify, 3),
    };
    let mut key = format!("{}:{}", kind.as_str(), root.0);
    if let Some(path) = &subtree {
        key.push(':');
        key.push_str(path);
    }
    JobSpec {
        kind,
        priority,
        resource: JobResource::Io(volume),
        target: Some(JobTarget::Root(root)),
        dedupe_key: Some(key),
        payload: subtree.map(|path| json!({ "subtree": path })),
        max_attempts: 3,
        not_before: None,
    }
}

pub(crate) fn gc_job() -> JobSpec {
    JobSpec {
        kind: JobKind::ThumbsGc,
        priority: 3,
        resource: JobResource::Db,
        target: None,
        dedupe_key: None,
        payload: None,
        max_attempts: 3,
        not_before: None,
    }
}

pub(crate) fn root_is_active(removing: &Mutex<HashSet<RootId>>, root: RootId) -> bool {
    removing.lock().is_ok_and(|marked| !marked.contains(&root))
}

fn active_root(
    conn: &Connection,
    removing: &Mutex<HashSet<RootId>>,
    root: RootId,
) -> Result<bool, DbError> {
    Ok(root_is_active(removing, root)
        && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM roots WHERE id=?1)",
            [root],
            |r| r.get(0),
        )?)
}

fn check_target(service: &Service, target: Option<JobTarget>) -> Result<(), JobError> {
    let present = match target {
        Some(JobTarget::Root(root)) => service
            .db
            .read(|conn| active_root(conn, &service.removing_roots, root))?,
        Some(JobTarget::Edition(id)) => service.db.read(|conn| {
            let root = conn
                .query_row(
                    "SELECT r.id FROM editions e JOIN roots r ON r.id=e.root_id WHERE e.id=?1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(root.is_some_and(|root| root_is_active(&service.removing_roots, root)))
        })?,
        Some(JobTarget::Work(id)) => service.db.read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM works WHERE id=?1)",
                [id],
                |r| r.get(0),
            )?)
        })?,
        None => true,
    };
    if present {
        Ok(())
    } else {
        Err(JobError::Code(ErrorCode::Cancelled))
    }
}

type DoJob = dyn Fn(&Arc<Service>, &Job, &JobContext) -> Result<JobOutcome, JobError> + Send + Sync;

struct Handler {
    name: &'static str,
    service: Weak<Service>,
    run: Box<DoJob>,
}

impl JobHandler for Handler {
    fn kind(&self) -> &'static str {
        self.name
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        let service = self
            .service
            .upgrade()
            .ok_or(JobError::Code(ErrorCode::Cancelled))?;
        if ctx.is_cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        check_target(&service, job.task.target)?;
        let result = (self.run)(&service, job, ctx);
        check_target(&service, job.task.target)?;
        result
    }
}

fn try_enter(gate: &Mutex<()>) -> Option<MutexGuard<'_, ()>> {
    match gate.try_lock() {
        Ok(guard) => Some(guard),
        // 锁只用来协调执行，前一个处理器崩溃后也可继续领取。
        Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

pub(crate) fn handlers(service: &Arc<Service>) -> Vec<Arc<dyn JobHandler>> {
    let wrap = |name, run: Box<DoJob>| -> Arc<dyn JobHandler> {
        Arc::new(Handler {
            name,
            service: Arc::downgrade(service),
            run,
        })
    };
    let gc = ThumbsGcHandler::new(service.db.clone(), service.thumbs.clone());
    let scan_gate = Arc::new(Mutex::new(()));
    // 只在扫描和建议实际执行期间持有，保护分批发布的扫描结果。
    let suggestions_gate = Arc::new(Mutex::new(()));
    let mut handlers = Vec::new();
    for (name, mode) in [
        ("scan_full", ScanMode::Full),
        ("scan_incremental", ScanMode::Incremental),
        ("verify", ScanMode::Verify),
    ] {
        let gate = scan_gate.clone();
        let suggestions_gate = suggestions_gate.clone();
        handlers.push(wrap(
            name,
            Box::new(move |service, job, ctx| {
                let Some(_scan) = try_enter(&gate) else {
                    return Ok(JobOutcome::Busy);
                };
                let Some(_suggestions) = try_enter(&suggestions_gate) else {
                    return Ok(JobOutcome::Busy);
                };
                let outcome = scan_root(service, job, ctx, mode);
                if mode == ScanMode::Full {
                    finish_failed_registration(service, job, outcome)
                } else {
                    outcome
                }
            }),
        ));
    }
    let restore_gate = scan_gate.clone();
    handlers.push(wrap(
        "restore_index",
        Box::new(move |service, job, ctx| {
            let Some(_scan) = try_enter(&restore_gate) else {
                return Ok(JobOutcome::Busy);
            };
            finish_failed_registration(service, job, restore_index(service, job, ctx))
        }),
    ));
    handlers.extend([
        wrap(
            "fingerprint",
            Box::new(|service, job, ctx| fingerprint(service, job, ctx)),
        ),
        wrap("cover", Box::new(cover)),
        wrap(
            "backup",
            Box::new(|service, _, _| {
                service
                    .auto_backup()
                    .map_err(|e| JobError::Code(crate::error::core_code(e.code)))?;
                Ok(JobOutcome::Done)
            }),
        ),
        wrap(
            "ad_check",
            Box::new(|service, job, ctx| {
                let Some(JobTarget::Edition(id)) = job.task.target else {
                    return Err(JobError::Code(ErrorCode::InvalidArgument));
                };
                service.check_ads(id, Some(ctx))?;
                Ok(JobOutcome::Done)
            }),
        ),
        wrap("thumbs_gc", Box::new(move |_, job, ctx| gc.run(job, ctx))),
        wrap(
            "apply_folder_rules",
            Box::new(move |service, job, ctx| {
                let Some(_scan) = try_enter(&scan_gate) else {
                    return Ok(JobOutcome::Busy);
                };
                apply_folder_rules(service, job, ctx)
            }),
        ),
    ]);
    let imports = Mutex::new(());
    handlers.push(wrap(
        JobKind::LocalImport.as_str(),
        Box::new(move |service, job, ctx| {
            let Some(_lease) = try_enter(&imports) else {
                return Ok(JobOutcome::Busy);
            };
            let (dict, _) = service
                .local_dictionary()
                .map_err(|e| JobError::Code(crate::error::core_code(e.code)))?;
            benzi_core::local_import::run(&service.db, job, ctx, dict, |works| {
                service.events.suggestions_changed(&service.db);
                service.events.changes(
                    vec![],
                    works.into_iter().map(|w| benzi_ipc::WorkId(w.0)).collect(),
                    vec![],
                );
            })
        }),
    ));
    let events = service.events.clone();
    let db = service.db.clone();
    let suggest =
        benzi_core::suggestions::SuggestTagsHandler::new(service.db.clone(), move |works| {
            events.suggestions_changed(&db);
            if !works.is_empty() {
                events.changes(
                    vec![],
                    works
                        .into_iter()
                        .map(|id| benzi_ipc::WorkId(id.0))
                        .collect(),
                    vec![],
                );
            }
        });
    handlers.push(wrap(
        suggest.kind(),
        Box::new(move |_, job, ctx| {
            let Some(_suggestions) = try_enter(&suggestions_gate) else {
                return Ok(JobOutcome::Busy);
            };
            suggest.run(job, ctx)
        }),
    ));
    handlers
}

fn finish_failed_registration(
    service: &Service,
    job: &Job,
    outcome: Result<JobOutcome, JobError>,
) -> Result<JobOutcome, JobError> {
    let (Err(error), Some(JobTarget::Root(root))) = (&outcome, job.task.target) else {
        return outcome;
    };
    if error.code() == ErrorCode::Cancelled {
        return outcome;
    }
    let removing = service.removing_roots.clone();
    let released = service.db.write(move |tx| {
        if active_root(tx, &removing, root)? {
            benzi_core::index_copy::finish_registration(tx, root)
        } else {
            Ok(false)
        }
    })?;
    if released {
        log::warn!(
            "索引登记相关任务失败，已转为普通登记 root={} kind={} code={}",
            root.0,
            job.task.kind.as_str(),
            error.code().as_str()
        );
        service.wake();
    }
    outcome
}

fn restore_index(service: &Service, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Root(root)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (scanned, scheduled, pending) = service.db.read(|conn| {
        let (scanned, scheduled) = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM scan_runs WHERE root_id=?1 AND mode='full'
                       AND status IN ('ok','partial')),
                    EXISTS(SELECT 1 FROM jobs WHERE target_kind='root' AND target_id=?1
                       AND kind='scan_full' AND state IN ('queued','running'))",
            [root],
            |r| Ok((r.get::<_, bool>(0)?, r.get::<_, bool>(1)?)),
        )?;
        Ok((
            scanned,
            scheduled,
            benzi_core::index_copy::pending(conn, root)?,
        ))
    })?;
    if !scanned {
        return if scheduled && pending {
            Ok(JobOutcome::Busy)
        } else {
            Err(JobError::Code(ErrorCode::Io))
        };
    }
    if job
        .task
        .payload
        .as_ref()
        .and_then(|p| p.get("restore"))
        .and_then(|v| v.as_bool())
        == Some(false)
    {
        ctx.write_unless_cancelled(move |tx| {
            benzi_core::index_copy::finish_registration(tx, root)
        })?;
    } else {
        // 首扫失败已经转为普通登记，避免重试成功后再与指纹任务争用。
        if !pending {
            return Err(JobError::Code(ErrorCode::NotFound));
        }
        let path = service.copy_root(root).map_err(JobError::Code)?;
        let copy = benzi_core::index_copy::load(&path)
            .map_err(|_| JobError::Code(ErrorCode::Io))?
            .ok_or(JobError::Code(ErrorCode::NotFound))?;
        if ctx.is_cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let removing = service.removing_roots.clone();
        let ((matched, works), favorites_changed) = ctx.write_unless_cancelled(move |tx| {
            if !active_root(tx, &removing, root)? {
                return Err(DbError::NotFound);
            }
            let count = || {
                tx.query_row("SELECT count(*) FROM page_favorites", [], |r| {
                    r.get::<_, i64>(0)
                })
            };
            let before = count()?;
            let result = benzi_core::index_copy::restore(tx, root, &copy)?;
            Ok((result, count()? != before))
        })?;
        if favorites_changed {
            service.events.send(crate::events::Event::Favorites);
        }
        service.events.suggestions_changed(&service.db);
        log::info!(
            "索引恢复完成 root={} 对上版本={} 恢复作品={}",
            root.0,
            matched,
            works
        );
        service.events.reset();
    }
    service.wake();
    Ok(JobOutcome::Done)
}

fn apply_folder_rules(
    service: &Service,
    job: &Job,
    ctx: &JobContext,
) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Root(root)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    if job
        .task
        .payload
        .as_ref()
        .and_then(|p| p.get("rootId"))
        .and_then(|id| id.as_i64())
        != Some(root.0)
    {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    }
    let applied = folders::apply_rules(&service.db, root, now_ms(), || {
        ctx.is_cancelled() || !root_is_active(&service.removing_roots, root)
    })?;
    if !applied {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    service.events.reset();
    Ok(JobOutcome::Done)
}

fn cover(service: &Arc<Service>, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Edition(id)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (edition, source) = service
        .edition_now(id)?
        .ok_or(JobError::Code(ErrorCode::Cancelled))?;
    let root = edition.location.root_id;
    service.root_mount(&source).map_err(JobError::Code)?;
    let mount_service = Arc::downgrade(service);
    let ready_guard = service.removing_roots.clone();
    let events = service.events.clone();
    let handler = CoverJobHandler::new(
        service.db.clone(),
        service.thumbs.clone(),
        move |volume| {
            // 核心在读取前和渲染后、发布前都查询挂载点。
            let service = mount_service.upgrade()?;
            let mount = service.fresh_mount(volume).ok().flatten()?;
            let active = service
                .db
                .read(|conn| active_root(conn, &service.removing_roots, root))
                .ok()?;
            active.then_some(mount)
        },
        move |id, rev| {
            if root_is_active(&ready_guard, root) {
                events.send(Event::Thumbs(ThumbReady {
                    items: vec![ThumbReadyItem {
                        edition_id: benzi_ipc::EditionId(id.0),
                        rev: rev.into(),
                    }],
                }))
            }
        },
    );
    let outcome = handler.run(job, ctx);
    if !matches!(outcome, Ok(JobOutcome::Done)) {
        service.root_mount(&source).map_err(JobError::Code)?;
    }
    outcome
}

#[derive(PartialEq, Eq)]
struct Publication {
    work: WorkId,
    root: RootId,
    status: editions::EditionStatus,
    rel: String,
    bytes: i64,
    mtime: i64,
    pages: i64,
    fingerprint: Option<Vec<u8>>,
}

fn visible_editions(
    db: &LibraryDb,
    root: RootId,
    include_missing: bool,
) -> Result<BTreeMap<EditionId, (Publication, ScanRunId)>, DbError> {
    db.read(|conn| {
        let sql = if include_missing {
            "SELECT id, work_id, root_id, status, rel_path, size_bytes, mtime_ns, page_count, fp, seen_scan_id
             FROM editions WHERE root_id=?1 OR status='missing'"
        } else {
            "SELECT id, work_id, root_id, status, rel_path, size_bytes, mtime_ns, page_count, fp, seen_scan_id
             FROM editions WHERE root_id=?1"
        };
        let mut stmt = conn.prepare_cached(sql)?;
        let rows = stmt.query_map([root], |row| {
            Ok((
                row.get(0)?,
                (Publication {
                    work: row.get(1)?,
                    root: row.get(2)?,
                    status: row.get(3)?,
                    rel: row.get(4)?,
                    bytes: row.get(5)?,
                    mtime: row.get(6)?,
                    pages: row.get(7)?,
                    fingerprint: row.get(8)?,
                }, row.get(9)?),
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn publish_scan(
    service: &Service,
    root: RootId,
    volume: VolumeId,
    before: BTreeMap<EditionId, (Publication, ScanRunId)>,
    scan: Option<&scan::ScanSummary>,
) -> Result<Option<u64>, JobError> {
    let after = visible_editions(&service.db, root, false)?;
    let mut added = Vec::new();
    let mut updated = Vec::new();
    let mut covers = Vec::new();
    let mut new_works = HashSet::new();
    let mut new_editions = 0;
    for (id, (edition, seen)) in after {
        let old = before.get(&id).map(|(publication, _)| publication);
        let work = benzi_ipc::WorkId(edition.work.0);
        if old.is_none() {
            added.push(work);
            // 新建版本由 insert_batch 同时创建作品。排除恢复关联、其他扫描及不可读版本。
            if scan.is_some_and(|s| s.scan_id == seen) {
                new_editions += 1;
                if edition.status == editions::EditionStatus::Ok && edition.pages > 0 {
                    new_works.insert(edition.work);
                }
            }
        } else if old != Some(&edition) {
            updated.push(work);
        }
        if edition.status == editions::EditionStatus::Ok
            && old.is_none_or(|last| {
                last.status != edition.status
                    || last.fingerprint != edition.fingerprint
                    || last.bytes != edition.bytes
                    || last.mtime != edition.mtime
            })
        {
            covers.push(id);
        }
    }
    if !covers.is_empty() {
        let removing = service.removing_roots.clone();
        let published = service.db.write(move |tx| {
            if !active_root(tx, &removing, root)? {
                return Ok(false);
            }
            thumbs::enqueue_covers(tx, &covers, volume)?;
            Ok(true)
        })?;
        if !published {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
    }
    check_target(service, Some(JobTarget::Root(root)))?;
    service.events.changes(added, updated, vec![]);
    // 扫描器在登记版本的事务中同时入队指纹和标签建议任务。
    service.wake();
    // 若发布前已有版本被其他操作移走，无法还原本轮完整计数。
    Ok(scan
        .filter(|s| s.stats.editions_added == new_editions)
        .map(|_| new_works.len() as u64))
}

fn scan_root(
    service: &Service,
    job: &Job,
    ctx: &JobContext,
    mode: ScanMode,
) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Root(root)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (volume, rel, serial, seek_penalty, enabled) = service
        .db
        .read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT r.volume_id,r.rel_path,v.serial,v.seek_penalty,r.enabled
         FROM roots r JOIN volumes v ON v.id=r.volume_id WHERE r.id=?1",
                    [root],
                    |r| {
                        Ok((
                            r.get::<_, VolumeId>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, u32>(2)?,
                            r.get::<_, Option<bool>>(3)?,
                            r.get::<_, bool>(4)?,
                        ))
                    },
                )
                .optional()?)
        })?
        .ok_or(JobError::Code(ErrorCode::Cancelled))?;
    if !enabled || ctx.is_cancelled() {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    let mount = service
        .available_mount(volume, &rel)
        .map_err(JobError::Code)?;
    let path = benzi_platform::volume_path(&mount, &rel)
        .map_err(|e| JobError::Code(ErrorCode::parse(e.code()).unwrap_or(ErrorCode::Io)))?;
    let settings = service.db.read(settings::get)?;
    let req = ScanRequest {
        root_id: root,
        root_path: path,
        mode: match mode {
            ScanMode::Full => scan::ScanMode::Full,
            ScanMode::Incremental => scan::ScanMode::Incremental,
            ScanMode::Verify => scan::ScanMode::Verify,
        },
        threads: settings
            .scan_threads
            .map_or_else(|| default_io_limit(seek_penalty), |n| n as usize),
        subtree: job
            .task
            .payload
            .as_ref()
            .and_then(|p| p.get("subtree"))
            .and_then(|p| p.as_str())
            .map(str::to_owned),
        expected_serial: Some(serial),
    };
    let before = visible_editions(&service.db, root, true)?;
    let start = Instant::now();
    let checkpoint = Cell::new(start);
    let removing = service.removing_roots.clone();
    let result = scan::run_scan_guarded(
        &service.db,
        &req,
        ctx.cancel_flag(),
        Arc::new(move || root_is_active(&removing, root)),
        &|p| {
            if !root_is_active(&service.removing_roots, root) {
                return;
            }
            if checkpoint.get().elapsed() >= Duration::from_secs(5) && !ctx.is_cancelled() {
                checkpoint.set(Instant::now());
                // 重启时重新检查整个请求范围，断点记录上一轮已达到的阶段。
                if let Err(e) = ctx.save_checkpoint(json!({
                    "phase": p.phase,
                    "dirsDone": p.dirs_done,
                    "editionsFound": p.editions_found,
                })) {
                    log::warn!(
                        "保存扫描断点失败 job={} code={}",
                        job.id.0,
                        e.code().as_str()
                    );
                }
            }
            let phase = match p.phase {
                "listing" => ScanPhase::Listing,
                "ingesting" => ScanPhase::Ingesting,
                "fingerprinting" => ScanPhase::Fingerprinting,
                _ => ScanPhase::Checking,
            };
            service.events.send(Event::Progress(ScanProgress {
                job_id: JobId(job.id.0),
                root_id: benzi_ipc::RootId(root.0),
                mode,
                phase,
                dirs_done: p.dirs_done as u64,
                dirs_total: p.dirs_total.map(|n| n as u64),
                editions_found: p.editions_found as u64,
            }));
        },
    );
    if matches!(&result, Err(scan::ScanError::Busy)) {
        return Ok(JobOutcome::Busy);
    }
    let target = check_target(service, Some(JobTarget::Root(root)));
    let (mut status, stats) = match &result {
        Ok(summary) => (
            match summary.status {
                ScanOutcome::Ok => ScanStatus::Ok,
                ScanOutcome::Partial => ScanStatus::Partial,
                ScanOutcome::Failed => ScanStatus::Failed,
                ScanOutcome::Cancelled => ScanStatus::Cancelled,
            },
            summary.stats,
        ),
        Err(e) if ctx.is_cancelled() || e.code() == ErrorCode::Cancelled => {
            (ScanStatus::Cancelled, scan::ScanStats::default())
        }
        Err(_) => (ScanStatus::Failed, scan::ScanStats::default()),
    };
    if let Err(e) = &target {
        status = if e.code() == ErrorCode::Cancelled {
            ScanStatus::Cancelled
        } else {
            ScanStatus::Failed
        };
    }
    let summary = ScanSummary {
        job_id: JobId(job.id.0),
        root_id: benzi_ipc::RootId(root.0),
        mode,
        status,
        duration_ms: start.elapsed().as_millis() as u64,
        added: stats.editions_added as u64,
        updated: stats.editions_updated as u64,
        missing: stats.editions_missing as u64,
        relinked: stats.editions_relinked as u64,
        issues: stats.issues as u64,
    };
    log::info!(target: "scan",
        "扫描结束 root={} mode={mode:?} status={status:?} 用时={:.3}s 新增={} 更新={} 失效={} 重新关联={} 问题={} 线程={}",
        root.0, summary.duration_ms as f64 / 1000.0, summary.added, summary.updated,
        summary.missing, summary.relinked, summary.issues, req.threads,
    );
    service.events.send(Event::Finished(summary));
    target?;
    let added_works = publish_scan(service, root, volume, before, result.as_ref().ok())?;
    if mode != ScanMode::Verify && matches!(status, ScanStatus::Ok | ScanStatus::Partial) {
        let service_guard = service.removing_roots.clone();
        service.db.write(move |tx| {
            if active_root(tx, &service_guard, root)? && !benzi_core::index_copy::pending(tx, root)?
            {
                repo::enqueue_folder_rules(tx, root, now_ms())?;
            }
            Ok(())
        })?;
        service.wake();
    }
    if status == ScanStatus::Cancelled {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    if result.is_err() {
        service
            .available_mount(volume, &rel)
            .map_err(JobError::Code)?;
    }
    match result {
        Ok(scan) => {
            if mode != ScanMode::Verify {
                // 复用任务断点保存最终结果。重试或断点恢复可能已有一部分入库，不报不完整数字。
                let count = added_works.filter(|_| job.attempts == 0 && job.checkpoint.is_none());
                ctx.save_checkpoint(json!({"scanId": scan.scan_id.0, "addedWorks": count}))?;
            }
            Ok(JobOutcome::Done)
        }
        Err(e) => Err(JobError::Code(e.code())),
    }
}

fn fingerprint(service: &Service, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
    let Some(JobTarget::Edition(id)) = job.task.target else {
        return Err(JobError::Code(ErrorCode::InvalidArgument));
    };
    let (edition, source) = service
        .edition_now(id)?
        .ok_or(JobError::Code(ErrorCode::Cancelled))?;
    if edition.status != editions::EditionStatus::Ok {
        return Ok(JobOutcome::Done);
    }
    // 指纹可能已在上次尝试中提交，后续的封面处理仍需要完成。
    let fingerprint = if let Some(fingerprint) = edition.fingerprint {
        fingerprint
    } else {
        let mount = service.root_mount(&source).map_err(JobError::Code)?;
        let recheck = |code| JobError::Code(service.root_mount(&source).err().unwrap_or(code));
        let location = source.resolve(&mount).map_err(|e| recheck(e.code()))?;
        let bytes = match source.format {
            editions::EditionFormat::Folder => folder_fp(&location.path),
            editions::EditionFormat::Zip | editions::EditionFormat::Cbz => {
                benzi_core::fingerprint::zip_fp(&location.path)
            }
        }
        .map_err(|e| recheck(e.code()))?;
        if service.root_mount(&source).map_err(JobError::Code)? != mount {
            return Ok(JobOutcome::Requeue);
        }
        editions::Fingerprint {
            bytes,
            algorithm: FP_ALGO,
        }
    };
    if ctx.is_cancelled() {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    let work = edition.work_id;
    let root = edition.location.root_id;
    let removing = service.removing_roots.clone();
    let revisions = service.db.write(move |tx| {
        if !active_root(tx, &removing, root)? {
            return Ok(None);
        }
        let current = editions::get(tx, id)?.ok_or(DbError::NotFound)?;
        if current.status != edition.status
            || current.file != edition.file
            || current.location != edition.location
            || current.fingerprint != edition.fingerprint
        {
            return Ok(Some(None));
        }
        let opts = settings::get(tx)?;
        let quality = u8::try_from(opts.thumb_quality)
            .map_err(|_| DbError::InvalidArgument("封面质量超出范围"))?;
        let page = thumbs::cover_page(tx, id, current.file.page_count)?;
        let rev = |fingerprint| {
            thumbs::page_cover_rev(
                thumbs::cover_rev(
                    fingerprint,
                    current.file.size_bytes,
                    current.file.mtime_ns,
                    opts.thumb_size,
                    quality,
                ),
                page,
            )
        };
        let previous = rev(None);
        if current.fingerprint.is_none() {
            editions::set_fingerprint(tx, id, Some(fingerprint), now_ms())?;
        }
        Ok(Some(Some((previous, rev(Some(fingerprint))))))
    })?;
    let Some((previous, current)) = revisions.ok_or(JobError::Code(ErrorCode::Cancelled))? else {
        return Ok(JobOutcome::Requeue);
    };
    check_target(service, job.task.target)?;
    let relabel = thumbs::relabel_cover(
        service.db.clone(),
        &service.thumbs,
        id,
        previous,
        current.clone(),
    )
    .unwrap_or_else(|e| {
        log::warn!("封面改标签失败 edition={} code={}", id.0, e.code().as_str());
        CoverRelabel::Missing
    });
    match relabel {
        CoverRelabel::Updated { cover } => {
            ctx.record_cover_relabel();
            if cover {
                service.events.send(Event::Thumbs(ThumbReady {
                    items: vec![ThumbReadyItem {
                        edition_id: benzi_ipc::EditionId(id.0),
                        rev: current,
                    }],
                }));
            }
        }
        CoverRelabel::Current => {}
        CoverRelabel::Missing => {
            let removing = service.removing_roots.clone();
            service.db.write(move |tx| {
                if active_root(tx, &removing, root)? && editions::get(tx, id)?.is_some() {
                    repo::enqueue(tx, &thumbs::cover_job(id, source.volume_id, 2), now_ms())?;
                }
                Ok(())
            })?;
            service.wake();
        }
    }
    service.events.updated(benzi_ipc::WorkId(work.0));
    Ok(JobOutcome::Done)
}
