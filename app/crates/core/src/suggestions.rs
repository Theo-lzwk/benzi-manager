//! 标签建议生成任务及词典升级检查。

use crate::{
    db::{
        repo::{
            editions::EditionStatus, jobs as repo, settings, suggestions, tag_aliases, EditionId,
            JobId, WorkId,
        },
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    jobs::{now_ms, Job, JobContext, JobError, JobHandler, JobKind, JobOutcome},
    naming,
};
use rusqlite::{params, Connection, Transaction};
use std::{collections::BTreeMap, sync::Arc};

const BATCH_SIZE: usize = 500;
const VERSION_KEY: &str = "suggest.dict_version";
const CANCELLED_VERSION_KEY: &str = "suggest.cancelled_dict_version";

fn version(revision: i64) -> String {
    let builtin = naming::dictionary_version();
    if revision == 0 {
        builtin.to_string()
    } else {
        format!("{builtin}:{revision}")
    }
}

pub(crate) fn enqueue_if_stale(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    let handled: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key IN (?1,?2) AND value=?3)",
        params![
            VERSION_KEY,
            CANCELLED_VERSION_KEY,
            version(tag_aliases::revision(tx)?)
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
        params![CANCELLED_VERSION_KEY, version(tag_aliases::revision(tx)?)],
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
    mut on_batch: impl FnMut(usize),
) -> Result<(), JobError> {
    generate_for_job(db, works, None, cancelled, |changes, _| on_batch(changes))
}

enum Batch {
    Committed(usize, Vec<WorkId>),
    Cancelled,
    Superseded,
}

#[derive(PartialEq, Eq)]
struct EditionSnapshot {
    id: EditionId,
    name: String,
    status: EditionStatus,
}

fn edition_snapshots(
    conn: &Connection,
    ids_json: &str,
) -> Result<BTreeMap<WorkId, Vec<EditionSnapshot>>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT work_id,id,name,status FROM editions
         WHERE work_id IN (SELECT value FROM json_each(?1)) ORDER BY work_id,id",
    )?;
    let rows = stmt.query_map([ids_json], |row| {
        Ok((
            row.get(0)?,
            EditionSnapshot {
                id: row.get(1)?,
                name: row.get(2)?,
                status: row.get(3)?,
            },
        ))
    })?;
    let mut snapshots = BTreeMap::<_, Vec<_>>::new();
    for row in rows {
        let (id, edition) = row?;
        snapshots.entry(id).or_default().push(edition);
    }
    Ok(snapshots)
}

fn generate_for_job(
    db: &LibraryDb,
    works: &[WorkId],
    job: Option<JobId>,
    cancelled: impl Fn() -> bool,
    mut on_batch: impl FnMut(usize, Vec<WorkId>),
) -> Result<(), JobError> {
    let (revision, aliases) = db.read(|conn| {
        let view = conn.unchecked_transaction()?;
        Ok((
            tag_aliases::revision(&view)?,
            Arc::new(tag_aliases::Aliases::load(&view)?),
        ))
    })?;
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
        let snapshot_ids = ids_json.clone();
        let snapshots = db.read(move |conn| edition_snapshots(conn, &snapshot_ids))?;
        let batch: Vec<_> = ids
            .into_iter()
            .map(|id| {
                let items = snapshots
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter(|edition| edition.status != EditionStatus::Missing)
                    .flat_map(|edition| {
                        naming::suggest_with(&edition.name, |pattern, ip| aliases.get(pattern, ip))
                    })
                    .collect();
                (id, items)
            })
            .collect();
        if cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let aliases = aliases.clone();
        let result = db.write(move |tx| {
            if cancellation_requested(tx, job)? {
                return Ok(Batch::Cancelled);
            }
            // 别名修改已在同一个事务登记全量重建，旧快照不能再自动写标签。
            if tag_aliases::revision(tx)? != revision {
                return Ok(Batch::Superseded);
            }
            let mut ip = suggestions::ip_names(tx)?;
            let settings = settings::get(tx)?;
            let mut options = suggestions::Generation {
                protection: crate::reading_tags::policy::PendingProtection::library(tx, &aliases)?,
                ip_names: &mut ip,
                aliases: &aliases,
                auto_accept: &settings.suggest_auto_accept,
                now: now_ms(),
            };
            let mut changed = 0;
            let mut updated = Vec::new();
            let mut stale = Vec::new();
            let current = edition_snapshots(tx, &ids_json)?;
            for (id, items) in batch {
                if snapshots.get(&id) != current.get(&id) {
                    stale.push(id);
                    continue;
                }
                let (pending, accepted) = suggestions::replace(tx, id, items, &mut options)?;
                changed += pending + accepted;
                if accepted != 0 {
                    updated.push(id);
                }
            }
            if !stale.is_empty() {
                repo::enqueue_suggestions(tx, &stale, options.now)?;
            }
            Ok(Batch::Committed(changed, updated))
        })?;
        match result {
            Batch::Committed(changed, updated) => on_batch(changed, updated),
            Batch::Cancelled => return Err(JobError::Code(ErrorCode::Cancelled)),
            Batch::Superseded => return Ok(()),
        }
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
            if tag_aliases::revision(tx)? != revision {
                return Ok(true);
            }
            tx.execute(
                "INSERT INTO meta(key,value) VALUES (?1,?2)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![VERSION_KEY, version(revision)],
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
    on_changed: Box<dyn Fn(Vec<WorkId>) + Send + Sync>,
}

impl SuggestTagsHandler {
    /// 创建建议任务处理器和提交后的通知回调。
    pub fn new(
        db: Arc<LibraryDb>,
        on_changed: impl Fn(Vec<WorkId>) + Send + Sync + 'static,
    ) -> Self {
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
        let mut updated = Vec::new();
        let result = generate_for_job(
            &self.db,
            &works,
            Some(job.id),
            || context.is_cancelled(),
            |count, works| {
                changed |= count != 0;
                updated.extend(works);
            },
        );
        if changed || result.is_ok() {
            (self.on_changed)(updated);
        }
        result.map(|()| JobOutcome::Done)
    }
}
