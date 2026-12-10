//! 标签建议生成任务及词典升级检查。

use crate::{
    db::{
        repo::{jobs as repo, suggestions, JobId, WorkId},
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    jobs::{now_ms, Job, JobContext, JobError, JobHandler, JobKind, JobOutcome},
    naming,
};
use rusqlite::{params, Transaction};
use std::{collections::BTreeMap, sync::Arc};

const BATCH_SIZE: usize = 500;
const VERSION_KEY: &str = "suggest.dict_version";
const CANCELLED_VERSION_KEY: &str = "suggest.cancelled_dict_version";

pub(crate) fn enqueue_if_stale(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    let handled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key IN (?1,?2) AND value=?3)",
        params![
            VERSION_KEY,
            CANCELLED_VERSION_KEY,
            naming::dictionary_version().to_string()
        ],
        |row| row.get(0),
    )?;
    if !handled {
        repo::enqueue_suggestions(tx, &[], now)?;
    }
    Ok(())
}

pub(crate) fn record_cancelled_rebuild(tx: &Transaction<'_>) -> Result<(), DbError> {
    // 同一词典版本由用户手动重建；词典再次升级时仍可自动重建。
    tx.execute(
        "INSERT INTO meta(key,value) VALUES (?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![
            CANCELLED_VERSION_KEY,
            naming::dictionary_version().to_string()
        ],
    )?;
    Ok(())
}

fn cancellation_requested(tx: &Transaction<'_>, job: Option<JobId>) -> Result<bool, DbError> {
    let Some(id) = job else { return Ok(false) };
    // 与任务取消请求通过同一个写入队列排序。
    Ok(tx
        .prepare_cached("SELECT last_error IS 'cancelled' FROM jobs WHERE id=?1")?
        .query_row([id], |row| row.get(0))?)
}

/// 执行全库或指定作品的建议生成，向回调报告每批已提交的变更条数。
/// 每批提交前观察取消信号，全库生成正常完成时才登记词典版本。
pub fn generate(
    db: &LibraryDb,
    works: &[WorkId],
    cancelled: impl Fn() -> bool,
    on_batch: impl FnMut(usize),
) -> Result<(), JobError> {
    generate_for_job(db, works, None, cancelled, on_batch)
}

fn generate_for_job(
    db: &LibraryDb,
    works: &[WorkId],
    job: Option<JobId>,
    cancelled: impl Fn() -> bool,
    mut on_batch: impl FnMut(usize),
) -> Result<(), JobError> {
    let mut selected = works.to_vec();
    selected.sort_unstable();
    selected.dedup();
    let mut targeted = selected.chunks(BATCH_SIZE);
    let full = selected.is_empty();
    let max_id = if full {
        db.read(|conn| {
            Ok(conn.query_row("SELECT max(id) FROM works", [], |row| {
                row.get::<_, Option<i64>>(0)
            })?)
        })?
    } else {
        None
    };
    let mut after = None;
    loop {
        if cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let ids = if let Some(max_id) = max_id {
            db.read(move |conn| {
                let mut stmt = conn.prepare_cached(
                    "SELECT id FROM works WHERE id BETWEEN ?1 AND ?2 ORDER BY id LIMIT ?3",
                )?;
                let rows = stmt.query_map(
                    params![
                        after.map_or(i64::MIN, |id: i64| id.saturating_add(1)),
                        max_id,
                        BATCH_SIZE
                    ],
                    |row| row.get(0),
                )?;
                Ok(rows.collect::<rusqlite::Result<Vec<WorkId>>>()?)
            })?
        } else {
            targeted.next().unwrap_or_default().to_vec()
        };
        let Some(last) = ids.last() else { break };
        after = Some(last.0);
        let ids_json = serde_json::json!(ids.iter().map(|id| id.0).collect::<Vec<_>>()).to_string();
        let names = db.read(move |conn| {
            let mut stmt = conn.prepare_cached(
                "SELECT work_id,name FROM editions WHERE status<>'missing'
                 AND work_id IN (SELECT value FROM json_each(?1)) ORDER BY work_id,id",
            )?;
            let rows = stmt.query_map([ids_json], |row| {
                Ok((row.get::<_, WorkId>(0)?, row.get::<_, String>(1)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        let mut batch: BTreeMap<_, Vec<_>> = ids.into_iter().map(|id| (id, Vec::new())).collect();
        for (id, name) in names {
            if let Some(items) = batch.get_mut(&id) {
                items.extend(naming::suggest(&name));
            }
        }
        if cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let changed = db.write(move |tx| {
            if cancellation_requested(tx, job)? {
                return Ok(None);
            }
            let now = now_ms();
            let ip = suggestions::ip_names(tx)?;
            let mut changed = 0;
            for (id, items) in batch {
                changed += suggestions::replace(tx, id, items, &ip, now)?;
            }
            Ok(Some(changed))
        })?;
        let Some(changed) = changed else {
            return Err(JobError::Code(ErrorCode::Cancelled));
        };
        on_batch(changed);
        if after == max_id && full {
            break;
        }
    }
    if cancelled() {
        return Err(JobError::Code(ErrorCode::Cancelled));
    }
    if full {
        let recorded = db.write(move |tx| {
            if cancellation_requested(tx, job)? {
                return Ok(false);
            }
            tx.execute(
                "INSERT INTO meta(key,value) VALUES (?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![VERSION_KEY, naming::dictionary_version().to_string()],
            )?;
            tx.execute("DELETE FROM meta WHERE key=?1", [CANCELLED_VERSION_KEY])?;
            Ok(true)
        })?;
        if !recorded {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
    }
    Ok(())
}

/// 持久化建议任务的处理器。每次成功执行或提交了部分变动后调用回调。
pub struct SuggestTagsHandler {
    db: Arc<LibraryDb>,
    on_changed: Box<dyn Fn() + Send + Sync>,
}

impl SuggestTagsHandler {
    /// 创建建议任务处理器和提交后的通知回调。
    pub fn new(db: Arc<LibraryDb>, on_changed: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            db,
            on_changed: Box::new(on_changed),
        }
    }
}

impl JobHandler for SuggestTagsHandler {
    fn kind(&self) -> &'static str {
        JobKind::SuggestTags.as_str()
    }

    fn run(&self, job: &Job, context: &JobContext) -> Result<JobOutcome, JobError> {
        let works = job
            .task
            .payload
            .as_ref()
            .and_then(serde_json::Value::as_array)
            .ok_or(JobError::Code(ErrorCode::InvalidArgument))?
            .iter()
            .map(|value| {
                value
                    .as_i64()
                    .map(WorkId)
                    .ok_or(JobError::Code(ErrorCode::InvalidArgument))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut changed = false;
        let result = generate_for_job(
            &self.db,
            &works,
            Some(job.id),
            || context.is_cancelled(),
            |count| changed |= count != 0,
        );
        if changed || result.is_ok() {
            (self.on_changed)();
        }
        result.map(|()| JobOutcome::Done)
    }
}
