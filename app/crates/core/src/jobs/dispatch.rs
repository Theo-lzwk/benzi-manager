use super::{phases::Batches, *};
#[cfg(test)]
mod tests;
use crate::db::repo::jobs::JobState;
use std::{
    collections::{HashMap, HashSet},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::Weak,
    thread::JoinHandle,
};

const SECOND: Duration = Duration::from_secs(1);
type Waiter = Weak<Reply<WaitResult>>;

pub(super) enum Outcome {
    Returned(Result<JobOutcome, ErrorCode>),
    Panicked,
}

pub(super) enum Event {
    Call(Box<dyn FnOnce(&mut Dispatcher) + Send>),
    Finished(JobId, Outcome),
    SummarySent,
    Wake,
}

struct Work {
    job: Job,
    context: JobContext,
    handler: Option<Arc<dyn JobHandler>>,
}

enum WorkerState {
    Busy(JobId),
    Idle(Instant),
}

struct Worker {
    sender: mpsc::Sender<Work>,
    thread: JoinHandle<()>,
    state: WorkerState,
}

impl Worker {
    fn join(self) {
        drop(self.sender);
        let _ = self.thread.join();
    }

    fn spawn(events: mpsc::Sender<Event>) -> Result<Self, JobError> {
        let (sender, receiver) = mpsc::channel::<Work>();
        let thread = thread::Builder::new()
            .name("benzi-job-worker".into())
            .spawn(move || {
                for work in receiver {
                    if work.context.stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let kind = work.job.task.kind.as_str();
                    let id = work.job.id.0;
                    log::debug!("任务开始 kind={kind} job={id}");
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        let handler = work.handler.ok_or(ErrorCode::NotImplemented)?;
                        handler.run(&work.job, &work.context).map_err(|e| e.code())
                    }))
                    .map_or(Outcome::Panicked, Outcome::Returned);
                    log::debug!("任务结束 kind={kind} job={id}");
                    if events.send(Event::Finished(work.job.id, result)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            sender,
            thread,
            state: WorkerState::Idle(Instant::now()),
        })
    }
}

/// 每个线程阻塞等待自己的下一项任务。调度线程独占线程分配与回收。
#[derive(Default)]
struct Workers(Vec<Worker>);

impl Workers {
    fn submit(&mut self, work: Work, events: &mpsc::Sender<Event>) -> Result<(), JobError> {
        let index = match self
            .0
            .iter()
            .position(|w| matches!(w.state, WorkerState::Idle(_)))
        {
            Some(index) => index,
            None => {
                self.0.push(Worker::spawn(events.clone())?);
                self.0.len() - 1
            }
        };
        let worker = &mut self.0[index];
        let id = work.job.id;
        worker
            .sender
            .send(work)
            .map_err(|_| JobError::Code(ErrorCode::Internal))?;
        worker.state = WorkerState::Busy(id);
        Ok(())
    }

    fn finished(&mut self, id: JobId) {
        if let Some(worker) = self
            .0
            .iter_mut()
            .find(|w| matches!(w.state, WorkerState::Busy(job) if job == id))
        {
            worker.state = WorkerState::Idle(Instant::now());
        }
    }

    fn shrink(&mut self, limit: usize, timeout: Duration) -> Option<Instant> {
        let now = Instant::now();
        let mut next = None;
        for index in (0..self.0.len()).rev() {
            if self.0.len() <= limit {
                return None;
            }
            if let WorkerState::Idle(since) = self.0[index].state {
                let deadline = since + timeout;
                if deadline <= now {
                    self.0.swap_remove(index).join();
                } else {
                    next = Some(next.map_or(deadline, |t: Instant| t.min(deadline)));
                }
            }
        }
        next.filter(|_| self.0.len() > limit)
    }

    fn join(self) {
        for worker in self.0 {
            worker.join();
        }
    }
}

struct Running {
    kind: JobKind,
    priority: u8,
    target: Option<JobTarget>,
    resource: JobResource,
    cancelled: Arc<AtomicBool>,
    generation: Option<u64>,
    saw_offline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Completion {
    Cancel,
    Requeue { defer: bool, code: ErrorCode },
    Busy,
    Done,
    Fail(ErrorCode),
}

impl Completion {
    fn persist(
        self,
        tx: &rusqlite::Transaction<'_>,
        id: JobId,
        now: i64,
    ) -> Result<Option<WaitResult>, DbError> {
        match self {
            Self::Cancel => Ok(repo::cancel_active(tx, id, now)?.then_some(WaitResult::Cancelled)),
            Self::Done => Ok(repo::complete(tx, id, now)?.then_some(WaitResult::Done)),
            Self::Busy => {
                repo::return_busy(tx, id, now, now + 1000)?;
                Ok(None)
            }
            Self::Requeue { defer, code } => {
                if repo::return_unavailable(tx, id, now, code)? && defer {
                    repo::defer_requeue(tx, id, now + 1000)?;
                }
                Ok(None)
            }
            Self::Fail(code) => Ok((repo::fail(tx, id, code, now)? == Some(JobState::Failed))
                .then_some(WaitResult::Failed)),
        }
    }
}

type Committed = (JobId, Completion, Result<Option<WaitResult>, ErrorCode>);

fn write_completions(
    db: &LibraryDb,
    stopping: &Arc<AtomicBool>,
    changes: Vec<(JobId, Completion)>,
) -> Vec<Committed> {
    let batch = changes.clone();
    let stop_batch = stopping.clone();
    let committed = db.write(move |tx| {
        let now = now_ms();
        let mut results = Vec::with_capacity(batch.len());
        for (id, change) in batch {
            if stop_batch.load(Ordering::Acquire) {
                break;
            }
            results.push((id, change, Ok(change.persist(tx, id, now)?)));
        }
        Ok(results)
    });
    if let Ok(results) = committed {
        return results;
    }

    // 整批已回滚。每行单独提交，写失败的保留 running 供重启恢复。
    changes
        .into_iter()
        .map(|(id, change)| {
            let stopping = stopping.clone();
            let result = db
                .write(move |tx| {
                    if stopping.load(Ordering::Acquire) {
                        return Ok(None);
                    }
                    change.persist(tx, id, now_ms())
                })
                .map_err(|e| {
                    log::warn!(
                        "任务 {} 的结果写入失败，留待重启恢复：{}",
                        id.0,
                        e.code().as_str()
                    );
                    e.code()
                });
            (id, change, result)
        })
        .collect()
}

pub(super) struct Dispatcher {
    db: Arc<LibraryDb>,
    volumes: Arc<dyn VolumeState>,
    handlers: HashMap<&'static str, Arc<dyn JobHandler>>,
    config: SchedulerConfig,
    resources: Vec<JobResource>,
    running: HashMap<JobId, Running>,
    finished: Vec<(JobId, Outcome)>,
    waiters: HashMap<JobId, Vec<Waiter>>,
    visible: HashMap<String, HashSet<i64>>,
    pub(super) paused: bool,
    pub(super) reader_until: Option<Instant>,
    pub(super) refresh_resources: bool,
    pub(super) dirty: bool,
    events: mpsc::Sender<Event>,
    stopping: Arc<AtomicBool>,
    workers: Workers,
    idle_timeout: Duration,
    summary_tx: mpsc::Sender<JobsSummary>,
    summary_thread: JoinHandle<()>,
    summary_pending: bool,
    batches: Batches,
    cover_relabels: Arc<AtomicU64>,
    last_summary: Option<(JobsSummary, Instant)>,
}

impl Dispatcher {
    pub(super) fn new(
        db: Arc<LibraryDb>,
        handlers: Vec<Arc<dyn JobHandler>>,
        volumes: Arc<dyn VolumeState>,
        config: SchedulerConfig,
        events: mpsc::Sender<Event>,
        stopping: Arc<AtomicBool>,
        callback: Callback,
    ) -> Result<Self, JobError> {
        let batches = Batches::new();
        let mut registered = HashMap::new();
        for handler in handlers {
            if registered.insert(handler.kind(), handler).is_some() {
                return Err(JobError::Code(ErrorCode::InvalidArgument));
            }
        }
        if config.cpu_limit == 0 || config.cover_limit == 0 {
            return Err(JobError::Code(ErrorCode::InvalidArgument));
        }
        let has_suggestions = registered.contains_key(JobKind::SuggestTags.as_str());
        let resources = db.write(move |tx| {
            let now = now_ms();
            repo::recover_cancellations(tx, now)?;
            repo::requeue_running(tx, now)?;
            repo::reset_priorities(tx, now)?;
            repo::prune(tx, now)?;
            if has_suggestions {
                crate::suggestions::enqueue_if_stale(tx, now)?;
            }
            Ok(repo::discover_resources(tx, now)?.0)
        })?;
        let (summary_tx, reports) = mpsc::channel();
        let notifications = events.clone();
        let summary_thread = thread::Builder::new()
            .name("benzi-jobs-summary".into())
            .spawn(move || {
                for summary in reports {
                    let _ = catch_unwind(AssertUnwindSafe(|| callback(summary)));
                    let _ = notifications.send(Event::SummarySent);
                }
            })?;
        Ok(Self {
            db,
            volumes,
            handlers: registered,
            config,
            resources,
            running: HashMap::new(),
            finished: Vec::new(),
            waiters: HashMap::new(),
            visible: HashMap::new(),
            paused: false,
            reader_until: None,
            refresh_resources: false,
            dirty: true,
            events,
            stopping,
            workers: Workers::default(),
            idle_timeout: Duration::from_secs(60),
            summary_tx,
            summary_thread,
            summary_pending: false,
            batches,
            cover_relabels: Arc::new(AtomicU64::new(0)),
            last_summary: None,
        })
    }

    fn prepare(&self, mut spec: JobSpec) -> Result<JobSpec, JobError> {
        if !(1..=3).contains(&spec.priority) {
            return Err(JobError::Code(ErrorCode::InvalidArgument));
        }
        if let (Some(ids), Some(target)) = (self.visible.get(spec.kind.as_str()), spec.target) {
            let id = match target {
                JobTarget::Root(id) => id.0,
                JobTarget::Edition(id) => id.0,
                JobTarget::Work(id) => id.0,
            };
            if ids.contains(&id) {
                spec.priority = 1;
            }
        }
        Ok(spec)
    }

    fn remember(&mut self, resource: JobResource) {
        if !self.resources.contains(&resource) {
            self.resources.push(resource);
        }
    }

    pub(super) fn enqueue(&mut self, spec: JobSpec) -> Result<JobId, JobError> {
        let spec = self.prepare(spec)?;
        let resource = spec.resource;
        let id = self
            .db
            .write(move |tx| repo::enqueue(tx, &spec, now_ms()))?;
        self.remember(resource);
        self.dirty = true;
        Ok(id)
    }

    pub(super) fn enqueue_many(&mut self, specs: Vec<JobSpec>) -> Result<(), JobError> {
        let specs = specs
            .into_iter()
            .map(|s| self.prepare(s))
            .collect::<Result<Vec<_>, _>>()?;
        let resources = self.db.write(move |tx| {
            let now = now_ms();
            let mut resources = Vec::new();
            for spec in specs {
                repo::enqueue(tx, &spec, now)?;
                if !resources.contains(&spec.resource) {
                    resources.push(spec.resource);
                }
            }
            Ok(resources)
        })?;
        for resource in resources {
            self.remember(resource);
        }
        self.dirty = true;
        Ok(())
    }

    pub(super) fn enqueue_waiter(&mut self, spec: JobSpec, waiter: Waiter) {
        match self.enqueue(spec) {
            Ok(id) => {
                if waiter.strong_count() > 0 {
                    self.waiters.entry(id).or_default().push(waiter);
                }
            }
            Err(error) => {
                if let Some(tx) = waiter.upgrade() {
                    let _ = tx.send(Err(error));
                }
            }
        }
    }

    pub(super) fn prune_waiters(&mut self) {
        self.waiters.retain(|_, list| {
            list.retain(|w| w.strong_count() > 0);
            !list.is_empty()
        });
    }

    fn notify(&mut self, id: JobId, result: Result<WaitResult, ErrorCode>) {
        if let Some(list) = self.waiters.remove(&id) {
            for tx in list.into_iter().filter_map(|w| w.upgrade()) {
                let _ = tx.send(result.map_err(JobError::Code));
            }
        }
    }

    pub(super) fn cancel(&mut self, key: String) -> Result<bool, JobError> {
        let Some(id) = self.db.read(|c| repo::active_id(c, &key))? else {
            return Ok(false);
        };
        self.cancel_id(id)
    }

    pub(super) fn cancel_id(&mut self, id: JobId) -> Result<bool, JobError> {
        if let Some(run) = self.running.get(&id) {
            self.db
                .write(move |tx| repo::request_cancel(tx, id, now_ms()))?;
            run.cancelled.store(true, Ordering::Release);
        } else if self
            .db
            .write(move |tx| repo::cancel_active(tx, id, now_ms()))?
        {
            self.notify(id, Ok(WaitResult::Cancelled));
            self.dirty = true;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn set_cpu_limit(&mut self, limit: usize) {
        self.config.cpu_limit = limit.max(1);
    }

    pub(super) fn set_cover_limit(&mut self, limit: usize) {
        self.config.cover_limit = limit.max(1);
    }

    pub(super) fn set_visible(&mut self, kind: String, ids: Vec<i64>) -> Result<(), JobError> {
        let visible = ids.iter().copied().collect();
        let leaving: Vec<_> = self
            .visible
            .get(&kind)
            .into_iter()
            .flat_map(|prior| prior.difference(&visible).copied())
            .collect();
        let name = kind.clone();
        self.db
            .write(move |tx| repo::set_visible(tx, &name, &ids, &leaving, now_ms()))?;
        self.visible.insert(kind, visible);
        self.dirty = true;
        Ok(())
    }

    pub(super) fn summary(&mut self) -> Result<JobsSummary, JobError> {
        Ok(self
            .batches
            .summary(&self.db, self.paused, &self.cover_relabels)?)
    }

    fn report(&mut self) -> Result<Option<Instant>, JobError> {
        if !self.dirty || self.summary_pending {
            return Ok(None);
        }
        if let Some((_, last)) = &self.last_summary {
            let last = *last;
            if last + SECOND > Instant::now() {
                return Ok(Some(last + SECOND));
            }
        }
        let summary = self.summary()?;
        self.dirty = false;
        if self.last_summary.as_ref().map(|(s, _)| s) != Some(&summary) {
            self.summary_tx
                .send(summary.clone())
                .map_err(|_| JobError::Code(ErrorCode::Internal))?;
            self.summary_pending = true;
            self.last_summary = Some((summary, Instant::now()));
        }
        Ok(None)
    }

    fn observe_volumes(&mut self) {
        for run in self.running.values_mut() {
            if let JobResource::Io(id) = run.resource {
                run.saw_offline |= !self.volumes.is_online(id);
            }
        }
    }

    fn completion(&self, run: &Running, outcome: Outcome) -> Completion {
        if run.cancelled.load(Ordering::Acquire) {
            return Completion::Cancel;
        }
        let Outcome::Returned(outcome) = outcome else {
            return Completion::Fail(ErrorCode::Internal);
        };
        if matches!(outcome, Err(ErrorCode::Cancelled)) {
            return Completion::Cancel;
        }
        let interrupted_io = match (run.resource, outcome) {
            (JobResource::Io(id), Err(ErrorCode::Io)) => {
                !self.volumes.is_online(id) || run.generation != Some(self.volumes.generation(id))
            }
            _ => false,
        };
        if (run.saw_offline || interrupted_io) && outcome != Ok(JobOutcome::Busy) {
            return Completion::Requeue {
                defer: false,
                code: ErrorCode::LibraryOffline,
            };
        }
        match outcome {
            Ok(JobOutcome::Done) => Completion::Done,
            Ok(JobOutcome::Busy) => Completion::Busy,
            Ok(JobOutcome::Requeue) => Completion::Requeue {
                defer: true,
                code: ErrorCode::LibraryOffline,
            },
            Err(code @ (ErrorCode::LibraryOffline | ErrorCode::RootMissing)) => {
                Completion::Requeue { defer: true, code }
            }
            Err(code) => Completion::Fail(code),
        }
    }

    fn finish(&mut self) {
        if self.finished.is_empty() {
            return;
        }
        let changes: Vec<_> = std::mem::take(&mut self.finished)
            .into_iter()
            .filter_map(|(id, outcome)| {
                Some((id, self.completion(self.running.get(&id)?, outcome)))
            })
            .collect();
        for (id, change, result) in write_completions(&self.db, &self.stopping, changes) {
            let run = self.running.remove(&id);
            if change == Completion::Busy && result.is_ok() {
                log::debug!("任务忙，稍后重试 job={}", id.0);
            }
            if let (Some(run), Completion::Fail(code), Ok(Some(WaitResult::Failed))) =
                (run, change, &result)
            {
                log::warn!(
                    "任务最终失败 kind={} target={:?} job={} code={}",
                    run.kind.as_str(),
                    run.target,
                    id.0,
                    code.as_str(),
                );
            }
            if let Some(terminal) = result.transpose() {
                self.notify(id, terminal);
            }
        }
        self.dirty = true;
    }

    fn resource_limit(&self, resource: JobResource) -> usize {
        match resource {
            JobResource::Cpu => self.config.cpu_limit,
            JobResource::Db => 1,
            JobResource::Io(id) if self.volumes.is_online(id) => self.volumes.io_limit(id),
            JobResource::Io(_) => 0,
        }
    }

    fn worker_limit(&self) -> usize {
        self.resources
            .iter()
            .filter(|r| matches!(r, JobResource::Io(_)))
            .fold(self.config.cpu_limit.saturating_add(1), |total, r| {
                total.saturating_add(self.resource_limit(*r))
            })
    }

    fn slots(&self) -> Vec<repo::ClaimSlots> {
        self.resources
            .iter()
            .filter_map(|&resource| {
                let limit = self.resource_limit(resource);
                let running = self.running.values().filter(|r| r.resource == resource);
                let used = running.clone().count();
                let free = limit.saturating_sub(used);
                if free == 0 {
                    return None;
                }
                // 多名额卷上的低优广告不能占满全卷。其他任务仍可使用全部空位。
                let background_ads = if matches!(resource, JobResource::Io(_)) && limit > 1 {
                    let active = running
                        .filter(|r| r.kind == JobKind::AdCheck && r.priority == 3)
                        .count();
                    free.min((limit - 1).saturating_sub(active))
                } else {
                    free
                };
                Some(repo::ClaimSlots {
                    resource,
                    free,
                    background_ads,
                })
            })
            .collect()
    }

    fn dispatch(&mut self) -> Result<Option<Instant>, JobError> {
        if self.refresh_resources {
            let (resources, failed) = self.db.write(|tx| {
                repo::wake_requeued(tx)?;
                repo::discover_resources(tx, now_ms())
            })?;
            self.resources = resources;
            for id in failed {
                self.notify(id, Ok(WaitResult::Failed));
            }
            // 运行中的任务可能在稍后退回队列。
            for run in self.running.values() {
                if !self.resources.contains(&run.resource) {
                    self.resources.push(run.resource);
                }
            }
            self.refresh_resources = false;
        }
        if self.paused {
            return Ok(None);
        }
        let slots = self.slots();
        if slots.is_empty() {
            return Ok(None);
        }
        let max_priority = if self.reader_until.is_some() { 2 } else { 3 };
        let running_covers = self
            .running
            .values()
            .filter(|job| job.kind == JobKind::Cover)
            .count();
        let cover_slots = self.config.cover_limit.saturating_sub(running_covers);
        let stopping = self.stopping.clone();
        let (jobs, failed, due) = self.db.write(move |tx| {
            if stopping.load(Ordering::Acquire) {
                return Ok((Vec::new(), Vec::new(), None));
            }
            let now = now_ms();
            let (jobs, failed) = repo::claim_available(tx, &slots, max_priority, now, cover_slots)?;
            // 若有工作交出，完成通知会重新调度；未填满的池仍需按时领取延迟任务。
            let remaining: Vec<_> = slots
                .iter()
                .filter_map(|slot| {
                    (jobs
                        .iter()
                        .filter(|j| j.task.resource == slot.resource)
                        .count()
                        < slot.free)
                        .then_some(slot.resource)
                })
                .collect();
            let due = if !failed.is_empty() {
                // 坏行可能占满本次领取的名额，提交后立即补位。
                Some(now)
            } else if remaining.is_empty() {
                None
            } else {
                let claimed_covers = jobs
                    .iter()
                    .filter(|job| job.task.kind == JobKind::Cover)
                    .count();
                repo::next_due(
                    tx,
                    &remaining,
                    max_priority,
                    now,
                    claimed_covers < cover_slots,
                )?
            };
            Ok((jobs, failed, due))
        })?;
        for id in failed {
            self.dirty = true;
            self.notify(id, Ok(WaitResult::Failed));
        }
        for job in jobs {
            let id = job.id;
            let cancelled = Arc::new(AtomicBool::new(false));
            let context = JobContext {
                id,
                cancelled: cancelled.clone(),
                stopping: self.stopping.clone(),
                cover_relabels: self.cover_relabels.clone(),
                db: self.db.clone(),
            };
            let handler = self.handlers.get(job.task.kind.as_str()).cloned();
            self.running.insert(
                id,
                Running {
                    kind: job.task.kind,
                    priority: job.task.priority,
                    target: job.task.target,
                    resource: job.task.resource,
                    cancelled,
                    generation: match job.task.resource {
                        JobResource::Io(volume) => Some(self.volumes.generation(volume)),
                        _ => None,
                    },
                    saw_offline: false,
                },
            );
            if let Err(e) = self.workers.submit(
                Work {
                    job,
                    context,
                    handler,
                },
                &self.events,
            ) {
                let _ = self
                    .events
                    .send(Event::Finished(id, Outcome::Returned(Err(e.code()))));
            }
            self.dirty = true;
        }
        Ok(due.and_then(|ms| {
            Instant::now().checked_add(Duration::from_millis(
                ms.saturating_sub(now_ms()).max(0) as u64
            ))
        }))
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Call(f) => f(self),
            Event::Finished(id, result) => {
                self.workers.finished(id);
                self.finished.push((id, result));
            }
            Event::SummarySent => {
                self.summary_pending = false;
                if let Some((_, last)) = &mut self.last_summary {
                    *last = Instant::now();
                }
            }
            Event::Wake => {}
        }
    }

    pub(super) fn run(mut self, inbox: mpsc::Receiver<Event>) {
        let mut retry = None;
        while !self.stopping.load(Ordering::Acquire) {
            let now = Instant::now();
            self.reader_until = self.reader_until.filter(|t| *t > now);
            let mut next = self.reader_until;
            if retry.is_some_and(|t| t > now) {
                next = retry;
            } else {
                let tick = (|| {
                    if self.refresh_resources || !self.finished.is_empty() {
                        self.observe_volumes();
                    }
                    self.finish();
                    let due = self.dispatch()?;
                    let idle = self.workers.shrink(self.worker_limit(), self.idle_timeout);
                    for deadline in [due, idle, self.report()?].into_iter().flatten() {
                        next = Some(next.map_or(deadline, |t| t.min(deadline)));
                    }
                    Ok::<_, JobError>(())
                })();
                retry = tick.err().map(|e| {
                    log::warn!("后台调度稍后重试：{}", e.code().as_str());
                    Instant::now() + SECOND
                });
                if retry.is_some() {
                    next = retry;
                }
            }
            let event = match next {
                Some(t) => match inbox.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(event) => event,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => break,
                },
                None => match inbox.recv() {
                    Ok(event) => event,
                    Err(_) => break,
                },
            };
            self.handle(event);
            for event in inbox.try_iter().take(255) {
                if self.stopping.load(Ordering::Acquire) {
                    break;
                }
                self.handle(event);
            }
        }
        for run in self.running.values() {
            run.cancelled.store(true, Ordering::Release);
        }
        drop(inbox);
        for waiter in self
            .waiters
            .into_values()
            .flatten()
            .filter_map(|w| w.upgrade())
        {
            let _ = waiter.send(Err(JobError::Code(ErrorCode::Cancelled)));
        }
        self.workers.join();
        drop(self.summary_tx);
        let _ = self.summary_thread.join();
    }
}
