//! 合成任务、假卷监视器和独立的临时主库。
use benzi_core::{
    db::{
        repo::{
            jobs::{self, JobState},
            EditionId,
        },
        LibraryDb,
    },
    error::ErrorCode,
    jobs::*,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(10);
type Run = dyn Fn(&Job, &JobContext) -> Result<JobOutcome, JobError> + Send + Sync;
struct Handler(Box<Run>);
impl JobHandler for Handler {
    fn kind(&self) -> &'static str {
        "cover"
    }
    fn run(&self, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        self.0(job, ctx)
    }
}

#[derive(Default)]
struct Volumes(Mutex<HashMap<VolumeId, u64>>);
impl Volumes {
    fn set_online(&self, id: VolumeId, online: bool) {
        let mut volumes = self.0.lock().unwrap();
        let generation = volumes.entry(id).or_default();
        if generation.is_multiple_of(2) != online {
            *generation += 1;
        }
    }
}
impl VolumeState for Volumes {
    fn is_online(&self, id: VolumeId) -> bool {
        self.generation(id).is_multiple_of(2)
    }
    fn generation(&self, id: VolumeId) -> u64 {
        self.0.lock().unwrap().get(&id).copied().unwrap_or(0)
    }
    fn io_limit(&self, _: VolumeId) -> usize {
        2
    }
}

struct Fixture {
    db: Arc<LibraryDb>,
    volumes: Arc<Volumes>,
    _dir: TempDir,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self {
            db: Arc::new(LibraryDb::open(dir.path()).unwrap()),
            volumes: Arc::new(Volumes::default()),
            _dir: dir,
        }
    }
    fn start(
        &self,
        cpus: usize,
        run: impl Fn(&Job, &JobContext) -> Result<JobOutcome, JobError> + Send + Sync + 'static,
    ) -> Scheduler {
        Scheduler::start(
            self.db.clone(),
            vec![Arc::new(Handler(Box::new(run)))],
            self.volumes.clone(),
            SchedulerConfig {
                cpu_limit: cpus,
                cover_limit: usize::MAX,
            },
            Box::new(|_| {}),
        )
        .unwrap()
    }
    fn job(&self, id: JobId) -> Job {
        self.db.read(|c| jobs::get(c, id)).unwrap().unwrap()
    }
    fn state(&self, id: JobId, state: JobState) -> Job {
        until(|| self.job(id).state == state);
        self.job(id)
    }
}
fn spec(id: i64, priority: u8, resource: JobResource) -> JobSpec {
    JobSpec {
        kind: JobKind::Cover,
        priority,
        resource,
        target: Some(JobTarget::Edition(EditionId(id))),
        dedupe_key: Some(format!("cover:{id}")),
        payload: None,
        max_attempts: 3,
        not_before: None,
    }
}
fn cpu(id: i64, priority: u8) -> JobSpec {
    spec(id, priority, JobResource::Cpu)
}
fn until(mut test: impl FnMut() -> bool) {
    let start = Instant::now();
    while !test() {
        assert!(start.elapsed() < LIMIT, "等待测试状态超时");
        thread::sleep(Duration::from_millis(5));
    }
}
#[derive(Default)]
struct Gate(Mutex<bool>, Condvar);
impl Gate {
    fn wait(&self) {
        let (open, _) = self
            .1
            .wait_timeout_while(self.0.lock().unwrap(), LIMIT, |open| !*open)
            .unwrap();
        assert!(*open);
    }
    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }
}

#[test]
fn background_ads_leave_one_slot_per_volume_and_drain() {
    struct Pool;
    impl VolumeState for Pool {
        fn is_online(&self, _: VolumeId) -> bool {
            true
        }
        fn generation(&self, _: VolumeId) -> u64 {
            0
        }
        fn io_limit(&self, id: VolumeId) -> usize {
            if id == VolumeId(1) {
                1
            } else {
                2
            }
        }
    }
    struct Block(&'static str, Arc<Gate>);
    impl JobHandler for Block {
        fn kind(&self) -> &'static str {
            self.0
        }
        fn run(&self, _: &Job, _: &JobContext) -> Result<JobOutcome, JobError> {
            self.1.wait();
            Ok(JobOutcome::Done)
        }
    }
    let f = Fixture::new();
    let gate = Arc::new(Gate::default());
    let scheduler = Scheduler::start(
        f.db.clone(),
        vec![
            Arc::new(Block("ad_check", gate.clone())),
            Arc::new(Block("fingerprint", gate.clone())),
        ],
        Arc::new(Pool),
        SchedulerConfig::default(),
        Box::new(|_| {}),
    )
    .unwrap();
    let enqueue = |volume, kind, priority| {
        scheduler
            .enqueue(JobSpec {
                kind,
                dedupe_key: None,
                ..spec(1, priority, JobResource::Io(VolumeId(volume)))
            })
            .unwrap()
    };
    scheduler.set_paused(true);
    let one = enqueue(1, JobKind::AdCheck, 3);
    let first = enqueue(2, JobKind::AdCheck, 3);
    let second = enqueue(2, JobKind::AdCheck, 3);
    let other = enqueue(3, JobKind::AdCheck, 3);
    scheduler.set_paused(false);
    for id in [one, first, other] {
        f.state(id, JobState::Running);
    }
    // 第二轮领取必须扣除在跑的广告，也要让同级指纹越过受限的旧广告。
    let fp = enqueue(2, JobKind::Fingerprint, 3);
    let urgent = enqueue(3, JobKind::AdCheck, 2);
    f.state(fp, JobState::Running);
    f.state(urgent, JobState::Running);
    assert_eq!(f.job(second).state, JobState::Queued);
    gate.open();
    for id in [one, first, second, other, fp, urgent] {
        f.state(id, JobState::Done);
    }
    scheduler.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_priority_at_next_slot() {
    let f = Fixture::new();
    let reader_page = f.db.write(|tx| Ok(tx.query_row(
        "INSERT INTO jobs(kind,priority,state,resource,target_kind,target_id,dedupe_key,created_at,updated_at)
         VALUES ('cover',0,'queued','cpu','edition',101,'cover:101',0,0) RETURNING id",
        [], |r| r.get(0),
    )?)).unwrap();
    let gate = Arc::new(Gate::default());
    let first = gate.clone();
    let (tx, rx) = mpsc::channel();
    let s = f.start(1, move |j, _| {
        tx.send(j.task.priority).unwrap();
        first.wait();
        Ok(JobOutcome::Done)
    });
    s.enqueue_many((0..100).map(|id| cpu(id, 3)).collect())
        .unwrap();
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), 3);
    s.enqueue(cpu(100, 1)).unwrap();
    s.set_visible("cover", &[101]).unwrap();
    gate.open();
    assert_eq!(rx.recv_timeout(LIMIT).unwrap(), 1);
    assert_eq!(f.job(reader_page).state, JobState::Queued);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_dedupe_promotes_and_batch_rolls_back() {
    let f = Fixture::new();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    s.set_paused(true);
    let id = s.enqueue(cpu(1, 3)).unwrap();
    for priority in [1, 2] {
        assert_eq!(s.enqueue(cpu(1, priority)).unwrap(), id);
    }
    assert_eq!(f.job(id).task.priority, 1);
    let mut invalid = cpu(3, 3);
    invalid.max_attempts = 0;
    assert!(s.enqueue_many(vec![cpu(2, 2), invalid]).is_err());
    assert!(s.enqueue(cpu(4, 0)).is_err());
    assert_eq!(s.summary().unwrap().queued, [0, 1, 0, 0]);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_independent_pool_limits() {
    let f = Fixture::new();
    let gate = Arc::new(Gate::default());
    let held = gate.clone();
    let (started, rx) = mpsc::channel();
    let counts = [const { AtomicUsize::new(0) }; 4];
    let s = f.start(3, move |j, _| {
        let (i, max) = match j.task.resource {
            JobResource::Cpu => (0, 3),
            JobResource::Io(VolumeId(1)) => (1, 2),
            JobResource::Io(_) => (2, 2),
            JobResource::Db => (3, 1),
        };
        assert!(counts[i].fetch_add(1, SeqCst) < max);
        started.send(i).unwrap();
        held.wait();
        counts[i].fetch_sub(1, SeqCst);
        Ok(JobOutcome::Done)
    });
    let resources = [
        JobResource::Cpu,
        JobResource::Io(VolumeId(1)),
        JobResource::Io(VolumeId(2)),
        JobResource::Db,
    ];
    s.enqueue_many(
        (0..24)
            .map(|i| spec(i, 2, resources[i as usize % 4]))
            .collect(),
    )
    .unwrap();
    let mut active = [0; 4];
    for _ in 0..8 {
        active[rx.recv_timeout(LIMIT).unwrap()] += 1;
    }
    assert_eq!(active, [3, 2, 2, 1]);
    gate.open();
    until(|| {
        let q = s.summary().unwrap();
        q.running == 0 && q.queued == [0; 4]
    });
    assert_eq!(s.summary().unwrap().failed, 0);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_offline_wake_and_requeue_preserve_attempts() {
    let f = Fixture::new();
    let volumes = f.volumes.clone();
    volumes.set_online(VolumeId(1), false);
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let s = f.start(1, move |_, _| match seen.fetch_add(1, SeqCst) {
        0 => {
            volumes.set_online(VolumeId(1), false);
            Err(JobError::Code(ErrorCode::Io))
        }
        1 => Ok(JobOutcome::Requeue),
        _ => Ok(JobOutcome::Done),
    });
    let id = s.enqueue(spec(1, 2, JobResource::Io(VolumeId(1)))).unwrap();
    assert_eq!(s.summary().unwrap().queued, [0, 0, 1, 0]);
    assert_eq!(calls.load(SeqCst), 0);
    f.volumes.set_online(VolumeId(1), true);
    s.wake();
    until(|| f.job(id).last_error == Some(ErrorCode::LibraryOffline));
    let queued = f.job(id);
    assert_eq!((queued.state, queued.attempts), (JobState::Queued, 0));
    f.volumes.set_online(VolumeId(1), true);
    s.wake();
    assert_eq!(f.state(id, JobState::Done).attempts, 0);
    assert_eq!(calls.load(SeqCst), 3);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_failure_backoff_deadline_and_panic_isolation() {
    let f = Fixture::new();
    let s = f.start(1, |j, _| match j.task.dedupe_key.as_deref() {
        Some("cover:1") => Err(JobError::Code(ErrorCode::Io)),
        Some("cover:2") => panic!("合成故障"),
        _ => Ok(JobOutcome::Done),
    });
    let mut job = cpu(1, 2);
    job.max_attempts = 2;
    let id = s.enqueue(job).unwrap();
    until(|| f.job(id).attempts == 1);
    let queued = f.job(id);
    assert_eq!(queued.state, JobState::Queued);
    assert_eq!(queued.task.not_before, Some(queued.updated_at + 20000));
    // 缩短已核对过的首次退避，以便多轮运行仍能验证调度器定时自唤醒。
    let due = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64 + 350;
    f.db.write(move |tx| {
        tx.execute("UPDATE jobs SET not_before=?1 WHERE id=?2", (due, id))?;
        Ok(())
    })
    .unwrap();
    s.wake();
    let failed = f.state(id, JobState::Failed);
    assert_eq!(
        (failed.attempts, failed.last_error),
        (2, Some(ErrorCode::Io))
    );
    assert!(failed.started_at.unwrap() >= due);
    let mut panics = cpu(2, 2);
    panics.max_attempts = 1;
    assert_eq!(
        s.enqueue_and_wait(panics, LIMIT).unwrap(),
        WaitResult::Failed
    );
    let err =
        f.db.read(|c| {
            Ok(c.query_row(
                "SELECT last_error FROM jobs WHERE dedupe_key='cover:2'",
                [],
                |r| r.get::<_, ErrorCode>(0),
            )?)
        })
        .unwrap();
    assert_eq!(err, ErrorCode::Internal);
    assert_eq!(
        s.enqueue_and_wait(cpu(3, 3), LIMIT).unwrap(),
        WaitResult::Done
    );
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_cancel_queued_and_running() {
    let f = Fixture::new();
    let (started, rx) = mpsc::channel();
    let s = f.start(1, move |_, ctx| {
        started.send(()).unwrap();
        until(|| ctx.is_cancelled());
        Ok(JobOutcome::Done)
    });
    thread::scope(|scope| {
        let waiter = scope.spawn(|| s.enqueue_and_wait(cpu(1, 2), LIMIT).unwrap());
        rx.recv_timeout(LIMIT).unwrap();
        let queued = s.enqueue(cpu(2, 2)).unwrap();
        assert!(s.cancel("cover:2").unwrap());
        assert_eq!(f.job(queued).state, JobState::Cancelled);
        assert!(s.cancel("cover:1").unwrap());
        assert_eq!(waiter.join().unwrap(), WaitResult::Cancelled);
    });
    assert!(!s.cancel("cover:1").unwrap());
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn phases_count_only_this_batch_and_ignore_cancelled_and_old_jobs() {
    let f = Fixture::new();
    let history = std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64 - 10_000;
    let delayed =
        f.db.write(move |tx| {
            tx.execute(
                "INSERT INTO jobs(kind,priority,state,resource,created_at,updated_at,finished_at)
             VALUES ('cover',2,'done','cpu',?1,?1,?1),('cover',2,'failed','cpu',?1,?1,?1)",
                [history],
            )?;
            // 启动时封面阶段已经繁忙，旧任务的终态依然不能算入首批。
            jobs::enqueue(
                tx,
                &JobSpec {
                    not_before: Some(i64::MAX),
                    ..cpu(3, 2)
                },
                history,
            )
        })
        .unwrap();
    let scheduler = f.start(1, |_, _| Ok(JobOutcome::Done));
    scheduler.set_paused(true);
    let initial = scheduler.summary().unwrap();
    assert_eq!(
        initial.phases,
        [PhaseProgress {
            phase: JobPhase::Cover,
            queued: 1,
            running: 0,
            done: 0,
            failed: 0,
        }]
    );
    let [first, second, cancelled] =
        [cpu(1, 2), cpu(2, 2), cpu(4, 2)].map(|spec| scheduler.enqueue(spec).unwrap());
    assert!(scheduler.cancel_id(cancelled).unwrap());
    thread::sleep(Duration::from_millis(5));
    scheduler.set_paused(false);
    f.state(first, JobState::Done);
    f.state(second, JobState::Done);
    let summary = scheduler.summary().unwrap();
    assert_eq!(summary.failed, 1);
    assert_eq!(
        summary.phases,
        [PhaseProgress {
            phase: JobPhase::Cover,
            queued: 1,
            running: 0,
            done: 2,
            failed: 0,
        }]
    );
    f.db.write(move |tx| {
        tx.execute("UPDATE jobs SET not_before=NULL WHERE id=?1", [delayed])?;
        Ok(())
    })
    .unwrap();
    scheduler.wake();
    f.state(delayed, JobState::Done);
    assert!(scheduler.summary().unwrap().phases.is_empty());
    scheduler.set_paused(true);
    scheduler.enqueue(cpu(5, 2)).unwrap();
    assert_eq!(
        scheduler.summary().unwrap().phases,
        [PhaseProgress {
            phase: JobPhase::Cover,
            queued: 1,
            running: 0,
            done: 0,
            failed: 0,
        }]
    );
    scheduler.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_visible_set_changes() {
    let f = Fixture::new();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    s.set_paused(true);
    let a = s.enqueue(cpu(1, 2)).unwrap();
    let b = s.enqueue(cpu(2, 2)).unwrap();
    // 协议请求可以提级一个从未出现在视口集合里的封面。
    let requested = s.enqueue(cpu(4, 1)).unwrap();
    s.set_visible("cover", &[1]).unwrap();
    assert_eq!((f.job(a).task.priority, f.job(b).task.priority), (1, 2));
    assert_eq!(f.job(requested).task.priority, 1);
    s.set_visible("cover", &[2, 3]).unwrap();
    let c = s.enqueue(cpu(3, 2)).unwrap();
    assert_eq!(
        (
            f.job(a).task.priority,
            f.job(b).task.priority,
            f.job(c).task.priority
        ),
        (2, 1, 1)
    );
    s.set_visible("cover", &[]).unwrap();
    assert_eq!(s.summary().unwrap().queued, [0, 1, 3, 0]);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_reader_active_yields_priority_three() {
    let f = Fixture::new();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    s.set_reader_active(true);
    let low = s.enqueue(cpu(1, 3)).unwrap();
    for p in [1, 2] {
        assert_eq!(
            s.enqueue_and_wait(cpu(10 + p as i64, p), LIMIT).unwrap(),
            WaitResult::Done
        );
    }
    assert_eq!(f.job(low).state, JobState::Queued);
    s.set_reader_active(false);
    f.state(low, JobState::Done);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_wait_timeout_and_multiple_waiters() {
    let f = Fixture::new();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    s.set_paused(true);
    assert_eq!(
        s.enqueue_and_wait(cpu(1, 3), Duration::from_millis(30))
            .unwrap(),
        WaitResult::Timeout
    );
    assert_eq!(s.summary().unwrap().queued, [0, 0, 0, 1]);
    // 两个等待者依次提级，观察到优先级即能确定二者都已登记。
    thread::scope(|scope| {
        let a = scope.spawn(|| s.enqueue_and_wait(cpu(1, 2), LIMIT).unwrap());
        until(|| s.summary().unwrap().queued[2] == 1);
        let b = scope.spawn(|| s.enqueue_and_wait(cpu(1, 1), LIMIT).unwrap());
        until(|| s.summary().unwrap().queued[1] == 1);
        s.set_paused(false);
        assert_eq!(a.join().unwrap(), WaitResult::Done);
        assert_eq!(b.join().unwrap(), WaitResult::Done);
    });
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_checkpoint_survives_shutdown_and_startup_prunes() {
    let f = Fixture::new();
    let (saved, rx) = mpsc::channel();
    let s = f.start(1, move |_, ctx| {
        ctx.save_checkpoint(serde_json::json!({"cursor":17}))?;
        saved.send(()).unwrap();
        until(|| ctx.is_cancelled());
        Ok(JobOutcome::Done)
    });
    let id = s.enqueue(spec(1, 2, JobResource::Io(VolumeId(1)))).unwrap();
    rx.recv_timeout(LIMIT).unwrap();
    s.shutdown(LIMIT).unwrap();
    assert_eq!(f.job(id).state, JobState::Running);
    f.volumes.set_online(VolumeId(1), false);
    f.db.write(|tx| {
        for (i, state) in [(2, "done"), (3, "cancelled"), (4, "failed")] {
            let id = jobs::enqueue(tx, &cpu(i, 2), 0)?;
            tx.execute(
                "UPDATE jobs SET state=?1,finished_at=0 WHERE id=?2",
                (state, id),
            )?;
        }
        Ok(())
    })
    .unwrap();
    let s = f.start(1, |j, _| {
        assert_eq!(j.checkpoint, Some(serde_json::json!({"cursor":17})));
        Ok(JobOutcome::Done)
    });
    assert_eq!(f.job(id).state, JobState::Queued);
    assert_eq!(
        f.db.read(|c| Ok(c.query_row("SELECT count(*) FROM jobs", [], |r| r.get::<_, i64>(0))?))
            .unwrap(),
        1
    );
    f.volumes.set_online(VolumeId(1), true);
    s.wake();
    f.state(id, JobState::Done);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_summary_groups_restore_and_decline_into_different_phases() {
    let f = Fixture::new();
    f.db.write(|tx| {
        for (id, kind, payload) in [
            (
                1,
                JobKind::RestoreIndex,
                Some(serde_json::json!({"restore": true})),
            ),
            (
                2,
                JobKind::RestoreIndex,
                Some(serde_json::json!({"restore": false})),
            ),
            (3, JobKind::RestoreIndex, None),
            (4, JobKind::ScanFull, None),
        ] {
            let mut task = cpu(id, 2);
            task.kind = kind;
            task.payload = payload;
            let job = jobs::enqueue(tx, &task, 1)?;
            if id == 2 {
                tx.execute("UPDATE jobs SET state='running' WHERE id=?1", [job])?;
            }
        }
        Ok(())
    })
    .unwrap();
    let summary = f.db.read(|c| jobs::summary(c, false)).unwrap();
    assert_eq!(summary.queued, [0, 0, 3, 0]);
    assert_eq!(summary.running, 1);
    assert_eq!(
        summary.phases,
        [
            PhaseProgress {
                phase: JobPhase::Scan,
                queued: 1,
                running: 1,
                done: 0,
                failed: 0,
            },
            PhaseProgress {
                phase: JobPhase::RestoreIndex,
                queued: 2,
                running: 0,
                done: 0,
                failed: 0,
            },
        ]
    );
}

#[test]
fn jobs_summary_throttles_and_only_reports_changes() {
    let f = Fixture::new();
    let (sent, reports) = mpsc::channel();
    let s = Scheduler::start(
        f.db.clone(),
        vec![],
        f.volumes.clone(),
        SchedulerConfig {
            cpu_limit: 1,
            ..SchedulerConfig::default()
        },
        Box::new(move |summary| sent.send((Instant::now(), summary)).unwrap()),
    )
    .unwrap();
    let (first, _) = reports.recv_timeout(LIMIT).unwrap();
    s.set_paused(true);
    for i in 0..50 {
        s.enqueue(cpu(i, 2)).unwrap();
    }
    let mut previous = first;
    let (last, summary) = loop {
        let (at, q) = reports.recv_timeout(LIMIT).unwrap();
        assert!(at.duration_since(previous) >= Duration::from_secs(1));
        previous = at;
        if q.queued[2] == 50 {
            break (at, q);
        }
    };
    assert!(summary.paused && last > first);
    s.wake();
    assert!(reports.recv_timeout(Duration::from_millis(1100)).is_err());
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_stress_ten_thousand() {
    const COUNT: usize = 10_000;
    let f = Fixture::new();
    let seen = Arc::new(Mutex::new(HashSet::new()));
    let records = seen.clone();
    let (sent, done) = mpsc::channel();
    let s = f.start(8, move |j, _| {
        let mut set = records.lock().unwrap();
        assert!(set.insert(j.id));
        if set.len() == COUNT {
            sent.send(()).unwrap();
        }
        Ok(JobOutcome::Done)
    });
    let specs = (0..COUNT as i64).map(|i| cpu(i, 2)).collect();
    let start = Instant::now();
    s.enqueue_many(specs).unwrap();
    done.recv_timeout(Duration::from_secs(60)).unwrap();
    until(|| {
        let q = s.summary().unwrap();
        q.running == 0 && q.queued == [0; 4]
    });
    let elapsed = start.elapsed();
    assert_eq!(seen.lock().unwrap().len(), COUNT);
    assert_eq!(
        f.db.read(|c| Ok(c.query_row(
            "SELECT count(*) FROM jobs WHERE state='done' AND attempts=0",
            [],
            |r| r.get::<_, usize>(0)
        )?))
        .unwrap(),
        COUNT
    );
    println!(
        "jobs_stress: {COUNT} tasks, 8 workers, {:.3} s",
        elapsed.as_secs_f64()
    );
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_completion_write_failure_releases_slot_until_restart() {
    let f = Fixture::new();
    f.db.write(|tx| {
        tx.execute_batch(
            "CREATE TRIGGER test_fail BEFORE UPDATE OF state ON jobs
             WHEN new.state='done' AND new.dedupe_key='cover:1'
             BEGIN SELECT RAISE(ABORT,'synthetic'); END",
        )?;
        Ok(())
    })
    .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let s = f.start(1, move |_, _| {
        seen.fetch_add(1, SeqCst);
        Ok(JobOutcome::Done)
    });
    assert_eq!(
        s.enqueue_and_wait(cpu(1, 2), LIMIT).unwrap_err().code(),
        ErrorCode::Database
    );
    assert_eq!(
        s.enqueue_and_wait(cpu(2, 2), LIMIT).unwrap(),
        WaitResult::Done
    );
    let id =
        f.db.read(|c| jobs::active_id(c, "cover:1"))
            .unwrap()
            .unwrap();
    assert_eq!(f.job(id).state, JobState::Running);
    assert_eq!(calls.load(SeqCst), 2);
    s.shutdown(LIMIT).unwrap();
    f.db.write(|tx| {
        tx.execute_batch("DROP TRIGGER test_fail")?;
        Ok(())
    })
    .unwrap();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    assert_eq!(f.state(id, JobState::Done).attempts, 0);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_reconnected_volume_requeues_io_error() {
    let f = Fixture::new();
    let volumes = f.volumes.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = calls.clone();
    let s = f.start(1, move |_, _| {
        if seen.fetch_add(1, SeqCst) == 0 {
            volumes.set_online(VolumeId(1), false);
            volumes.set_online(VolumeId(1), true);
            return Err(JobError::Code(ErrorCode::Io));
        }
        Ok(JobOutcome::Done)
    });
    let id = s.enqueue(spec(1, 2, JobResource::Io(VolumeId(1)))).unwrap();
    assert_eq!(f.state(id, JobState::Done).attempts, 0);
    assert_eq!(calls.load(SeqCst), 2);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_handler_panic_counts_as_failure_when_volume_goes_offline() {
    let f = Fixture::new();
    let volumes = f.volumes.clone();
    let s = f.start(1, move |j, _| {
        if let JobResource::Io(volume) = j.task.resource {
            volumes.set_online(volume, false);
            panic!("合成处理器故障");
        }
        Ok(JobOutcome::Done)
    });
    let mut job = spec(1, 2, JobResource::Io(VolumeId(1)));
    job.max_attempts = 1;
    let id = s.enqueue(job).unwrap();
    until(|| {
        let job = f.job(id);
        job.state == JobState::Failed || job.last_error == Some(ErrorCode::LibraryOffline)
    });
    let failed = f.job(id);
    assert_eq!(
        (failed.state, failed.attempts, failed.last_error),
        (JobState::Failed, 1, Some(ErrorCode::Internal))
    );
    assert_eq!(
        s.enqueue_and_wait(cpu(2, 2), LIMIT).unwrap(),
        WaitResult::Done
    );
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_corrupt_rows_fail_individually_and_wake_waiters() {
    let f = Fixture::new();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    s.set_paused(true);
    let invalid = s.enqueue(cpu(1, 3)).unwrap();
    let unknown = s.enqueue(cpu(2, 2)).unwrap();
    let bad_pool = s.enqueue(cpu(4, 2)).unwrap();
    let good = s.enqueue(cpu(3, 2)).unwrap();
    f.db.write(move |tx| {
        tx.execute("UPDATE jobs SET payload='{' WHERE id=?1", [invalid])?;
        tx.execute("UPDATE jobs SET kind='unknown' WHERE id=?1", [unknown])?;
        tx.execute("UPDATE jobs SET resource='invalid' WHERE id=?1", [bad_pool])?;
        Ok(())
    })
    .unwrap();
    thread::scope(|scope| {
        let waiter = scope.spawn(|| s.enqueue_and_wait(cpu(1, 1), LIMIT).unwrap());
        until(|| s.summary().unwrap().queued[1] == 1);
        s.wake();
        s.set_paused(false);
        assert_eq!(waiter.join().unwrap(), WaitResult::Failed);
    });
    f.state(good, JobState::Done);
    assert_eq!(f.db.read(|c| Ok(c.query_row(
        "SELECT count(*) FROM jobs WHERE id IN (?1,?2,?3) AND state='failed' AND last_error='internal'",
        (invalid,unknown,bad_pool), |r| r.get::<_, usize>(0),
    )?)).unwrap(), 3);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_restart_upgrades_active_cover_and_fingerprint_priorities() {
    let f = Fixture::new();
    f.volumes.set_online(VolumeId(1), false);
    let io = JobResource::Io(VolumeId(1));
    let (queued, running, other, normal, done, old_cover, old_fingerprint) =
        f.db.write(move |tx| {
            let queued = jobs::enqueue(tx, &spec(1, 1, io), 0)?;
            let running = jobs::enqueue(tx, &spec(2, 1, io), 0)?;
            tx.execute("UPDATE jobs SET state='running' WHERE id=?1", [running])?;
            let other = jobs::enqueue(
                tx,
                &JobSpec {
                    kind: JobKind::Verify,
                    ..spec(3, 1, io)
                },
                0,
            )?;
            let normal = jobs::enqueue(tx, &spec(4, 2, io), 0)?;
            let done = jobs::enqueue(tx, &spec(5, 1, io), 0)?;
            tx.execute(
                "UPDATE jobs SET state='done', finished_at=9223372036854775807 WHERE id=?1",
                [done],
            )?;
            let old_cover = jobs::enqueue(tx, &spec(6, 3, io), 0)?;
            let old_fingerprint = jobs::enqueue(
                tx,
                &JobSpec {
                    kind: JobKind::Fingerprint,
                    ..spec(7, 2, io)
                },
                0,
            )?;
            Ok((
                queued,
                running,
                other,
                normal,
                done,
                old_cover,
                old_fingerprint,
            ))
        })
        .unwrap();
    let s = f.start(1, |_, _| Ok(JobOutcome::Done));
    for id in [queued, running, old_cover] {
        let job = f.job(id);
        assert_eq!((job.state, job.task.priority), (JobState::Queued, 2));
    }
    assert_eq!(
        (
            f.job(other).task.priority,
            f.job(normal).task.priority,
            f.job(done).task.priority
        ),
        (1, 2, 1)
    );
    assert_eq!(f.job(old_fingerprint).task.priority, 3);
    s.set_visible("cover", &[1]).unwrap();
    assert_eq!(f.job(queued).task.priority, 1);
    s.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_shutdown_timeout_fences_old_checkpoint_and_result() {
    let f = Fixture::new();
    let old_gate = Arc::new(Gate::default());
    let held = old_gate.clone();
    let (started, ready) = mpsc::channel();
    let (late, attempt) = mpsc::channel();
    let old = f.start(1, move |_, ctx| {
        ctx.save_checkpoint(serde_json::json!(1))?;
        started.send(()).unwrap();
        held.wait();
        late.send(
            ctx.save_checkpoint(serde_json::json!(0))
                .unwrap_err()
                .code(),
        )
        .unwrap();
        Err(JobError::Code(ErrorCode::Io))
    });
    let id = old.enqueue(cpu(1, 2)).unwrap();
    ready.recv_timeout(LIMIT).unwrap();
    let start = Instant::now();
    assert_eq!(
        old.shutdown(Duration::from_millis(40)).unwrap_err().code(),
        ErrorCode::Timeout
    );
    assert!(start.elapsed() < Duration::from_secs(2));

    let new_gate = Arc::new(Gate::default());
    let held = new_gate.clone();
    let (saved, ready) = mpsc::channel();
    let new = f.start(1, move |j, ctx| {
        assert_eq!(j.checkpoint, Some(serde_json::json!(1)));
        ctx.save_checkpoint(serde_json::json!(2))?;
        saved.send(()).unwrap();
        held.wait();
        Ok(JobOutcome::Done)
    });
    ready.recv_timeout(LIMIT).unwrap();
    old_gate.open();
    assert_eq!(attempt.recv_timeout(LIMIT).unwrap(), ErrorCode::Cancelled);
    assert_eq!(f.job(id).checkpoint, Some(serde_json::json!(2)));
    new_gate.open();
    assert_eq!(f.state(id, JobState::Done).attempts, 0);
    new.shutdown(LIMIT).unwrap();
}

#[test]
fn jobs_explicit_cancel_survives_shutdown() {
    let f = Fixture::new();
    let (started, ready) = mpsc::channel();
    let gate = Arc::new(Gate::default());
    let held = gate.clone();
    let s = f.start(1, move |_, _| {
        started.send(()).unwrap();
        held.wait();
        Ok(JobOutcome::Done)
    });
    let id = s.enqueue(cpu(1, 2)).unwrap();
    ready.recv_timeout(LIMIT).unwrap();
    assert!(s.cancel("cover:1").unwrap());
    assert_eq!(
        s.shutdown(Duration::from_millis(30)).unwrap_err().code(),
        ErrorCode::Timeout
    );
    gate.open();
    let resumed = f.start(1, |_, _| panic!("已取消的任务被重新执行"));
    assert_eq!(f.job(id).state, JobState::Cancelled);
    resumed.shutdown(LIMIT).unwrap();
}

#[test]
fn cover_limit_is_shared_across_volumes_and_can_shrink_while_running() {
    let fixture = Fixture::new();
    let (started, running) = mpsc::channel();
    let gates = Arc::new([
        Gate::default(),
        Gate::default(),
        Gate::default(),
        Gate::default(),
    ]);
    let worker_gates = gates.clone();
    let scheduler = fixture.start(4, move |job, _| {
        let Some(JobTarget::Edition(id)) = job.task.target else {
            panic!("测试任务缺少版本");
        };
        started.send(id.0).unwrap();
        worker_gates[id.0 as usize - 1].wait();
        Ok(JobOutcome::Done)
    });
    scheduler.set_cover_limit(2).unwrap();
    scheduler.set_paused(true);
    for id in 1..=4 {
        scheduler
            .enqueue(spec(id, 2, JobResource::Io(VolumeId(id))))
            .unwrap();
    }
    scheduler.set_paused(false);
    let first = running.recv_timeout(LIMIT).unwrap();
    let second = running.recv_timeout(LIMIT).unwrap();
    assert!(running.recv_timeout(Duration::from_millis(100)).is_err());

    scheduler.set_cover_limit(1).unwrap();
    gates[first as usize - 1].open();
    assert!(running.recv_timeout(Duration::from_millis(100)).is_err());
    gates[second as usize - 1].open();
    let third = running.recv_timeout(LIMIT).unwrap();
    assert!(running.recv_timeout(Duration::from_millis(100)).is_err());
    gates[third as usize - 1].open();
    let fourth = running.recv_timeout(LIMIT).unwrap();
    gates[fourth as usize - 1].open();
    scheduler.shutdown(LIMIT).unwrap();
}
