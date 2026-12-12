use super::{now_ms, repo, DbError, Instant, JobPhase, JobsSummary, LibraryDb, PhaseProgress};
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct Batches {
    last_idle: [i64; JobPhase::ALL.len()],
    last_idle_at: [Instant; JobPhase::ALL.len()],
    busy_since: [Option<Instant>; JobPhase::ALL.len()],
}

impl Batches {
    pub(super) fn new() -> Self {
        Self {
            last_idle: [now_ms(); JobPhase::ALL.len()],
            last_idle_at: [Instant::now(); JobPhase::ALL.len()],
            busy_since: [None; JobPhase::ALL.len()],
        }
    }

    pub(super) fn summary(
        &mut self,
        db: &LibraryDb,
        paused: bool,
        cover_relabels: &AtomicU64,
    ) -> Result<JobsSummary, DbError> {
        let observed = now_ms();
        let at = Instant::now();
        let (summary, phases) =
            db.read(|conn| repo::phase_snapshot(conn, paused, &self.last_idle))?;
        for stats in phases {
            let phase = stats.progress;
            let index = phase.phase as usize;
            if phase.busy() {
                self.busy_since[index].get_or_insert(at);
                continue;
            }

            let busy_since = self.busy_since[index].take();
            let completed = busy_since.is_some() || phase.done + phase.failed > 0;
            let relabels = if phase.phase == JobPhase::Fingerprint {
                cover_relabels.swap(0, Ordering::Relaxed)
            } else {
                0
            };
            if completed || relabels > 0 {
                let elapsed = stats.elapsed().unwrap_or_else(|| {
                    let started = busy_since.unwrap_or(self.last_idle_at[index]);
                    at.saturating_duration_since(started).as_secs_f64()
                });
                log_batch(phase, elapsed, relabels);
            }
            self.last_idle[index] = observed;
            self.last_idle_at[index] = at;
        }
        Ok(summary)
    }
}

fn log_batch(phase: PhaseProgress, elapsed: f64, relabels: u64) {
    let rate = (phase.done + phase.failed) as f64 / elapsed.max(0.001);
    let relabels = if phase.phase == JobPhase::Fingerprint {
        format!(" 改标签={relabels}")
    } else {
        String::new()
    };
    log::info!(
        "批次结束 阶段={} 完成={} 失败={} 用时={elapsed:.3}s 速率={rate:.1}个/秒{relabels}",
        phase.phase.as_str(),
        phase.done,
        phase.failed,
    );
}
