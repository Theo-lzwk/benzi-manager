//! 可信数据区内先保留完整回滚快照，再从同一快照分别生成两份独立的干净索引。
//! 事务失败、写盘失败或进程退出时，暂存文件不构成发布凭据。
use super::super::{
    allow_close_checkpoint, check_connection_files, check_database_files, database_path, migrate,
    open_sqlite,
    registration::{self, Inspection},
    DATABASE_SUFFIXES,
};
use super::{audit, history, relations, Binding, Choices, Decision, Preview, Projection, Side};
use crate::error::DbError;
use rusqlite::{Connection, OpenFlags, Transaction};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Component, Path, PathBuf},
};

/// 已核对的单库逻辑状态。移动至最终布局后也可用 verify_candidate 复验。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Candidate {
    pub uid: String,
    pub generation: u64,
    pub revision: String,
    pub edition_revision: String,
    pub counts: BTreeMap<String, u64>,
}

/// 可持久化的拆分结果。须与宿主保存的预览和决定共同核验，不能从客户端接受。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Staged {
    pub operation_id: String,
    pub source_revision: String,
    pub backup: Inspection,
    pub retained: Candidate,
    pub moved: Candidate,
    choices: Choices,
}

fn check_directory(path: &Path) -> Result<(), DbError> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(DbError::InvalidArgument("须使用宿主管理的绝对目录"));
    }
    for ancestor in path.ancestors() {
        registration::check_dir(ancestor)?;
    }
    Ok(())
}

fn operation_dir(data: &Path, preview: &Preview) -> Result<PathBuf, DbError> {
    check_directory(data)?;
    let id = &preview.0.operation_id;
    if !registration::is_id(id) {
        return Err(DbError::InvalidArgument("拆分操作号无效"));
    }
    Ok(data.join(id))
}

fn read_only(dir: &Path) -> Result<Connection, DbError> {
    check_directory(dir)?;
    let db = open_sqlite(&dir.join("library.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF")?;
    Ok(db)
}

fn rollback(dir: &Path, backup: &Inspection) -> Result<Connection, DbError> {
    registration::verify_snapshot(dir, backup)?;
    let id = backup
        .snapshot_id
        .as_deref()
        .ok_or(DbError::BackupIncomplete)?;
    read_only(&registration::snapshot_dir(dir, id, false)?)
}

pub(in crate::db) fn record(
    db: &Connection,
    uid: &str,
    generation: u64,
) -> Result<Candidate, DbError> {
    let actual = audit::inspect(db)?;
    if actual.uid != uid || generation == 0 || !audit::generation_matches(db, generation)? {
        return Err(DbError::Conflict("暂存库身份或代次不正确"));
    }
    // 候选库在发布前必须是独立且已压实的单文件。行摘要不能发现多余尾页或空闲页。
    let path = Path::new(db.path().ok_or(DbError::BackupIncomplete)?);
    let compact: bool = db.query_row(
        "SELECT freelist_count=0 AND page_count*page_size=?1
         FROM pragma_freelist_count(),pragma_page_count(),pragma_page_size()",
        [fs::metadata(path)?.len()],
        |row| row.get(0),
    )?;
    if !compact || db.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))? != "delete" {
        return Err(DbError::Conflict("暂存库包含未清理的页面或日志"));
    }
    Ok(Candidate {
        uid: actual.uid,
        generation,
        revision: actual.revision,
        edition_revision: actual.edition_revision,
        counts: actual.counts,
    })
}

/// 发布前在已关闭的暂存库或最终布局中重新核对内容，不打开业务写连接。
pub fn verify_candidate(dir: &Path, expected: &Candidate) -> Result<(), DbError> {
    let db = read_only(dir)?;
    let tx = db.unchecked_transaction()?;
    if &record(&tx, &expected.uid, expected.generation)? != expected {
        return Err(DbError::Conflict("暂存库完整性或内容修订不一致"));
    }
    tx.commit()?;
    Ok(())
}

fn reset_meta(tx: &Transaction<'_>, generation: u64, side: Side) -> Result<(), DbError> {
    // 只保留建库信息与仍有效的索引格式。取消本词典版本的自动重建，防止恢复旧决定。
    tx.execute(
        "DELETE FROM meta WHERE key NOT IN ('db_uuid','created_at','created_by_version','search_fold_version')
          AND NOT (?1 AND key='suggest.alias_rev')",
        [side == Side::Retained],
    )?;
    tx.execute(
        "INSERT INTO meta VALUES('data_generation',?1)",
        [generation.to_string()],
    )?;
    crate::suggestions::record_cancelled_rebuild(tx)
}

// 写事务中途失败时，先让 SQLite 关闭，再清除本次专用目录中的未净化副本。
// 若路径或链接校验失败，交给宿主隔离，不能沿外部路径清理。
struct Pending<'a>(Option<&'a Path>);

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        let Some(path) = self.0 else { return };
        let Some(dir) = path.parent() else { return };
        if check_directory(dir).is_err() || check_database_files(path).is_err() {
            return;
        }
        for suffix in DATABASE_SUFFIXES {
            let _ = fs::remove_file(database_path(path, suffix));
        }
        let _ = fs::remove_dir(dir);
    }
}

// 以独占新目录暂存。原始页与可能含敏感值的回滚日志不能进入候选的主库文件。
pub(super) fn build(
    src: &Connection,
    dir: &Path,
    uid: &str,
    generation: u64,
    side: Side,
    transform: impl FnOnce(&Transaction<'_>) -> Result<(), DbError>,
) -> Result<Candidate, DbError> {
    check_directory(
        dir.parent()
            .ok_or(DbError::InvalidArgument("无效暂存父目录"))?,
    )?;
    fs::create_dir(dir)?;
    check_directory(dir)?;
    let pending = dir.join("pending.db");
    File::create_new(&pending)?;
    let mut pending_guard = Pending(Some(&pending));
    migrate::snapshot(src, &pending)?;
    let mut db = open_sqlite(&pending, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;
         PRAGMA secure_delete=ON; PRAGMA foreign_keys=OFF; PRAGMA temp_store=MEMORY;",
    )?;
    let tx = db.transaction()?;
    transform(&tx)?;
    reset_meta(&tx, generation, side)?;
    registration::check_integrity(&tx)?;
    check_connection_files(&tx)?;
    tx.commit()?;
    db.execute_batch("PRAGMA foreign_keys=ON; VACUUM;")?;
    check_connection_files(&db)?;
    let candidate = record(&db, uid, generation)?;
    allow_close_checkpoint(&db)?;
    db.close().map_err(|(_, err)| DbError::from(err))?;
    check_directory(dir)?;
    check_database_files(&pending)?;
    File::options().write(true).open(&pending)?.sync_all()?;
    let target = dir.join("library.db");
    if target.try_exists()? || fs::read_dir(dir)?.count() != 1 {
        return Err(DbError::Conflict("暂存目录内出现其他文件"));
    }
    fs::rename(&pending, &target)?;
    pending_guard.0 = None;
    verify_candidate(dir, &candidate)?;
    Ok(candidate)
}

fn validate(
    src: &Connection,
    binding: &Binding,
    preview: &Preview,
    decisions: &[Decision],
) -> Result<Choices, DbError> {
    check_connection_files(src)?;
    let tx = src.unchecked_transaction()?;
    let split = preview.recheck(&tx, binding)?;
    let choices = preview.choices(decisions)?;
    relations::check(&tx, &split, &choices)?;
    tx.commit()?;
    Ok(choices)
}

/// 宿主冻结所有写入后调用。data 必须是已预检且不与内容树相交的内部操作目录。
/// 成功后 `data/<操作号>/` 下的 retained 与 moved 各含一个独立的 library.db；
/// registration-snapshots 为内部回滚材料，绝不能交给新库。失败时原库仍然有效。
pub fn stage(
    src: &Connection,
    binding: &Binding,
    preview: &Preview,
    decisions: &[Decision],
    data: &Path,
) -> Result<Staged, DbError> {
    let choices = validate(src, binding, preview, decisions)?;
    let dir = operation_dir(data, preview)?;
    fs::create_dir(&dir)?;
    check_directory(&dir)?;
    // snapshot 在实际卷上为快照、两份索引及事务开销预留空间，包含已提交 WAL。
    let backup = registration::snapshot(src, &dir)?;
    let original = rollback(&dir, &backup)?;
    let tx = original.unchecked_transaction()?;
    let split = preview.recheck(&tx, binding)?;
    let write = |side: Side, expected: &Projection| {
        build(
            &tx,
            &dir.join(side.directory()),
            &expected.uid,
            expected.generation,
            side,
            |db| {
                // 先判断依赖旧目标的撤销关系，最后移除版本和根，避免级联掩盖冲突。
                history::apply(db, &split, side, &choices)?;
                relations::apply(db, &split, side, &choices)?;
                split.apply(db, side, &choices)
            },
        )
    };
    let retained = write(Side::Retained, &preview.0.retained)?;
    let moved = write(Side::Moved, &preview.0.moved)?;
    tx.commit()?;
    drop(original);
    let result = Staged {
        operation_id: preview.0.operation_id.clone(),
        source_revision: preview.0.source_revision.clone(),
        backup,
        retained,
        moved,
        choices,
    };
    verify(src, binding, preview, decisions, data, &result)?;
    Ok(result)
}

/// 重启或发布前从宿主保存的原件和决定出发，复核原库、回滚快照与两侧完整归属。
pub fn verify(
    src: &Connection,
    binding: &Binding,
    preview: &Preview,
    decisions: &[Decision],
    data: &Path,
    staged: &Staged,
) -> Result<(), DbError> {
    let choices = validate(src, binding, preview, decisions)?;
    if staged.operation_id != preview.0.operation_id
        || staged.source_revision != preview.0.source_revision
        || staged.choices != choices
    {
        return Err(DbError::Conflict("拆分结果与确认内容不一致"));
    }
    let dir = operation_dir(data, preview)?;
    let original = rollback(&dir, &staged.backup)?;
    let tx = original.unchecked_transaction()?;
    let split = preview.recheck(&tx, binding)?;
    for (side, projected, candidate) in [
        (Side::Retained, &preview.0.retained, &staged.retained),
        (Side::Moved, &preview.0.moved, &staged.moved),
    ] {
        let db = read_only(&dir.join(side.directory()))?;
        let view = db.unchecked_transaction()?;
        if record(&view, &projected.uid, projected.generation)? != *candidate {
            return Err(DbError::Conflict("拆分副本已变化"));
        }
        split.verify(&tx, &view, side, &choices)?;
        relations::verify(&tx, &view, &split, side, &choices)?;
        history::verify(&tx, &view, &split, side, &choices)?;
        view.commit()?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_candidate_transaction_removes_pending_pages_only() {
        let source = tempfile::tempdir().unwrap();
        let db = crate::db::LibraryDb::open(source.path()).unwrap();
        let temporary = tempfile::tempdir().unwrap();
        let dir = temporary.path().join("未发布");
        db.read(|src| {
            let uid = registration::identity(src)?;
            let revision = audit::inspect(src)?.revision;
            let result = build(src, &dir, &uid, 2, Side::Retained, |tx| {
                tx.execute("DELETE FROM smart_collections", [])?;
                Err(DbError::Conflict("合成失败"))
            });
            assert!(matches!(result, Err(DbError::Conflict("合成失败"))));
            assert_eq!(revision, audit::inspect(src)?.revision);
            assert!(!dir.exists());
            Ok(())
        })
        .unwrap();
    }
}
