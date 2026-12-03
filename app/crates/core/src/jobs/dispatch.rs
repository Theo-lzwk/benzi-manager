use super::*;
use crate::db::repo::jobs::JobState;
use std::{
    collections::{HashMap, HashSet},
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Mutex, Weak},
    thread::JoinHandle,
};

const SECOND: Duration = Duration::from_secs(1);
type Waiter = Weak<Reply<WaitResult>>;
type Outcome = Result<JobOutcome, ErrorCode>;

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

/// 线程按同时领取的任务数扩容；空闲线程阻塞在通道接收端。
struct Workers {
    sender: mpsc::Sender<Work>,
    receiver: Arc<Mutex<mpsc::Receiver<Work>>>,
    threads: Vec<JoinHandle<()>>,
}

impl Workers {
    fn new() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            sender,
            receiver: Arc::new(Mutex::new(receiver)),
            threads: Vec::new(),
        }
    }

    fn submit(
        &mut self,
        work: Work,
        active: usize,
        events: &mpsc::Sender<Event>,
    ) -> Result<(), JobError> {
        if self.threads.len() < active {
            let receiver = self.receiver.clone();
            let events = events.clone();
            self.threads.push(
                thread::Builder::new()
                    .name("benzi-job-worker".into())
                    .spawn(move || loop {
                        let work = { receiver.lock().unwrap_or_else(|p| p.into_inner()).recv() };
                        let Ok(work) = work else { break };
                        if work.context.stopping.load(Ordering::Acquire) {
                            break;
                        }
                        let result = catch_unwind(AssertUnwindSafe(|| {
                            let handler = work.handler.ok_or(ErrorCode::NotImplemented)?;
                            handler.run(&work.job, &work.context).map_err(|e| e.code())
                        }))
                        .unwrap_or(Err(ErrorCode::Internal));
                        if events.send(Event::Finished(work.job.id, result)).is_err() {
                            break;
                        }
                    })?,
            );
        }
        self.sender
            .send(work)
            .map_err(|_| JobError::Code(ErrorCode::Internal))
    }

    fn join(self) {
        drop(self.sender);
        for worker in self.threads {
            let _ = worker.join();
        }
    }
}

struct Running {
    resource: JobResource,
    cancelled: Arc<AtomicBool>,
    saw_offline: bool,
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
    summary_tx: mpsc::Sender<JobsSummary>,
    summary_thread: JoinHandle<()>,
    summary_pending: bool,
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
        let mut registered = HashMap::new();
        for handler in handlers {
            if registered.insert(handler.kind(), handler).is_some() {
                return Err(JobError::Code(ErrorCode::InvalidArgument));
            }
        }
        if config.cpu_limit == 0 {
            return Err(JobError::Code(ErrorCode::InvalidArgument));
        }
        let resources = db.write(|tx| {
            let now = now_ms();
            repo::recover_cancellations(tx, now)?;
            repo::requeue_running(tx, now)?;
            repo::prune(tx, now)?;
            repo::queued_resources(tx)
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
            workers: Workers::new(),
            summary_tx,
            summary_thread,
            summary_pending: false,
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

    fn notify(&mut self, id: JobId, result: WaitResult) {
        if let Some(list) = self.waiters.remove(&id) {
            for tx in list.into_iter().filter_map(|w| w.upgrade()) {
                let _ = tx.send(Ok(result));
            }
        }
    }

    pub(super) fn cancel(&mut self, key: String) -> Result<bool, JobError> {
        let Some(id) = self.db.read(|c| repo::active_id(c, &key))? else {
            return Ok(false);
        };
        if let Some(run) = self.running.get(&id) {
            self.db
                .write(move |tx| repo::request_cancel(tx, id, now_ms()))?;
            run.cancelled.store(true, Ordering::Release);
        } else if self
            .db
            .write(move |tx| repo::cancel_active(tx, id, now_ms()))?
        {
            self.notify(id, WaitResult::Cancelled);
            self.dirty = true;
        } else {
            return Ok(false);
        }
        Ok(true)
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

    pub(super) fn summary(&self) -> Result<JobsSummary, JobError> {
        Ok(self.db.read(|c| repo::summary(c, self.paused))?)
    }

    fn report(&mut self) -> Result<Option<Instant>, JobError> {
        if !self.dirty || self.summary_pending {
            return Ok(None);
        }
        if let Some((_, last)) = self.last_summary {
            if last + SECOND > Instant::now() {
                return Ok(Some(last + SECOND));
            }
        }
        let summary = self.summary()?;
        self.dirty = false;
        if self.last_summary.map(|(s, _)| s) != Some(summary) {
            self.summary_tx
                .send(summary)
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

    // 只在整批事务提交后释放空位、唤醒等待者。数据库失败时保留处理结果以便重试。
    fn finish(&mut self) -> Result<(), JobError> {
        if self.finished.is_empty() {
            return Ok(());
        }
        let changes: Vec<_> = self
            .finished
            .iter()
            .filter_map(|&(id, outcome)| {
                let run = self.running.get(&id)?;
                Some((
                    id,
                    outcome,
                    run.cancelled.load(Ordering::Acquire),
                    run.saw_offline,
                ))
            })
            .collect();
        let stopping = self.stopping.clone();
        let results = self.db.write(move |tx| {
            let now = now_ms();
            let mut results = Vec::new();
            for (id, outcome, cancelled, offline) in changes {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                let terminal = if cancelled {
                    repo::cancel_active(tx, id, now)?;
                    Some(WaitResult::Cancelled)
                } else if offline
                    || matches!(
                        outcome,
                        Ok(JobOutcome::Requeue) | Err(ErrorCode::LibraryOffline)
                    )
                {
                    repo::return_offline(tx, id, now)?;
                    if !offline {
                        repo::defer_requeue(tx, id, now + 1000)?;
                    }
                    None
                } else {
                    match outcome {
                        Ok(_) => {
                            repo::complete(tx, id, now)?;
                            Some(WaitResult::Done)
                        }
                        Err(code) => {
                            let state = repo::fail(tx, id, code, now)?;
                            (state == Some(JobState::Failed)).then_some(WaitResult::Failed)
                        }
                    }
                };
                results.push((id, terminal));
            }
            Ok(results)
        })?;
        for (id, terminal) in results {
            self.running.remove(&id);
            if let Some(result) = terminal {
                self.notify(id, result);
            }
        }
        self.finished.clear();
        self.dirty = true;
        Ok(())
    }

    fn slots(&self) -> Vec<(JobResource, usize)> {
        self.resources
            .iter()
            .filter_map(|&resource| {
                let limit = match resource {
                    JobResource::Cpu => self.config.cpu_limit,
                    JobResource::Db => 1,
                    JobResource::Io(id) if self.volumes.is_online(id) => self.volumes.io_limit(id),
                    JobResource::Io(_) => 0,
                };
                let used = self
                    .running
                    .values()
                    .filter(|r| r.resource == resource)
                    .count();
                let free = limit.saturating_sub(used);
                (free > 0).then_some((resource, free))
            })
            .collect()
    }

    fn dispatch(&mut self) -> Result<Option<Instant>, JobError> {
        if self.refresh_resources {
            self.resources = self.db.write(|tx| {
                repo::wake_requeued(tx)?;
                repo::queued_resources(tx)
            })?;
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
        let stopping = self.stopping.clone();
        let (jobs, due) = self.db.write(move |tx| {
            if stopping.load(Ordering::Acquire) {
                return Ok((Vec::new(), None));
            }
            let now = now_ms();
            let jobs = repo::take_available(tx, &slots, max_priority, now)?;
            // 若有工作交出，完成通知会重新调度；未填满的池仍需按时领取延迟任务。
            let remaining: Vec<_> = slots
                .iter()
                .filter_map(|&(r, n)| {
                    (jobs.iter().filter(|j| j.task.resource == r).count() < n).then_some(r)
                })
                .collect();
            let due = if remaining.is_empty() {
                None
            } else {
                repo::next_due(tx, &remaining, max_priority, now)?
            };
            Ok((jobs, due))
        })?;
        for job in jobs {
            let id = job.id;
            let cancelled = Arc::new(AtomicBool::new(false));
            let context = JobContext {
                id,
                cancelled: cancelled.clone(),
                stopping: self.stopping.clone(),
                db: self.db.clone(),
            };
            let handler = self.handlers.get(job.task.kind.as_str()).cloned();
            self.running.insert(
                id,
                Running {
                    resource: job.task.resource,
                    cancelled,
                    saw_offline: false,
                },
            );
            if let Err(e) = self.workers.submit(
                Work {
                    job,
                    context,
                    handler,
                },
                self.running.len(),
                &self.events,
            ) {
                let _ = self.events.send(Event::Finished(id, Err(e.code())));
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
            Event::Finished(id, result) => self.finished.push((id, result)),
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
                    self.finish()?;
                    for deadline in [self.dispatch()?, self.report()?].into_iter().flatten() {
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
