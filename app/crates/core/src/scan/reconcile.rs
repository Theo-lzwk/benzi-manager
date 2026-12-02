//! 失效与重新关联跨越多个写批次，取消时用写连接私有的临时表恢复原位置。
use super::{
    ingest::{write_items, Item},
    now, root_available, ScanError, ScanOutcome, Session,
};
use crate::{
    db::{repo::EditionId, MAX_BATCH_SIZE},
    error::DbError,
};
use rusqlite::Transaction;

const SAVE:&str="INSERT OR IGNORE INTO scan_original
    SELECT id,root_id,dir_id,rel_path,name,size_bytes,mtime_ns,page_count,status,
    missing_since,error_code,seen_scan_id,updated_at,format,fp,fp_algo,fp_at FROM editions WHERE id=?1";

pub(super) fn remember(tx: &Transaction<'_>, id: EditionId) -> Result<(), DbError> {
    tx.prepare_cached(SAVE)?.execute([id])?;
    Ok(())
}

pub(super) fn publish(
    s: &mut Session<'_>,
    missing: &[EditionId],
    added: Vec<Item>,
) -> Result<(), ScanError> {
    if missing.is_empty() && added.is_empty() {
        return Ok(());
    }
    s.db.write(|tx|Ok(tx.execute_batch("DROP TABLE IF EXISTS temp.scan_original;
        CREATE TEMP TABLE scan_original(id INTEGER PRIMARY KEY,root_id,dir_id,rel_path,name,size_bytes,mtime_ns,
        page_count,status,missing_since,error_code,seen_scan_id,updated_at,format,fp,fp_algo,fp_at)")?))?;
    let result = (|| {
        let time = now();
        for group in missing.chunks(MAX_BATCH_SIZE) {
            if s.cancelled() {
                break;
            }
            let group = group.to_vec();
            s.db.write(move|tx|{
                let mut update=tx.prepare_cached("UPDATE editions SET status='missing',missing_since=?2,updated_at=?2,error_code=NULL WHERE id=?1 AND status<>'missing'")?;
                for id in group{remember(tx,id)?;update.execute((id,time))?;}
                Ok(())
            })?;
        }
        write_items(s, added, true)?;
        root_available(s.req)?;
        Ok::<_, ScanError>(())
    })();
    if result.is_err() || s.cancelled() {
        // 各批独立恢复位置列。用户数据、后台指纹和已写入的新作品都保留。
        loop {
            let n=s.db.write(|tx|{
                let mut q=tx.prepare("SELECT id FROM scan_original LIMIT ?1")?;
                let ids=q.query_map([MAX_BATCH_SIZE],|r|r.get::<_,EditionId>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
                let mut restore=tx.prepare_cached("UPDATE editions SET (root_id,dir_id,rel_path,name,size_bytes,mtime_ns,page_count,status,
                    missing_since,error_code,seen_scan_id,updated_at,format,fp,fp_algo,fp_at)=(SELECT root_id,dir_id,rel_path,name,size_bytes,mtime_ns,page_count,status,
                    missing_since,error_code,seen_scan_id,updated_at,format,fp,fp_algo,fp_at FROM scan_original WHERE id=?1) WHERE id=?1")?;
                let mut forget=tx.prepare_cached("DELETE FROM scan_original WHERE id=?1")?;
                for id in &ids {restore.execute([id])?;forget.execute([id])?;}
                Ok(ids.len())
            })?;
            if n < MAX_BATCH_SIZE {
                break;
            }
        }
        let scan = s.summary.scan_id;
        s.db.write(move |tx| {
            tx.execute(
                "DELETE FROM scan_issues WHERE scan_id=?1 AND code='conflict'",
                [scan],
            )?;
            Ok(())
        })?;
        s.summary.stats.editions_relinked = 0;
        if s.cancelled() {
            s.summary.status = ScanOutcome::Cancelled;
        }
    } else {
        s.summary.stats.editions_missing += missing.len() as i64;
    }
    s.db.write(|tx| Ok(tx.execute_batch("DROP TABLE temp.scan_original")?))?;
    result
}
