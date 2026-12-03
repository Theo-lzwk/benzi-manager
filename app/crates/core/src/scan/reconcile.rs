//! 发布开始后，各批独立提交。失败时保留已提交的批次，供下轮扫描对照。
use super::{now, ScanError, Session};
use crate::db::{repo::EditionId, MAX_BATCH_SIZE};

pub(super) fn mark_missing(s: &mut Session<'_>, missing: &[EditionId]) -> Result<(), ScanError> {
    let time = now();
    for group in missing.chunks(MAX_BATCH_SIZE) {
        let ids = group.to_vec();
        let changed = s.db.write(move |tx| {
            let mut update = tx.prepare_cached(
                "UPDATE editions SET status='missing',missing_since=?2,updated_at=?2,error_code=NULL
                 WHERE id=?1 AND status<>'missing'",
            )?;
            let mut changed = 0;
            for id in ids {
                changed += update.execute((id, time))?;
            }
            Ok(changed)
        })?;
        s.summary.stats.editions_missing += changed as i64;
    }
    Ok(())
}
