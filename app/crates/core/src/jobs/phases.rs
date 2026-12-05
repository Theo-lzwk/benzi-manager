use super::{now_ms, repo, DbError, Instant, JobPhase, JobsSummary, LibraryDb, PhaseProgress};

pub(super) struct Batches {
    last_idle: [i64; 6],
    last_idle_at: [Instant; 6],
    busy_since: [Option<Instant>; 6],
    relabels: u64,
}

impl Batches {
    pub(super) fn new() -> Self {
        Self {
            last_idle: [now_ms(); 6],
            last_idle_at: [Instant::now(); 6],
            busy_since: [None; 6],
            relabels: 0,
        }
    }

    pub(super) fn summary(
        &mut self,
        db: &LibraryDb,
        paused: bool,
        relabels: &std::sync::atomic::AtomicU64,
    ) -> Result<JobsSummary, DbError> {
        let observed = now_ms();
        let at = Instant::now();
        let (summary, phases) =
            db.read(|conn| repo::phase_snapshot(conn, paused, &self.last_idle))?;
        self.relabels += relabels.swap(0, std::sync::atomic::Ordering::Relaxed);
        let fingerprint = &phases[JobPhase::Fingerprint as usize];
        let fingerprint_busy = fingerprint.progress.busy();
        let fingerprint_elapsed = fingerprint.elapsed();
        for stats in phases {
            let phase = stats.progress;
            let index = phase.phase as usize;
            if phase.busy() {
                self.busy_since[index].get_or_insert(at);
                continue;
            }

            let busy_since = self.busy_since[index].take();
            let completed = busy_since.is_some() || phase.done + phase.failed > 0;
            // 封面先处理完时，把后续指纹阶段产生的改标签数记在该批指纹结束时。
            let relabels = if phase.phase == JobPhase::Cover && (completed || !fingerprint_busy) {
                std::mem::take(&mut self.relabels)
            } else {
                0
            };
            if completed || relabels > 0 {
                let elapsed = stats
                    .elapsed()
                    .or(if relabels > 0 {
                        fingerprint_elapsed
                    } else {
                        None
                    })
                    .unwrap_or_else(|| {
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
    let relabels = if phase.phase == JobPhase::Cover {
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
