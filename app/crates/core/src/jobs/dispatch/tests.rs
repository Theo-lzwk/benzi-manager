use super::*;
use std::{
    cell::RefCell,
    sync::{atomic::AtomicUsize, Mutex},
};

const LIMIT: Duration = Duration::from_secs(5);

#[test]
fn guarded_job_write_checks_cancellation_before_transaction_only() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO jobs(id,kind,priority,state,resource,created_at,updated_at)
             VALUES (1,'restore_index',2,'running','io:1',0,0),
                    (2,'restore_index',2,'running','io:1',0,0)",
        )?;
        repo::request_cancel(tx, JobId(1), 1)
    })
    .unwrap();
    let context = |id| JobContext {
        db: db.clone(),
        id: JobId(id),
        cancelled: Arc::new(AtomicBool::new(false)),
        stopping: Arc::new(AtomicBool::new(false)),
        cover_relabels: Arc::new(AtomicU64::new(0)),
    };

    let before = context(1);
    assert!(!before.is_cancelled());
    let result: Result<(), _> =
        before.write_unless_cancelled(|_| panic!("已持久化取消的任务不应开启事务"));
    assert_eq!(result.unwrap_err().code(), ErrorCode::Cancelled);

    let during = context(2);
    let cancelled = during.cancelled.clone();
    during
        .write_unless_cancelled(move |tx| {
            tx.execute("UPDATE jobs SET updated_at=2 WHERE id=2", [])?;
            cancelled.store(true, Ordering::Release);
            Ok(())
        })
        .unwrap();
    assert!(during.is_cancelled());
    assert_eq!(
        db.read(|c| repo::get(c, JobId(2)))
            .unwrap()
            .unwrap()
            .updated_at,
        2
    );
}

#[test]
fn jobs_batch_rollback_commits_healthy_neighbors() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO jobs(id,kind,priority,state,resource,created_at,updated_at)
             VALUES (1,'cover',2,'running','cpu',0,0),(2,'cover',2,'running','cpu',0,0),
                    (3,'cover',2,'running','cpu',0,0);
             CREATE TRIGGER fail_one BEFORE UPDATE OF state ON jobs WHEN new.id=2
             BEGIN SELECT RAISE(ABORT,'synthetic'); END",
        )?;
        Ok(())
    })
    .unwrap();
    let changes = (1..=3).map(|id| (JobId(id), Completion::Done)).collect();
    let results = write_completions(&db, &Arc::new(AtomicBool::new(false)), changes);
    assert_eq!(
        results,
        [
            (JobId(1), Completion::Done, Ok(Some(WaitResult::Done))),
            (JobId(2), Completion::Done, Err(ErrorCode::Database)),
            (JobId(3), Completion::Done, Ok(Some(WaitResult::Done))),
        ]
    );
    for (id, state) in [
        (1, JobState::Done),
        (2, JobState::Running),
        (3, JobState::Done),
    ] {
        assert_eq!(
            db.read(|c| repo::get(c, JobId(id))).unwrap().unwrap().state,
            state
        );
    }
}

#[test]
fn busy_rebuild_keeps_a_legacy_local_checkpoint_on_cancel() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        let id = repo::enqueue_suggestions(tx, &[], 1)?;
        assert_eq!(repo::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id, id);
        assert!(repo::set_checkpoint(tx, id, Some(&json!([2])), 2)?);
        assert_eq!(Completion::Busy.persist(tx, id, 3)?, None);
        assert!(repo::cancel_active(tx, id, 4)?);
        let local = repo::take_next(tx, &[JobResource::Cpu], 4)?.unwrap();
        assert_eq!(local.task.payload, Some(json!([2])));
        assert_eq!(local.task.dedupe_key, None);
        Ok(())
    })
    .unwrap();
}

#[test]
fn busy_suggestions_retry_all_work_without_overwriting_a_previous_failure() {
    use crate::db::repo::WorkId;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        let id = repo::enqueue_suggestions(tx, &[WorkId(1), WorkId(2)], 1)?;
        tx.execute(
            "UPDATE jobs SET attempts=1,last_error='internal' WHERE id=?1",
            [id],
        )?;
        assert_eq!(repo::take_next(tx, &[JobResource::Cpu], 1)?.unwrap().id, id);
        assert_eq!(
            repo::enqueue_suggestions(tx, &[WorkId(2), WorkId(3)], 2)?,
            id
        );
        assert_eq!(Completion::Busy.persist(tx, id, 3)?, None);
        let queued = repo::get(tx, id)?.unwrap();
        assert_eq!(queued.state, JobState::Queued);
        assert_eq!(queued.checkpoint, None);
        assert_eq!(queued.started_at, None);
        assert_eq!(queued.attempts, 1);
        assert_eq!(queued.last_error, Some(ErrorCode::Internal));
        assert_eq!(queued.task.not_before, Some(1003));
        assert!(repo::take_next(tx, &[JobResource::Cpu], 1002)?.is_none());
        let retry = repo::take_next(tx, &[JobResource::Cpu], 1003)?.unwrap();
        assert_eq!(retry.task.payload, Some(json!([1, 2, 3])));
        assert!(repo::complete(tx, id, 1004)?);
        Ok(())
    })
    .unwrap();
}

struct Volume(AtomicUsize);

impl VolumeState for Volume {
    fn is_online(&self, _: VolumeId) -> bool {
        true
    }
    fn generation(&self, _: VolumeId) -> u64 {
        0
    }
    fn io_limit(&self, _: VolumeId) -> usize {
        self.0.load(Ordering::Acquire)
    }
}

struct ExitNotice(mpsc::Sender<()>);

impl Drop for ExitNotice {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

struct Handler {
    started: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
    exited: mpsc::Sender<()>,
}

impl JobHandler for Handler {
    fn kind(&self) -> &'static str {
        "cover"
    }

    fn run(&self, _: &Job, _: &JobContext) -> Result<JobOutcome, JobError> {
        thread_local! { static EXIT: RefCell<Option<ExitNotice>> = const { RefCell::new(None) }; }
        EXIT.with_borrow_mut(|notice| {
            notice.get_or_insert_with(|| ExitNotice(self.exited.clone()));
        });
        self.started.send(()).unwrap();
        self.release.lock().unwrap().recv_timeout(LIMIT).unwrap();
        Ok(JobOutcome::Done)
    }
}

#[test]
fn jobs_idle_workers_exit_after_volume_limit_drops() {
    let dir = tempfile::tempdir().unwrap();
    let volume = Arc::new(Volume(AtomicUsize::new(5)));
    let (started, ready) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let (exited, exits) = mpsc::channel();
    let scheduler = Scheduler::start(
        LibraryDb::open(dir.path()).unwrap(),
        vec![Arc::new(Handler {
            started,
            release: Mutex::new(gate),
            exited,
        })],
        volume.clone(),
        SchedulerConfig {
            cpu_limit: 1,
            cover_limit: 5,
        },
        Box::new(|_| {}),
    )
    .unwrap();
    let idle = Duration::from_millis(120);
    scheduler
        .call(move |a| {
            a.idle_timeout = idle;
            Ok(())
        })
        .unwrap();
    let spec = JobSpec {
        kind: JobKind::Cover,
        priority: 2,
        resource: JobResource::Io(VolumeId(1)),
        target: None,
        dedupe_key: None,
        payload: None,
        max_attempts: 1,
        not_before: None,
    };
    let mut jobs = vec![spec.clone(); 5];
    // 保留该卷的排队行，确保即使五个处理器同时完成，资源发现仍包括这个卷。
    jobs.push(JobSpec {
        not_before: Some(now_ms() + 60_000),
        ..spec
    });
    scheduler.enqueue_many(jobs).unwrap();
    for _ in 0..5 {
        ready.recv_timeout(LIMIT).unwrap();
    }
    volume.0.store(1, Ordering::Release);
    scheduler.wake();
    let start = Instant::now();
    for _ in 0..5 {
        release.send(()).unwrap();
    }
    // 不轮询调度器；超时唤醒本身必须能令两个真实线程退出。
    for _ in 0..2 {
        exits.recv_timeout(LIMIT).unwrap();
        assert!(start.elapsed() >= idle);
    }
    assert_eq!(scheduler.call(|a| Ok(a.workers.0.len())).unwrap(), 3);
    scheduler.shutdown(LIMIT).unwrap();
}
