//! 扫描历史与单项问题记录。

use super::{check_batch, check_path, text_enum, RootId, ScanRunId};
use crate::error::{DbError, ErrorCode};
use rusqlite::{params, Connection, Transaction};

text_enum! {
    /// 扫描模式。
    ScanMode { Full => "full", Incremental => "incremental", Watch => "watch", Verify => "verify" }
}

text_enum! {
    /// 扫描结束状态。
    ScanOutcome { Ok => "ok", Partial => "partial", Failed => "failed", Cancelled => "cancelled" }
}

/// 扫描统计，由扫描器在结束时汇总。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScanStats {
    pub dirs_checked: i64,
    pub dirs_changed: i64,
    pub editions_added: i64,
    pub editions_updated: i64,
    pub editions_missing: i64,
    pub editions_relinked: i64,
    pub issues: i64,
}

/// 在写事务中开始一次扫描。
pub fn start(
    tx: &Transaction<'_>,
    root: RootId,
    mode: ScanMode,
    threads: u32,
    now: i64,
) -> Result<ScanRunId, DbError> {
    Ok(tx.query_row(
        "INSERT INTO scan_runs(root_id,mode,status,threads,started_at)
         VALUES (?1,?2,'running',?3,?4) RETURNING id",
        params![root, mode, threads, now],
        |r| r.get(0),
    )?)
}

/// 在写事务中结束仍在运行的扫描，写入时间和汇总统计。
pub fn finish(
    tx: &Transaction<'_>,
    id: ScanRunId,
    outcome: ScanOutcome,
    finished_at: i64,
    duration_ms: i64,
    stats: ScanStats,
) -> Result<bool, DbError> {
    Ok(tx.execute(
        "UPDATE scan_runs SET status=?2,finished_at=?3,duration_ms=?4,dirs_checked=?5,
         dirs_changed=?6,editions_added=?7,editions_updated=?8,editions_missing=?9,
         editions_relinked=?10,issues=?11 WHERE id=?1 AND status='running'",
        params![
            id,
            outcome,
            finished_at,
            duration_ms,
            stats.dirs_checked,
            stats.dirs_changed,
            stats.editions_added,
            stats.editions_updated,
            stats.editions_missing,
            stats.editions_relinked,
            stats.issues
        ],
    )? != 0)
}

/// 扫描时遇到的单项问题。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScanIssue {
    pub rel_path: String,
    pub code: ErrorCode,
    pub detail: Option<String>,
}

/// 在写事务中为一次扫描追加至多 1,000 条问题。
pub fn append_issues(
    tx: &Transaction<'_>,
    scan: ScanRunId,
    issues: &[ScanIssue],
) -> Result<(), DbError> {
    check_batch(issues)?;
    let mut statement = tx.prepare_cached(
        "INSERT INTO scan_issues(scan_id,rel_path,code,detail) VALUES (?1,?2,?3,?4)",
    )?;
    for issue in issues {
        check_path(&issue.rel_path)?;
        statement.execute(params![scan, issue.rel_path, issue.code, issue.detail])?;
    }
    Ok(())
}

/// 在读连接上按记录顺序列出一次扫描的问题。
pub fn list_issues(conn: &Connection, scan: ScanRunId) -> Result<Vec<ScanIssue>, DbError> {
    let mut stmt =
        conn.prepare("SELECT rel_path,code,detail FROM scan_issues WHERE scan_id=?1 ORDER BY id")?;
    let rows = stmt.query_map([scan], |r| {
        Ok(ScanIssue {
            rel_path: r.get(0)?,
            code: r.get(1)?,
            detail: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
