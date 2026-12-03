use std::sync::atomic::{AtomicU8, Ordering};

const IDLE: u8 = 0;
const RUNNING: u8 = 1;
const STOPPED: u8 = 2;

/// 每个监视器只有一个投递线程。开始回调与停止竞争同一次状态转换，停止无需等待回调完成。
#[derive(Default)]
pub(crate) struct CallbackState(AtomicU8);

impl CallbackState {
    pub(crate) fn run(&self, callback: impl FnOnce()) {
        if self
            .0
            .compare_exchange(IDLE, RUNNING, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            callback();
            let _ = self
                .0
                .compare_exchange(RUNNING, IDLE, Ordering::AcqRel, Ordering::Acquire);
        }
    }

    pub(crate) fn stop(&self) {
        self.0.store(STOPPED, Ordering::Release);
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Acquire) == STOPPED
    }
}
