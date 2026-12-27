//! 扫描提交后，独立持久作业逐项运行。作业 ID 是暂停、继续及重试的栅栏。
use super::*;
use crate::jobs::{Job, JobContext, JobError, JobId, JobOutcome};
use local_metadata::Inspection;
use std::sync::Arc;

#[derive(Clone)]
struct Run {
    batch: i64,
    job: JobId,
    options: Options,
    root: Option<i64>,
    scan: bool,
    selection: Arc<Selection>,
    history: Arc<local_metadata::mapping::HistoryIndex>,
}
impl Run {
    fn begin(tx: &Transaction<'_>, id: i64, job: JobId, uid: &str) -> Result<Option<Self>> {
        let options = options(tx)?;
        options.checked(uid)?;
        if !options.enabled {
            return Ok(None);
        }
        let Some((root, scan, total, scope)) = tx
            .query_row(
                "UPDATE local_batches SET state='running' WHERE id=?1 AND job_id=?2 AND uid=?3 AND revision=?4
 AND state IN ('queued','running') RETURNING root_id,scope='scan',total,json_extract(rules,'$.selection')",
                params![id, job, uid, options.revision],
                |r| Ok((r.get(0)?, r.get::<_, bool>(1)?, r.get::<_, i64>(2)?,r.get::<_,Option<String>>(3)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let selection: Selection = match scope {
            Some(raw) => decode(&raw)?,
            None => Selection {
                library_uid: uid.into(),
                root_id: root,
                recursive: true,
                ..Selection::default()
            },
        };
        if selection.library_uid != uid || selection.root_id != root {
            return Err(STALE);
        }
        if scan && total == 0 {
            // 不把启用前的整库混入「新入库」；已显式检查的范围允许重新核验仅改旁文件的版本。
            tx.execute(
                "INSERT OR IGNORE INTO local_items(batch,work)
 SELECT ?1,e.work_id FROM editions e WHERE e.root_id=?2 AND e.status='ok'
   AND EXISTS(SELECT 1 FROM local_scopes s WHERE s.batch=?1 AND
   (s.dir='' OR e.rel_path=s.dir OR substr(e.rel_path,1,length(s.dir)+1)=s.dir||'/')) AND (
 e.id>(SELECT watermark FROM local_options) OR EXISTS(
 SELECT 1 FROM local_items i JOIN local_batches b ON i.batch=b.id
 WHERE i.work=e.work_id AND i.batch<?1 AND (b.root_id IS NULL OR b.root_id=?2) AND i.state IN ('done','failed')))
 GROUP BY e.work_id",
                params![id, root],
            )?;
            finalize_scope(tx, id)?;
            tx.execute("DELETE FROM local_scopes WHERE batch=?1", [id])?;
        }
        Ok(Some(Self {
            batch: id,
            job,
            options,
            root,
            scan,
            selection: Arc::new(selection),
            history: Arc::new(local_metadata::mapping::HistoryIndex::load(tx)?),
        }))
    }
    fn active(&self, c: &Connection) -> Result<bool> {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM local_batches b JOIN local_options o ON o.uid=b.uid AND o.revision=b.revision
 WHERE b.id=?1 AND b.job_id=?2 AND b.uid=?3 AND b.state='running' AND o.enabled=1)",
            params![self.batch, self.job, self.options.uid],
            |r| r.get(0),
        )?)
    }
    fn next(&self, c: &Connection) -> Result<Option<(i64, Option<String>)>> {
        if !self.active(c)? {
            return Ok(None);
        }
        Ok(c.query_row("SELECT work,stamp FROM local_items WHERE batch=?1 AND state='queued' ORDER BY work LIMIT 1", [self.batch], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }
    fn finish(&self, tx: &Transaction<'_>) -> Result<()> {
        if self.active(tx)? {
            // 没有获授权作品时只保留最近一次空检查，防止监控事件持续堆积空批次。
            if self.scan {
                tx.execute(
                    "DELETE FROM local_batches WHERE scope='scan' AND root_id=?1
                    AND state='completed' AND total=0 AND id<?2",
                    params![self.root, self.batch],
                )?;
            }
            if self.scan
                && tx.execute(
                    "DELETE FROM local_batches WHERE id=?1 AND total>0
                 AND NOT EXISTS (SELECT 1 FROM local_items WHERE batch=?1 AND (state<>'done' OR reason<>'unchanged'))",
                    [self.batch],
                )? > 0
            {
                return Ok(());
            }
            tx.execute(
                "UPDATE local_batches SET state=CASE WHEN EXISTS(SELECT 1 FROM local_items WHERE batch=?1 AND state='failed') THEN 'partial' ELSE 'completed' END
 WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM local_items WHERE batch=?1 AND state='queued')",
                [self.batch],
            )?;
        }
        Ok(())
    }
    fn note(
        &self,
        tx: &Transaction<'_>,
        work: i64,
        counts: Counts,
        stamp: Option<&str>,
        reason: &str,
    ) -> Result<bool> {
        if !self.active(tx)? {
            return Ok(false);
        }
        // 失败作品也可能已有有效版本写入。重试只替换本次统计，保留历次实际新增。
        let mut persisted = counts.clone();
        let previous: Option<String> = tx.query_row(
            "SELECT counts FROM local_items WHERE batch=?1 AND work=?2",
            params![self.batch, work],
            |r| r.get(0),
        )?;
        if let Some(raw) = previous {
            persisted.add(&decode(&raw)?);
        }
        let changed = tx.execute(
            "UPDATE local_items SET state=?3,stamp=coalesce(?4,stamp),counts=?5,reason=?6,attempts=attempts+1
 WHERE batch=?1 AND work=?2 AND state='queued'",
            params![
                self.batch,
                work,
                if counts.failed > 0 { "failed" } else { "done" },
                stamp,
                encode(&persisted)?,
                reason
            ],
        )?;
        if changed != 1 {
            return Err(STALE);
        }
        let mut sum: Counts = decode(&tx.query_row(
            "SELECT counts FROM local_batches WHERE id=?1",
            [self.batch],
            |r| r.get::<_, String>(0),
        )?)?;
        sum.add(&counts);
        tx.execute(
            "UPDATE local_batches SET counts=?2 WHERE id=?1",
            params![self.batch, encode(&sum)?],
        )?;
        Ok(counts.added + counts.pending > 0)
    }
    fn inspect(
        &self,
        c: &Connection,
        work: i64,
        expected: Option<&str>,
    ) -> Result<(Inspection, String, bool)> {
        if !self.selection.work_ids.is_empty() && !self.selection.work_ids.contains(&work) {
            return Err(STALE);
        }
        let read = || {
            local_metadata::inspect_selected(
                c,
                WorkId(work),
                &self.options.rules,
                self.root,
                |path| self.selection.contains(path),
                |serial| benzi_platform::find_mount_by_serial(serial).ok().flatten(),
            )
        };
        let mut input = read()?;
        for _ in 0..3 {
            let stamp = digest(&input)?;
            if expected.is_some_and(|x| x != stamp) {
                return Err(STALE);
            }
            let unchanged = self.scan
                && c.query_row(
                    "SELECT coalesce((SELECT i.stamp=?1 AND coalesce(json_array_length(b.rules,'$.selection.excludedRawTags'),0)=0 FROM local_items i JOIN local_batches b ON b.id=i.batch
 WHERE i.work=?2 AND i.batch<?3 AND i.state='done' AND b.revision=?4 ORDER BY i.batch DESC LIMIT 1),0)",
                    params![stamp, work, self.batch, self.options.revision],
                    |r| r.get::<_, bool>(0),
                )?;
            if unchanged {
                return Ok((input, stamp, true));
            }
            let fresh = read()?;
            if input == fresh {
                return Ok((input, stamp, false));
            }
            input = fresh;
        }
        Err(STALE)
    }
    fn publish(
        &self,
        tx: &Transaction<'_>,
        input: Inspection,
        stamp: &str,
        unchanged: bool,
        dict: &Dictionary,
    ) -> Result<bool> {
        if !self.active(tx)? {
            return Ok(false);
        }
        let work = input.work_id;
        if unchanged {
            return self.note(
                tx,
                work,
                Counts {
                    checked: 1,
                    skipped: 1,
                    ..Counts::default()
                },
                Some(stamp),
                "unchanged",
            );
        }
        // 文件 I/O 已完成，事务内再查归属、别名、手工关系、否决与偏好。
        let preview = self
            .selection
            .diff(tx, &input, &self.options, dict, &self.history)?;
        let counts = ledger::apply(tx, self.batch, &preview, self.scan, &self.options.rules)?;
        let reason = preview
            .editions
            .iter()
            .find(|e| e.status != "ok")
            .map_or("", |e| e.reason.as_str());
        self.note(tx, work, counts, Some(stamp), reason)
    }
}

/// 在现有后台队列执行本库作业。刷新只发送实际发生变化的作品编号。
pub fn run(
    db: &LibraryDb,
    job: &Job,
    ctx: &JobContext,
    dict: Arc<Dictionary>,
    changed: impl Fn(Vec<WorkId>),
) -> std::result::Result<JobOutcome, JobError> {
    let payload = job.task.payload.as_ref().ok_or(INVALID)?;
    let batch = payload["batch"].as_i64().ok_or(INVALID)?;
    let uid = payload["uid"].as_str().ok_or(INVALID)?.to_owned();
    let job_id = job.id;
    let Some(run) = ctx.write_unless_cancelled(move |tx| Run::begin(tx, batch, job_id, &uid))?
    else {
        return Ok(JobOutcome::Done);
    };
    let mut notifications = Vec::new();
    while let Some((work, expected)) = db.read(|c| run.next(c))? {
        if ctx.is_cancelled() {
            break;
        }
        let read = db.read(|c| run.inspect(c, work, expected.as_deref()));
        let attempt = match read {
            Ok((input, stamp, unchanged)) => {
                let (r, d) = (run.clone(), dict.clone());
                ctx.write_unless_cancelled(move |tx| r.publish(tx, input, &stamp, unchanged, &d))
            }
            Err(e) => Err(JobError::Database(e)),
        };
        match attempt {
            Ok(true) => notifications.push(WorkId(work)),
            Ok(false) => {}
            Err(JobError::Database(e)) => {
                // 上一事务已经完整回滚。单项错误不阻塞其余作品。
                let r = run.clone();
                ctx.write_unless_cancelled(move |tx| {
                    r.note(
                        tx,
                        work,
                        Counts {
                            checked: 1,
                            failed: 1,
                            ..Counts::default()
                        },
                        None,
                        e.code().as_str(),
                    )
                })?;
            }
            Err(e) => return Err(e),
        }
        if notifications.len() >= 32 {
            changed(std::mem::take(&mut notifications));
        }
    }
    if !notifications.is_empty() {
        changed(notifications)
    }
    ctx.write_unless_cancelled(move |tx| run.finish(tx))?;
    Ok(JobOutcome::Done)
}
