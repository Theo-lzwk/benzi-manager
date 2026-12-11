//! 持久后台任务调度。每个主库由一个调度器负责，卷监视器在状态改变后调用 wake。

mod dispatch;
mod phases;
pub use crate::db::repo::{
    jobs::{
        Job, JobKind, JobPhase, JobResource, JobTarget, JobsSummary, NewJob as JobSpec,
        PhaseProgress,
    },
    JobId, VolumeId,
};
use crate::{
    db::{repo::jobs as repo, LibraryDb},
    error::{DbError, ErrorCode},
};
use dispatch::{Dispatcher, Event};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
use thiserror::Error;

pub(crate) fn now_ms() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

/// 任务处理器或调度器报告的错误。
#[derive(Debug, Error)]
pub enum JobError {
    #[error(transparent)]
    Database(#[from] DbError),
    #[error("后台任务错误：{}", .0.as_str())]
    Code(ErrorCode),
    #[error("无法创建工作线程")]
    Thread(#[from] std::io::Error),
}

impl JobError {
    /// 返回可持久化的稳定错误码。
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Database(e) => e.code(),
            Self::Code(code) => *code,
            Self::Thread(_) => ErrorCode::Internal,
        }
    }
}

/// 一次处理的结果。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobOutcome {
    Done,
    Requeue,
    /// 资源暂被占用，稍后重试，保留原有错误与尝试次数。
    Busy,
}

/// 等待一个任务的终态，超时仅结束本次等待。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WaitResult {
    Done,
    Failed,
    Cancelled,
    Timeout,
}

/// 按持久化类型注册的工作线程处理器。
pub trait JobHandler: Send + Sync {
    /// 返回 S002 §1.5 的类型名。
    fn kind(&self) -> &'static str;
    /// 执行一次；长任务定期检查取消并写入断点。
    fn run(&self, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError>;
}

/// 卷监视器提供的在线状态和并发配置。
pub trait VolumeState: Send + Sync {
    /// 当前是否可以访问卷。
    fn is_online(&self, volume_id: VolumeId) -> bool;
    /// 卷每次切换在线状态时递增，用于识别两次观察之间的断线重连。
    fn generation(&self, volume_id: VolumeId) -> u64;
    /// 返回此卷的读盘并发上限，零表示暂不领取。
    fn io_limit(&self, volume_id: VolumeId) -> usize;
}

/// 根据卷的寻道惩罚返回默认并发数。
pub fn default_io_limit(seek_penalty: Option<bool>) -> usize {
    match seek_penalty {
        Some(false) => 8,
        Some(true) => 2,
        None => 4,
    }
}

/// 工作线程可观察的取消信号与持久化检查点。
pub struct JobContext {
    db: Arc<LibraryDb>,
    id: JobId,
    cancelled: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    cover_relabels: Arc<AtomicU64>,
}

impl JobContext {
    /// 用户取消或调度器关闭时返回真。
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire) || self.stopping.load(Ordering::Acquire)
    }
    /// 供接受原子取消标记的扫描器观察。停止调度时也会设置该标记。
    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancelled
    }

    /// 在写线程开启事务前检查取消；开启后完成事务，即使随后收到取消。
    pub fn write_unless_cancelled<R: Send + 'static>(
        &self,
        write: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<R, DbError> + Send + 'static,
    ) -> Result<R, JobError> {
        let id = self.id;
        let cancelled = self.cancelled.clone();
        let stopping = self.stopping.clone();
        self.db
            .write_if(
                move |conn| {
                    // 持久取消可能已提交，而调度线程还没来得及更新取消标记。
                    let active = repo::get(conn, id)?.is_some_and(|job| {
                        job.state == repo::JobState::Running
                            && job.last_error != Some(ErrorCode::Cancelled)
                    });
                    Ok(active
                        && !cancelled.load(Ordering::Acquire)
                        && !stopping.load(Ordering::Acquire))
                },
                write,
            )?
            .ok_or(JobError::Code(ErrorCode::Cancelled))
    }

    /// 记录一次已经提交的封面或封面失败标记更新。
    pub fn record_cover_relabel(&self) {
        self.cover_relabels.fetch_add(1, Ordering::Relaxed);
    }

    /// 提交 JSON 检查点；停止后禁止旧处理器覆盖新一轮执行的断点。
    pub fn save_checkpoint(&self, checkpoint: Value) -> Result<(), JobError> {
        let id = self.id;
        let stopping = self.stopping.clone();
        let saved = self.db.write(move |tx| {
            if stopping.load(Ordering::Acquire) {
                return Ok(false);
            }
            repo::set_checkpoint(tx, id, Some(&checkpoint), now_ms())
        })?;
        if saved {
            Ok(())
        } else {
            Err(JobError::Code(ErrorCode::Cancelled))
        }
    }
}

/// CPU 池大小和跨资源的封面任务上限；数据库池固定为一个工作线程。
pub struct SchedulerConfig {
    pub cpu_limit: usize,
    pub cover_limit: usize,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        let cpus = thread::available_parallelism().map_or(1, usize::from);
        Self {
            cpu_limit: cpus.saturating_sub(2).max(1),
            cover_limit: cpus.saturating_sub(2).max(1),
        }
    }
}

type Reply<T> = mpsc::Sender<Result<T, JobError>>;
type Callback = Box<dyn Fn(JobsSummary) + Send + Sync>;

/// 一个主库的后台调度器。最后释放句柄时发出关闭信号。
pub struct Scheduler {
    events: mpsc::Sender<Event>,
    stopping: Arc<AtomicBool>,
    exited: std::sync::Mutex<Option<mpsc::Receiver<()>>>,
}

impl Scheduler {
    /// 恢复上一次运行的断点，清理历史记录，然后开始调度。
    pub fn start(
        db: impl Into<Arc<LibraryDb>>,
        handlers: Vec<Arc<dyn JobHandler>>,
        volumes: Arc<dyn VolumeState>,
        config: SchedulerConfig,
        on_summary: Callback,
    ) -> Result<Self, JobError> {
        let (events, inbox) = mpsc::channel();
        let (exit, exited) = mpsc::channel();
        let stopping = Arc::new(AtomicBool::new(false));
        let actor = Dispatcher::new(
            db.into(),
            handlers,
            volumes,
            config,
            events.clone(),
            stopping.clone(),
            on_summary,
        )?;
        thread::Builder::new()
            .name("benzi-jobs".into())
            .spawn(move || {
                actor.run(inbox);
                let _ = exit.send(());
            })?;
        Ok(Self {
            events,
            stopping,
            exited: std::sync::Mutex::new(Some(exited)),
        })
    }

    fn post(&self, action: impl FnOnce(&mut Dispatcher) + Send + 'static) -> Result<(), JobError> {
        self.events
            .send(Event::Call(Box::new(action)))
            .map_err(|_| JobError::Code(ErrorCode::Cancelled))
    }

    fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Dispatcher) -> Result<T, JobError> + Send + 'static,
    ) -> Result<T, JobError> {
        let (tx, rx) = mpsc::channel();
        self.post(move |actor| {
            let _ = tx.send(f(actor));
        })?;
        rx.recv()
            .map_err(|_| JobError::Code(ErrorCode::Cancelled))?
    }

    /// 入队并返回持久 ID，活跃的同键任务按较高优先级合并。
    pub fn enqueue(&self, spec: JobSpec) -> Result<JobId, JobError> {
        self.call(move |a| a.enqueue(spec))
    }

    /// 在一个事务内批量入队，一条失败则整批回滚。
    pub fn enqueue_many(&self, specs: Vec<JobSpec>) -> Result<(), JobError> {
        self.call(move |a| a.enqueue_many(specs))
    }

    /// 登记等待者并入队；包括排队登记时间在内，最多等待 timeout。
    pub fn enqueue_and_wait(
        &self,
        spec: JobSpec,
        timeout: Duration,
    ) -> Result<WaitResult, JobError> {
        let (tx, rx) = mpsc::channel();
        let waiter = Arc::new(tx);
        let weak = Arc::downgrade(&waiter);
        self.post(move |a| a.enqueue_waiter(spec, weak))?;
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop(waiter);
                let _ = self.post(|a| a.prune_waiters());
                Ok(WaitResult::Timeout)
            }
            Err(_) => Err(JobError::Code(ErrorCode::Cancelled)),
        }
    }

    /// 更新指定封面类型的可见集合与排队优先级。
    pub fn set_visible(&self, kind: &str, target_ids: &[i64]) -> Result<(), JobError> {
        let kind = kind.to_owned();
        let ids = target_ids.to_vec();
        self.call(move |a| a.set_visible(kind, ids))
    }

    /// 取消排队任务，或通知工作线程在本次处理结束时取消。
    pub fn cancel(&self, dedupe_key: &str) -> Result<bool, JobError> {
        let key = dedupe_key.to_owned();
        self.call(move |a| a.cancel(key))
    }

    /// 按任务 ID 请求取消，包括没有去重键的历史任务。
    pub fn cancel_id(&self, id: JobId) -> Result<bool, JobError> {
        self.call(move |a| a.cancel_id(id))
    }

    /// 调整 CPU 任务并发；已经运行的任务继续执行。
    pub fn set_cpu_limit(&self, limit: usize) -> Result<(), JobError> {
        self.call(move |a| {
            a.set_cpu_limit(limit);
            Ok(())
        })
    }

    /// 调整所有卷合计的封面任务并发；已经运行的任务继续执行。
    pub fn set_cover_limit(&self, limit: usize) -> Result<(), JobError> {
        self.call(move |a| {
            a.set_cover_limit(limit);
            Ok(())
        })
    }

    /// 暂停或恢复领取；已经运行的任务继续执行。
    pub fn set_paused(&self, paused: bool) {
        let _ = self.call(move |a| {
            a.paused = paused;
            a.dirty = true;
            Ok(())
        });
    }

    /// 阅读器心跳续期 30 秒，关闭时立即恢复低优先级任务。
    pub fn set_reader_active(&self, active: bool) {
        let _ = self.call(move |a| {
            a.reader_until = active.then(|| Instant::now() + Duration::from_secs(30));
            Ok(())
        });
    }

    /// 卷上线或外部写入任务后重新发现资源并尝试领取。
    pub fn wake(&self) {
        let _ = self.post(|a| {
            a.refresh_resources = true;
            a.dirty = true;
        });
    }

    /// 查询持久队列的实时统计和手动暂停状态。
    pub fn summary(&self) -> Result<JobsSummary, JobError> {
        self.call(|a| a.summary())
    }

    /// 发出协作式取消，最多等待 timeout。未完成任务保留到下次启动。
    pub fn shutdown(&self, timeout: Duration) -> Result<(), JobError> {
        self.stop();
        let Some(exited) = self
            .exited
            .lock()
            .map_err(|_| JobError::Code(ErrorCode::Internal))?
            .take()
        else {
            return Ok(());
        };
        exited.recv_timeout(timeout).map_err(|e| {
            JobError::Code(match e {
                mpsc::RecvTimeoutError::Timeout => ErrorCode::Timeout,
                mpsc::RecvTimeoutError::Disconnected => ErrorCode::Internal,
            })
        })
    }

    fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        let _ = self.events.send(Event::Wake);
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.stop();
    }
}
