//! 调度器持久任务及状态转换。

use super::{text_enum, EditionId, JobId, RootId, VolumeId, WorkId};
use crate::error::{DbError, ErrorCode};
use rusqlite::{params, types::Type, Connection, OptionalExtension, Row, Transaction};
use serde_json::Value;

text_enum! {
    /// 要持久化的任务类型。
    JobKind {
        Fingerprint => "fingerprint", Cover => "cover", ScanFull => "scan_full",
        ScanIncremental => "scan_incremental", Verify => "verify",
        ApplyFolderRules => "apply_folder_rules", ThumbsGc => "thumbs_gc", Backup => "backup",
        AdCheck => "ad_check",
        SuggestTags => "suggest_tags", RestoreIndex => "restore_index", LocalImport => "local_import",
    }
}

text_enum! {
    /// 已持久化的任务状态。
    JobState { Queued => "queued", Running => "running", Done => "done", Failed => "failed", Cancelled => "cancelled" }
}

/// 任务使用的资源池。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobResource {
    Cpu,
    Db,
    Io(VolumeId),
}

impl JobResource {
    fn key(self) -> String {
        match self {
            Self::Cpu => "cpu".to_owned(),
            Self::Db => "db".to_owned(),
            Self::Io(id) => format!("io:{}", id.0),
        }
    }

    fn from_row(row: &Row<'_>, index: usize) -> rusqlite::Result<Self> {
        let resource: String = row.get(index)?;
        match resource.as_str() {
            "cpu" => Ok(Self::Cpu),
            "db" => Ok(Self::Db),
            key => key
                .strip_prefix("io:")
                .and_then(|id| id.parse().ok())
                .map(|id| Self::Io(VolumeId(id)))
                .ok_or_else(|| {
                    rusqlite::Error::InvalidColumnType(index, "resource".into(), Type::Text)
                }),
        }
    }
}

/// 任务指向的实体。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobTarget {
    Edition(EditionId),
    Root(RootId),
    Work(WorkId),
}

impl JobTarget {
    fn columns(self) -> (&'static str, i64) {
        match self {
            Self::Edition(id) => ("edition", id.0),
            Self::Root(id) => ("root", id.0),
            Self::Work(id) => ("work", id.0),
        }
    }

    fn from_row(row: &Row<'_>) -> rusqlite::Result<Option<Self>> {
        let kind: Option<String> = row.get(5)?;
        let id: Option<i64> = row.get(6)?;
        match (kind.as_deref(), id) {
            (None, None) => Ok(None),
            (Some("edition"), Some(id)) => Ok(Some(Self::Edition(EditionId(id)))),
            (Some("root"), Some(id)) => Ok(Some(Self::Root(RootId(id)))),
            (Some("work"), Some(id)) => Ok(Some(Self::Work(WorkId(id)))),
            _ => Err(rusqlite::Error::InvalidColumnType(
                5,
                "target_kind".into(),
                Type::Text,
            )),
        }
    }
}

/// 新任务入队的参数。
#[derive(Clone, Debug, PartialEq)]
pub struct NewJob {
    pub kind: JobKind,
    pub priority: u8,
    pub resource: JobResource,
    pub target: Option<JobTarget>,
    pub dedupe_key: Option<String>,
    pub payload: Option<Value>,
    pub max_attempts: i64,
    pub not_before: Option<i64>,
}

/// 持久任务的参数、状态与执行记录。
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub id: JobId,
    pub task: NewJob,
    pub state: JobState,
    pub checkpoint: Option<Value>,
    pub attempts: i64,
    pub last_error: Option<ErrorCode>,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

macro_rules! job_columns {
    ($before:literal, $after:literal $(,)?) => {
        concat!(
            $before,
            "id,kind,priority,state,resource,target_kind,target_id,dedupe_key,payload,checkpoint,
             attempts,max_attempts,not_before,last_error,created_at,updated_at,started_at,finished_at",
            $after
        )
    };
}

fn read_json(row: &Row<'_>, column: usize) -> rusqlite::Result<Option<Value>> {
    row.get::<_, Option<String>>(column)?
        .map(|raw| {
            serde_json::from_str(&raw).map_err(|err| {
                rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err))
            })
        })
        .transpose()
}

fn as_job(r: &Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        task: NewJob {
            kind: r.get(1)?,
            priority: r.get(2)?,
            resource: JobResource::from_row(r, 4)?,
            target: JobTarget::from_row(r)?,
            dedupe_key: r.get(7)?,
            payload: read_json(r, 8)?,
            max_attempts: r.get(11)?,
            not_before: r.get(12)?,
        },
        state: r.get(3)?,
        checkpoint: read_json(r, 9)?,
        attempts: r.get(10)?,
        last_error: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
        started_at: r.get(16)?,
        finished_at: r.get(17)?,
    })
}

fn check_priority(priority: u8) -> Result<(), DbError> {
    if !(1..=3).contains(&priority) {
        return Err(DbError::InvalidArgument("持久任务优先级须为 1 至 3"));
    }
    Ok(())
}

/// 在写事务中入队。遇到同键的活跃任务时保留内容，只在优先级提升时更新。
pub fn enqueue(tx: &Transaction<'_>, job: &NewJob, now: i64) -> Result<JobId, DbError> {
    check_priority(job.priority)?;
    if job.max_attempts < 1 {
        return Err(DbError::InvalidArgument("最大尝试次数至少为 1"));
    }
    if matches!(job.kind, JobKind::ScanFull | JobKind::ScanIncremental) {
        if let Some(JobTarget::Root(root)) = job.target {
            let existing = tx
                .query_row(
                    "SELECT id FROM jobs WHERE kind='scan_full' AND state='queued'
                 AND target_kind='root' AND target_id=?1 ORDER BY id LIMIT 1",
                    [root],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(id) = existing {
                return Ok(id);
            }
        }
    }
    let target = job.target.map(JobTarget::columns);
    Ok(tx.query_row(
        "INSERT INTO jobs(kind,priority,state,resource,target_kind,target_id,dedupe_key,payload,
            max_attempts,not_before,created_at,updated_at)
         VALUES (?1,?2,'queued',?3,?4,?5,?6,?7,?8,?9,?10,?10)
         ON CONFLICT(dedupe_key) WHERE state IN ('queued','running') DO UPDATE SET
            priority=min(jobs.priority,excluded.priority),
            updated_at=CASE WHEN excluded.priority<jobs.priority THEN excluded.updated_at ELSE jobs.updated_at END
         RETURNING id",
        params![job.kind, job.priority, job.resource.key(), target.map(|t| t.0), target.map(|t| t.1),
            job.dedupe_key, job.payload.as_ref().map(Value::to_string), job.max_attempts, job.not_before, now],
        |r| r.get(0),
    )?)
}

/// 在读连接上按 ID 读取持久任务。
pub fn get(conn: &Connection, id: JobId) -> Result<Option<Job>, DbError> {
    Ok(conn
        .query_row(
            job_columns!("SELECT ", " FROM jobs WHERE id=?1"),
            [id],
            as_job,
        )
        .optional()?)
}

/// 在写事务中原子领取当前可执行、优先级最高的任务。领取不增加尝试次数。
pub fn take_next(
    tx: &Transaction<'_>,
    resources: &[JobResource],
    now: i64,
) -> Result<Option<Job>, DbError> {
    if resources.is_empty() {
        return Ok(None);
    }
    let resources = serde_json::json!(resources
        .iter()
        .map(|resource| resource.key())
        .collect::<Vec<_>>());
    Ok(tx.query_row(job_columns!(
        "UPDATE jobs SET state='running',started_at=?2,updated_at=?2
         WHERE id=(SELECT id FROM jobs WHERE state='queued' AND (not_before IS NULL OR not_before<=?2)
             AND resource IN (SELECT value FROM json_each(?1)) ORDER BY priority,id LIMIT 1)
         RETURNING ", "",
    ), params![resources.to_string(), now], as_job).optional()?)
}

/// 在写事务中完成一条运行中的任务。
pub fn complete(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<bool, DbError> {
    // 执行期间登记的新变动要等当前批次提交后再领取。
    if tx
        .prepare_cached(
            "UPDATE jobs SET state='queued',payload=checkpoint,checkpoint=NULL,started_at=NULL,
         attempts=0,updated_at=?2,not_before=NULL,last_error=NULL
         WHERE id=?1 AND state='running' AND kind='suggest_tags' AND checkpoint IS NOT NULL",
        )?
        .execute(params![id, now])?
        != 0
    {
        return Ok(false);
    }
    Ok(tx.execute(
        "UPDATE jobs SET state='done',finished_at=?2,updated_at=?2,not_before=NULL,last_error=NULL
         WHERE id=?1 AND state='running'",
        params![id, now],
    )? != 0)
}

/// 全量重建合并到有效的全量任务。扫描范围优先合并到排队中的局部任务。
/// 只有运行中的局部任务可合并时，用检查点保存下一批范围。
pub fn enqueue_suggestions(
    tx: &Transaction<'_>,
    works: &[WorkId],
    now: i64,
) -> Result<JobId, DbError> {
    let ids: Vec<_> = works.iter().map(|id| id.0).collect();
    let payload = serde_json::json!(ids);
    let key = if works.is_empty() {
        let key = "suggest_tags:all";
        // 旧版本的局部任务可能占用全量去重键，全量任务也可能带有局部检查点。
        // 释放被取消或只含局部范围的任务的键，转存全量任务上的局部检查点。
        let followup = tx
            .prepare_cached(
                "UPDATE jobs SET dedupe_key=CASE
                   WHEN (state='running' AND last_error='cancelled')
                     OR (payload IS NOT '[]' AND checkpoint IS NOT '[]')
                   THEN NULL ELSE dedupe_key END
                 WHERE dedupe_key=?1 AND state IN ('queued','running')
                 RETURNING CASE WHEN payload='[]' AND checkpoint<>'[]' THEN id END",
            )?
            .query_row([key], |row| row.get::<_, Option<JobId>>(0))
            .optional()?
            .flatten();
        if let Some(id) = followup {
            enqueue_suggestion_followup(tx, id, now)?;
            tx.execute(
                "UPDATE jobs SET checkpoint=NULL,updated_at=?2 WHERE id=?1",
                params![id, now],
            )?;
        }
        Some(key)
    } else {
        None
    };
    let merged = tx
        .query_row(
            "WITH active AS (
           SELECT id, CASE state WHEN 'running' THEN checkpoint ELSE payload END AS scope
           FROM jobs WHERE state IN ('queued','running') AND (
             dedupe_key=?1 OR (?1 IS NULL AND kind='suggest_tags'
               AND payload<>'[]' AND checkpoint IS NOT '[]')
           )
           ORDER BY state='running',id LIMIT 1
         ), merged AS (
           SELECT id, CASE WHEN scope='[]' OR ?2='[]' THEN '[]' ELSE (
             SELECT json_group_array(value) FROM (
               SELECT value FROM json_each(scope) UNION SELECT value FROM json_each(?2)
             )
           ) END AS scope FROM active
         )
         UPDATE jobs SET payload=CASE state WHEN 'queued' THEN merged.scope ELSE payload END,
           checkpoint=CASE state WHEN 'running' THEN merged.scope ELSE checkpoint END
         FROM merged WHERE jobs.id=merged.id RETURNING jobs.id",
            params![key, payload.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = merged {
        return Ok(id);
    }
    enqueue(
        tx,
        &NewJob {
            kind: JobKind::SuggestTags,
            priority: 3,
            resource: JobResource::Cpu,
            target: None,
            dedupe_key: key.map(str::to_owned),
            payload: Some(payload),
            max_attempts: 3,
            not_before: None,
        },
        now,
    )
}

/// 在写事务中记录运行中任务失败，并按 2^attempts × 10 秒退避或终止任务。
/// 卷离线时走免计次的退回流程。
pub fn fail(
    tx: &Transaction<'_>,
    id: JobId,
    error: ErrorCode,
    now: i64,
) -> Result<Option<JobState>, DbError> {
    if matches!(error, ErrorCode::LibraryOffline | ErrorCode::RootMissing) {
        return Ok(return_unavailable(tx, id, now, error)?.then_some(JobState::Queued));
    }
    let counters: Option<(i64, i64, bool)> = tx
        .query_row(
            "SELECT attempts,max_attempts,kind='suggest_tags' AND checkpoint IS NOT NULL
             FROM jobs WHERE id=?1 AND state='running'",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((attempts, maximum, has_followup)) = counters else {
        return Ok(None);
    };
    let attempts = attempts.saturating_add(1);
    let (state, next, finished) = if attempts >= maximum {
        (JobState::Failed, None, Some(now))
    } else {
        let multiplier = 1_i64 << attempts.clamp(0, 62);
        let retry_at = now.saturating_add(multiplier.saturating_mul(10_000));
        (JobState::Queued, Some(retry_at), None)
    };
    tx.execute(
        "UPDATE jobs SET state=?2,attempts=?3,not_before=?4,finished_at=?5,last_error=?6,
         updated_at=?7,started_at=CASE WHEN ?2='queued' THEN NULL ELSE started_at END WHERE id=?1",
        params![id, state, attempts, next, finished, error, now],
    )?;
    if state == JobState::Failed && has_followup {
        // 失败的范围保留在历史中；独立登记的后续扫描变动仍需处理。
        enqueue_suggestion_followup(tx, id, now)?;
    }
    Ok(Some(state))
}

/// 在写事务中将离线卷的运行任务退回队列，保留次数和检查点。
pub fn return_offline(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<bool, DbError> {
    return_unavailable(tx, id, now, ErrorCode::LibraryOffline)
}

pub(crate) fn return_unavailable(
    tx: &Transaction<'_>,
    id: JobId,
    now: i64,
    code: ErrorCode,
) -> Result<bool, DbError> {
    Ok(tx.execute(
        "UPDATE jobs SET state='queued',not_before=NULL,started_at=NULL,updated_at=?2,last_error=?3
         WHERE id=?1 AND state='running'",
        params![id, now, code],
    )? != 0)
}

pub(crate) fn return_busy(
    tx: &Transaction<'_>,
    id: JobId,
    now: i64,
    until: i64,
) -> Result<(), DbError> {
    // 忙退时合回局部任务追加的范围，全量任务保留旧版本遗留的局部检查点。
    tx.prepare_cached(
        "UPDATE jobs SET state='queued',started_at=NULL,updated_at=?2,not_before=?3,
         payload=CASE WHEN kind='suggest_tags' AND checkpoint IS NOT NULL THEN
           CASE WHEN payload='[]' OR checkpoint='[]' THEN '[]' ELSE (
             SELECT json_group_array(value) FROM (
               SELECT value FROM json_each(payload) UNION SELECT value FROM json_each(checkpoint)
             )
           ) END ELSE payload END,
         checkpoint=CASE WHEN kind='suggest_tags' AND (payload IS NOT '[]' OR checkpoint='[]')
                    THEN NULL ELSE checkpoint END
         WHERE id=?1 AND state='running'",
    )?
    .execute(params![id, now, until])?;
    Ok(())
}

/// 在写事务中调整同一去重键的活跃任务优先级。
pub fn set_priority(
    tx: &Transaction<'_>,
    key: &str,
    priority: u8,
    now: i64,
) -> Result<bool, DbError> {
    check_priority(priority)?;
    Ok(tx.execute(
        "UPDATE jobs SET priority=?2,updated_at=?3
         WHERE dedupe_key=?1 AND state IN ('queued','running') AND priority<>?2",
        params![key, priority, now],
    )? != 0)
}

/// 在写事务中保存或清除运行中任务的 JSON 检查点。
pub fn set_checkpoint(
    tx: &Transaction<'_>,
    id: JobId,
    checkpoint: Option<&Value>,
    now: i64,
) -> Result<bool, DbError> {
    Ok(tx.execute(
        "UPDATE jobs SET checkpoint=?2,updated_at=?3 WHERE id=?1 AND state='running'",
        params![id, checkpoint.map(Value::to_string), now],
    )? != 0)
}

/// 在程序启动的写事务中把上次未结束的任务退回队列，保留次数与检查点。
pub fn requeue_running(tx: &Transaction<'_>, now: i64) -> Result<usize, DbError> {
    Ok(tx.execute(
        "UPDATE jobs SET state='queued',started_at=NULL,updated_at=?1 WHERE state='running'",
        [now],
    )?)
}

const DAY_MS: i64 = 86_400_000;

/// 在写事务中清理超过保留期的终态任务。
pub fn prune(tx: &Transaction<'_>, now: i64) -> Result<usize, DbError> {
    Ok(tx.execute(
        "DELETE FROM jobs
         WHERE (state IN ('done','cancelled') AND coalesce(finished_at,updated_at)<?1)
         OR (state='failed' AND coalesce(finished_at,updated_at)<?2)",
        params![
            now.saturating_sub(7 * DAY_MS),
            now.saturating_sub(30 * DAY_MS)
        ],
    )?)
}

text_enum! {
    /// 摘要中合并后的任务阶段，声明顺序与 IPC 一致。
    JobPhase {
        Scan => "scan", Cover => "cover", Fingerprint => "fingerprint", Verify => "verify",
        FolderRules => "folder_rules", ThumbsGc => "thumbs_gc", RestoreIndex => "restore_index", AdCheck => "ad_check",
    }
}

impl JobPhase {
    pub(crate) const ALL: [Self; 8] = [
        Self::Scan,
        Self::Cover,
        Self::Fingerprint,
        Self::Verify,
        Self::FolderRules,
        Self::ThumbsGc,
        Self::RestoreIndex,
        Self::AdCheck,
    ];
}

/// 阶段当前队列和本批结果。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PhaseProgress {
    pub phase: JobPhase,
    pub queued: i64,
    pub running: i64,
    pub done: i64,
    pub failed: i64,
}

impl PhaseProgress {
    pub(crate) fn busy(self) -> bool {
        self.queued + self.running > 0
    }
}

pub(crate) struct PhaseStats {
    pub(crate) progress: PhaseProgress,
    pub(crate) first_job_at: Option<i64>,
    pub(crate) last_finish_at: Option<i64>,
}

impl PhaseStats {
    pub(crate) fn elapsed(&self) -> Option<f64> {
        let start = self.first_job_at?;
        let finish = self.last_finish_at?;
        Some(finish.saturating_sub(start).max(0) as f64 / 1000.0)
    }
}

/// 队列统计，暂停状态由调度器提供。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct JobsSummary {
    pub queued: [i64; 4],
    pub running: i64,
    pub failed: i64,
    pub paused: bool,
    pub phases: Vec<PhaseProgress>,
}

/// 在读连接上统计当前队列。未启动调度器时没有本批结束记录。
pub fn summary(conn: &Connection, paused: bool) -> Result<JobsSummary, DbError> {
    phase_snapshot(conn, paused, &[i64::MAX; JobPhase::ALL.len()]).map(|(summary, _)| summary)
}

pub(crate) fn phase_snapshot(
    conn: &Connection,
    paused: bool,
    last_idle: &[i64; JobPhase::ALL.len()],
) -> Result<(JobsSummary, [PhaseStats; JobPhase::ALL.len()]), DbError> {
    let mut stmt = conn.prepare_cached(
        "WITH phase_jobs AS (
            SELECT state, priority, created_at, finished_at,
                   CASE kind
                       WHEN 'scan_full' THEN 'scan' WHEN 'scan_incremental' THEN 'scan'
                       WHEN 'apply_folder_rules' THEN 'folder_rules'
                       WHEN 'cover' THEN kind WHEN 'fingerprint' THEN kind
                       WHEN 'ad_check' THEN kind WHEN 'verify' THEN kind WHEN 'thumbs_gc' THEN kind
                       WHEN 'restore_index' THEN CASE
                           WHEN (CASE WHEN json_valid(payload) THEN json_type(payload,'$.restore') END) IS 'false'
                           THEN 'scan' ELSE 'restore_index' END
                   END AS phase
            FROM jobs WHERE state IN ('queued','running','failed')
                OR (state='done' AND finished_at>min(?1,?2,?3,?4,?5,?6,?7,?8))
         ), phase_batches AS (
            SELECT *, CASE phase
                       WHEN 'cover' THEN ?2 WHEN 'fingerprint' THEN ?3 WHEN 'verify' THEN ?4
                       WHEN 'folder_rules' THEN ?5 WHEN 'thumbs_gc' THEN ?6
                       WHEN 'restore_index' THEN ?7 WHEN 'ad_check' THEN ?8 ELSE ?1
                   END AS last_idle
            FROM phase_jobs
         )
         SELECT phase,
                count(*) FILTER(WHERE state='queued' AND priority=0),
                count(*) FILTER(WHERE state='queued' AND priority=1),
                count(*) FILTER(WHERE state='queued' AND priority=2),
                count(*) FILTER(WHERE state='queued' AND priority=3),
                count(*) FILTER(WHERE state='running'),
                count(*) FILTER(WHERE state='failed'),
                count(*) FILTER(WHERE state='done' AND finished_at>last_idle),
                count(*) FILTER(WHERE state='failed' AND finished_at>last_idle),
                min(max(created_at,last_idle)) FILTER(WHERE state IN ('queued','running') OR finished_at>last_idle),
                max(finished_at) FILTER(WHERE state IN ('done','failed') AND finished_at>last_idle)
         FROM phase_batches GROUP BY phase",
    )?;
    let mut rows = stmt.query(*last_idle)?;
    let mut summary = JobsSummary {
        queued: [0; 4],
        running: 0,
        failed: 0,
        paused,
        phases: Vec::new(),
    };
    let mut phases = JobPhase::ALL.map(|phase| PhaseStats {
        progress: PhaseProgress {
            phase,
            queued: 0,
            running: 0,
            done: 0,
            failed: 0,
        },
        first_job_at: None,
        last_finish_at: None,
    });
    while let Some(row) = rows.next()? {
        let mut queued = 0;
        for (index, total) in summary.queued.iter_mut().enumerate() {
            let count = row.get::<_, i64>(index + 1)?;
            *total += count;
            queued += count;
        }
        let running = row.get::<_, i64>(5)?;
        summary.running += running;
        summary.failed += row.get::<_, i64>(6)?;

        // 类型已废弃或损坏的行仍计入原有全局计数。
        let Some(phase) = row.get::<_, Option<JobPhase>>(0)? else {
            continue;
        };
        let stats = &mut phases[phase as usize];
        stats.progress.queued = queued;
        stats.progress.running = running;
        stats.progress.done = row.get(7)?;
        stats.progress.failed = row.get(8)?;
        stats.first_job_at = row.get(9)?;
        stats.last_finish_at = row.get(10)?;
    }
    summary.phases.extend(
        phases
            .iter()
            .map(|stats| stats.progress)
            .filter(|phase| phase.busy()),
    );
    Ok((summary, phases))
}

/// 枚举持久队列实际用到的资源，包括尚未登记入卷表的任务。
pub fn queued_resources(conn: &Connection) -> Result<Vec<JobResource>, DbError> {
    let mut stmt = conn.prepare("SELECT DISTINCT resource FROM jobs WHERE state='queued'")?;
    let rows = stmt.query_map([], |row| JobResource::from_row(row, 0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在同一事务中按各资源空位领取，批量提交、按优先级和 ID 交付。
pub fn take_available(
    tx: &Transaction<'_>,
    slots: &[(JobResource, usize)],
    max_priority: u8,
    now: i64,
) -> Result<Vec<Job>, DbError> {
    let mut select = tx.prepare_cached(
        "SELECT id FROM jobs WHERE state='queued' AND priority BETWEEN 1 AND ?1
        AND resource=?2 AND (not_before IS NULL OR not_before<=?3) ORDER BY priority,id LIMIT ?4",
    )?;
    let mut ids = Vec::new();
    for (resource, limit) in slots {
        let limit = i64::try_from(*limit).unwrap_or(i64::MAX);
        let rows = select.query_map(params![max_priority, resource.key(), now, limit], |r| {
            r.get::<_, i64>(0)
        })?;
        for row in rows {
            ids.push(row?);
        }
    }
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut update = tx.prepare_cached(job_columns!(
        "UPDATE jobs SET state='running', started_at=?1, updated_at=?1
        WHERE id IN (SELECT value FROM json_each(?2)) RETURNING ",
        ""
    ))?;
    let rows = update.query_map(params![now, serde_json::json!(ids).to_string()], as_job)?;
    let mut jobs = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    jobs.sort_unstable_by_key(|j| (j.task.priority, j.id));
    Ok(jobs)
}

/// 查询可用资源中最早的延迟领取时间。调用方在同一快照内已经检查过就绪行。
pub fn next_due(
    conn: &Connection,
    resources: &[JobResource],
    max_priority: u8,
    now: i64,
    include_covers: bool,
) -> Result<Option<i64>, DbError> {
    let keys: Vec<_> = resources.iter().map(|r| r.key()).collect();
    Ok(conn.query_row(
        "SELECT min(not_before) FROM jobs WHERE state='queued' AND priority BETWEEN 1 AND ?1
        AND not_before>?2 AND resource IN (SELECT value FROM json_each(?3))
        AND (?4 OR kind<>'cover')",
        params![
            max_priority,
            now,
            serde_json::json!(keys).to_string(),
            include_covers
        ],
        |r| r.get(0),
    )?)
}

/// 按去重键查找活跃任务。
pub fn active_id(conn: &Connection, key: &str) -> Result<Option<JobId>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id FROM jobs WHERE dedupe_key=?1 AND state IN ('queued','running')",
            [key],
            |r| r.get(0),
        )
        .optional()?)
}

/// 明确取消排队中或运行中的任务。
pub fn cancel_active(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<bool, DbError> {
    let cancelled = tx
        .query_row(
            "UPDATE jobs SET state='cancelled',finished_at=?2,updated_at=?2
             WHERE id=?1 AND state IN ('queued','running')
             RETURNING kind='suggest_tags' AND checkpoint IS NOT NULL
                       AND (last_error IS 'cancelled' OR (payload IS '[]' AND checkpoint<>'[]')),
                       kind='suggest_tags' AND payload IS '[]' AND started_at IS NULL",
            params![id, now],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()?;
    let Some((followup, queued_rebuild)) = cancelled else {
        return Ok(false);
    };
    if queued_rebuild {
        // 排队中的全量任务不会先经过 request_cancel。
        crate::suggestions::record_cancelled_rebuild(tx)?;
    }
    if followup {
        enqueue_suggestion_followup(tx, id, now)?;
    }
    Ok(true)
}

fn enqueue_suggestion_followup(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO jobs(kind,priority,state,resource,dedupe_key,payload,max_attempts,created_at,updated_at)
         SELECT kind,priority,'queued',resource,CASE WHEN checkpoint='[]' THEN dedupe_key END,
           checkpoint,max_attempts,?2,?2
         FROM jobs WHERE id=?1",
        params![id, now],
    )?;
    Ok(())
}

/// 在一个事务里把当前可见的封面提级，把已离开视口的优先级 1 封面降回 2。
pub fn set_visible(
    tx: &Transaction<'_>,
    kind: &str,
    ids: &[i64],
    leaving: &[i64],
    now: i64,
) -> Result<(), DbError> {
    tx.execute(
        "WITH visible AS (SELECT value FROM json_each(?2)),
              leaving AS (SELECT value FROM json_each(?3))
        UPDATE jobs SET priority=CASE WHEN target_id IN visible THEN 1 WHEN kind='cover' THEN 2 ELSE 3 END,updated_at=?4
        WHERE state IN ('queued','running') AND kind=?1 AND priority>=1 AND
        ((priority<>1 AND target_id IN visible) OR (priority=1 AND target_id IN leaving))",
        params![
            kind,
            serde_json::json!(ids).to_string(),
            serde_json::json!(leaving).to_string(),
            now
        ],
    )?;
    Ok(())
}

/// 对仍在线但暂时不能继续的任务设置下一次尝试时间，保留失败次数。
pub fn defer_requeue(tx: &Transaction<'_>, id: JobId, until: i64) -> Result<(), DbError> {
    tx.execute(
        "UPDATE jobs SET not_before=?2 WHERE id=?1 AND state='queued'",
        params![id, until],
    )?;
    Ok(())
}

/// 卷状态变更时提前解除免计次退回的短暂等待，保留真正失败的退避时间。
pub fn wake_requeued(tx: &Transaction<'_>) -> Result<(), DbError> {
    tx.execute(
        "UPDATE jobs SET not_before=NULL WHERE state='queued'
        AND last_error IN ('library_offline','root_missing') AND not_before IS NOT NULL",
        [],
    )?;
    Ok(())
}

/// 记下用户对运行中任务的取消请求，使关闭与重启之间也能区分取消和中断。
pub fn request_cancel(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<(), DbError> {
    // 首次取消局部任务丢弃旧范围。全量任务保留旧版本遗留的局部检查点。
    let rebuild = tx
        .query_row(
            "UPDATE jobs SET last_error='cancelled',not_before=NULL,updated_at=?2,
                checkpoint=CASE WHEN kind='suggest_tags' AND (payload IS NOT '[]' OR checkpoint='[]')
                           THEN NULL ELSE checkpoint END
             WHERE id=?1 AND state='running' AND (kind<>'suggest_tags' OR last_error IS NOT 'cancelled')
             RETURNING kind='suggest_tags' AND payload IS '[]'",
            params![id, now],
            |row| row.get::<_, bool>(0),
        )
        .optional()?;
    if rebuild == Some(true) {
        crate::suggestions::record_cancelled_rebuild(tx)?;
    }
    Ok(())
}

/// 在启动恢复前落实上一次已经确认给用户的取消请求。
pub fn recover_cancellations(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    let mut stmt = tx.prepare(
        "SELECT id FROM jobs WHERE kind='suggest_tags' AND state='running'
         AND last_error='cancelled' AND not_before IS NULL",
    )?;
    let suggestions = stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<JobId>>>()?;
    for id in suggestions {
        cancel_active(tx, id, now)?;
    }
    tx.execute(
        "UPDATE jobs SET state='cancelled',finished_at=?1,updated_at=?1
        WHERE state='running' AND last_error='cancelled' AND not_before IS NULL",
        [now],
    )?;
    Ok(())
}

/// 重启后重置视口优先级，并把旧队列升级到当前的封面和指纹优先级。
/// 调用前先恢复 running 行。
pub fn reset_priorities(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    tx.execute(
        "UPDATE jobs SET priority=CASE kind WHEN 'cover' THEN 2 ELSE 3 END,updated_at=?1
         WHERE state='queued' AND ((kind='cover' AND priority IN (1,3))
             OR (kind='fingerprint' AND priority=2))",
        [now],
    )?;
    Ok(())
}

fn fail_invalid(tx: &Transaction<'_>, id: JobId, now: i64) -> Result<(), DbError> {
    tx.execute(
        "UPDATE jobs SET state='failed',last_error='internal',finished_at=?2,updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(())
}

/// 发现资源池，将无法路由到任何池的排队行隔离并返回其 ID。
pub fn discover_resources(
    tx: &Transaction<'_>,
    now: i64,
) -> Result<(Vec<JobResource>, Vec<JobId>), DbError> {
    let mut stmt = tx.prepare(
        "SELECT resource,min(id) FROM jobs WHERE state='queued' AND priority>0 GROUP BY resource",
    )?;
    let mut rows = stmt.query([])?;
    let mut resources = Vec::new();
    let mut invalid = Vec::new();
    while let Some(row) = rows.next()? {
        let key = row.get_ref(0)?.as_str().ok();
        match JobResource::from_row(row, 0) {
            Ok(resource) if key == Some(resource.key().as_str()) => resources.push(resource),
            _ => invalid.push(row.get::<_, JobId>(1)?),
        }
    }
    let mut failed = Vec::new();
    for example in invalid {
        let mut stmt = tx.prepare_cached(
            "SELECT id FROM jobs WHERE state='queued' AND priority>0 AND resource=(SELECT resource FROM jobs WHERE id=?1)",
        )?;
        let ids = stmt
            .query_map([example], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in ids {
            fail_invalid(tx, id, now)?;
            failed.push(id);
        }
    }
    Ok((resources, failed))
}

pub(crate) struct ClaimSlots {
    pub resource: JobResource,
    pub free: usize,
    pub background_ads: usize,
}

/// 按各资源空位原子领取。逐行解码 RETURNING 的结果，使坏行单独进入失败终态。
pub(crate) fn claim_available(
    tx: &Transaction<'_>,
    slots: &[ClaimSlots],
    max_priority: u8,
    now: i64,
    mut cover_slots: usize,
) -> Result<(Vec<Job>, Vec<JobId>), DbError> {
    let mut claim = tx.prepare_cached(job_columns!(
        "WITH ordinary AS (
            SELECT id,priority FROM jobs WHERE state='queued' AND priority BETWEEN 1 AND ?1
            AND resource=?2 AND (not_before IS NULL OR not_before<=?3) AND kind<>'cover'
            AND NOT (kind='ad_check' AND priority=3)
            ORDER BY priority,id LIMIT ?4
         ), covers AS (
            SELECT id,priority FROM jobs WHERE state='queued' AND priority BETWEEN 1 AND ?1
            AND resource=?2 AND (not_before IS NULL OR not_before<=?3) AND kind='cover'
            ORDER BY priority,id LIMIT ?5
         ), background_ads AS (
            SELECT id,priority FROM jobs WHERE state='queued' AND priority=3 AND ?1>=3
            AND resource=?2 AND (not_before IS NULL OR not_before<=?3) AND kind='ad_check'
            ORDER BY id LIMIT ?6
         )
         UPDATE jobs SET state='running',started_at=?3,updated_at=?3 WHERE id IN (
            SELECT id FROM (
                SELECT * FROM ordinary UNION ALL SELECT * FROM covers
                UNION ALL SELECT * FROM background_ads
                ORDER BY priority,id LIMIT ?4
            )
         ) RETURNING ",
        ""
    ))?;
    let mut jobs = Vec::new();
    let mut failed = Vec::new();
    for slot in slots {
        let mut rows = claim.query(params![
            max_priority,
            slot.resource.key(),
            now,
            i64::try_from(slot.free).unwrap_or(i64::MAX),
            i64::try_from(cover_slots.min(slot.free)).unwrap_or(i64::MAX),
            i64::try_from(slot.background_ads).unwrap_or(i64::MAX),
        ])?;
        while let Some(row) = rows.next()? {
            match as_job(row) {
                Ok(job) => {
                    if job.task.kind == JobKind::Cover {
                        cover_slots -= 1;
                    }
                    jobs.push(job);
                }
                Err(_) => failed.push(row.get(0)?),
            }
        }
    }
    for &id in &failed {
        fail_invalid(tx, id, now)?;
    }
    jobs.sort_unstable_by_key(|j| (j.task.priority, j.id));
    Ok((jobs, failed))
}

/// 合并文件夹重算。如果前一轮已开始读取规则，则保留同一个任务 ID 再跑一轮。
pub fn enqueue_folder_rules(
    tx: &Transaction<'_>,
    root: RootId,
    now: i64,
) -> Result<JobId, DbError> {
    let id = enqueue(
        tx,
        &NewJob {
            kind: JobKind::ApplyFolderRules,
            priority: 2,
            resource: JobResource::Db,
            target: Some(JobTarget::Root(root)),
            dedupe_key: Some(format!("apply_folder_rules:{}", root.0)),
            payload: Some(serde_json::json!({ "rootId": root.0 })),
            max_attempts: 3,
            not_before: None,
        },
        now,
    )?;
    // db 资源只有一个执行槽；旧处理器退出后才能再次领取。
    tx.execute(
        "UPDATE jobs SET state='queued',not_before=NULL,started_at=NULL,attempts=0,
                         last_error=NULL,updated_at=?2 WHERE id=?1",
        params![id, now],
    )?;
    Ok(id)
}

/// 查询是否还有排队或执行中的文件夹重算。
pub fn folder_rules_active(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind='apply_folder_rules' AND state IN ('queued','running'))",
        [], |r| r.get(0),
    )?)
}
