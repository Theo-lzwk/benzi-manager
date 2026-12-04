use notify::Event;
use std::{
    collections::VecDeque,
    mem,
    sync::{mpsc, Arc, Mutex, PoisonError},
    time::Duration,
};

pub(super) const MAX_BACKLOG: usize = 100_000;

#[derive(Default)]
struct Backlog {
    events: VecDeque<Event>,
    overflowed: bool,
    terminated: bool,
}

pub(super) enum Notification {
    Event(Event),
    Overflow,
    Terminated,
}

pub(super) struct InboxSender {
    backlog: Arc<Mutex<Backlog>>,
    wake: mpsc::SyncSender<()>,
}

impl InboxSender {
    pub(super) fn send(&self, event: notify::Result<Event>) {
        let mut backlog = self.backlog.lock().unwrap_or_else(PoisonError::into_inner);
        if backlog.terminated {
            return;
        }
        let was_empty = backlog.events.is_empty();
        match event {
            Err(_) => backlog.terminated = true,
            Ok(_) if backlog.overflowed => return,
            Ok(_) if backlog.events.len() == MAX_BACKLOG => backlog.overflowed = true,
            Ok(event) => backlog.events.push_back(event),
        }
        drop(backlog);
        // 队列从空变为非空时唤醒工作线程，积压期间无需逐条发送唤醒信号。
        if was_empty {
            let _ = self.wake.try_send(());
        }
    }
}

pub(super) struct Inbox {
    backlog: Arc<Mutex<Backlog>>,
    wake: mpsc::Receiver<()>,
}

impl Inbox {
    pub(super) fn channel() -> (InboxSender, Self) {
        let backlog = Arc::new(Mutex::new(Backlog::default()));
        let (wake_tx, wake_rx) = mpsc::sync_channel(1);
        (
            InboxSender {
                backlog: Arc::clone(&backlog),
                wake: wake_tx,
            },
            Self {
                backlog,
                wake: wake_rx,
            },
        )
    }

    pub(super) fn pop(&self) -> Option<Notification> {
        let mut backlog = self.backlog.lock().unwrap_or_else(PoisonError::into_inner);
        if backlog.overflowed {
            // 摘下整段积压，在锁外释放，回调可继续接收新的通知。
            let discarded = mem::take(&mut *backlog);
            drop(backlog);
            return Some(if discarded.terminated {
                Notification::Terminated
            } else {
                Notification::Overflow
            });
        }
        match backlog.events.pop_front() {
            Some(event) if event.need_rescan() => Some(Notification::Overflow),
            Some(event) => Some(Notification::Event(event)),
            None if backlog.terminated => Some(Notification::Terminated),
            None => None,
        }
    }

    pub(super) fn wait(&self, timeout: Duration) -> Result<(), mpsc::RecvTimeoutError> {
        self.wake.recv_timeout(timeout)
    }
}
