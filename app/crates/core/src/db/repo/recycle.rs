//! 版本回收。所有检查和索引变更都在同一写事务内完成。
use super::{EditionId, WorkId};
use crate::error::{DbError, ErrorCode};
use benzi_platform::{recycle::Recycle, volume_path};
use rusqlite::{Connection, OptionalExtension, Transaction};
use std::{io, path::PathBuf};

const INVALID: DbError = DbError::Recycle(ErrorCode::InvalidArgument, "版本状态或路径无效");
const OFFLINE: DbError = DbError::Recycle(ErrorCode::RootOffline, "根目录离线");

fn folded(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// 根据登记的卷序列号实时解析挂载点，回收成功返回作品 ID 和作品是否已移除。
pub fn trash(
    tx: &Transaction<'_>,
    id: EditionId,
    mount_for: impl FnOnce(u32) -> Option<PathBuf>,
    bin: &dyn Recycle,
) -> Result<(WorkId, bool), DbError> {
    let (work, root, target) = checked_target(tx, id, mount_for)?;
    // 先执行可能失败的 SQL，回收失败由写线程回滚，成功后只需提交。
    finish_trash(tx, id, bin, work, root, target)
}

pub(crate) fn checked_target(
    tx: &Connection,
    id: EditionId,
    mount_for: impl FnOnce(u32) -> Option<PathBuf>,
) -> Result<(WorkId, PathBuf, PathBuf), DbError> {
    let (work, serial, root_rel, rel, folder, ok, enabled) = tx
        .query_row(
            "SELECT e.work_id,v.serial,r.rel_path,e.rel_path,e.format='folder',e.status='ok',r.enabled
             FROM editions e JOIN roots r ON e.root_id=r.id JOIN volumes v ON r.volume_id=v.id
             WHERE e.id=?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, WorkId>(0)?,
                    row.get::<_, u32>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, bool>(4)?,
                    row.get::<_, bool>(5)?,
                    row.get::<_, bool>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or(DbError::NotFound)?;
    if !ok || rel.is_empty() {
        return Err(INVALID);
    }
    let mount = mount_for(serial).filter(|_| enabled).ok_or(OFFLINE)?;
    let root = volume_path(&mount, &root_rel).map_err(|_| INVALID)?;
    if !root.is_dir() {
        return Err(OFFLINE);
    }
    let target = volume_path(&root, &rel).map_err(|_| INVALID)?;
    // 拒绝路径中任意一级的重解析点，避免把链接指向的另一个版本送入回收站。
    for path in target.ancestors().take_while(|p| p.parent().is_some()) {
        let meta = path.symlink_metadata().map_err(|_| INVALID)?;
        #[cfg(windows)]
        if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0 {
            return Err(INVALID);
        }
        if meta.is_symlink() {
            return Err(INVALID);
        }
    }
    let root = root.canonicalize().map_err(|_| OFFLINE)?;
    let target = target.canonicalize().map_err(|_| INVALID)?;
    if !root.is_dir()
        || !root.starts_with(mount.canonicalize().map_err(|_| OFFLINE)?)
        || target == root
        || !target.starts_with(&root)
        || (folder && !target.is_dir())
        || (!folder && !target.is_file())
    {
        return Err(INVALID);
    }
    if folder {
        let prefix = folded(&format!("{root_rel}/{rel}/"));
        // 即使索引中存在重叠的登记根，也不能连同空根目录一起回收。
        let mut roots = tx.prepare(
            "SELECT r.rel_path FROM roots r JOIN volumes v ON v.id=r.volume_id
             WHERE v.serial=?1",
        )?;
        for other in roots.query_map([serial], |row| row.get::<_, String>(0))? {
            if folded(&format!("{}/", other?))
                .trim_start_matches('/')
                .starts_with(prefix.trim_start_matches('/'))
            {
                return Err(INVALID);
            }
        }
        let mut stmt = tx.prepare(
            "SELECT r.rel_path,e.rel_path FROM editions e
            JOIN roots r ON r.id=e.root_id JOIN volumes v ON v.id=r.volume_id
            WHERE v.serial=?1 AND e.id<>?2",
        )?;
        let mut rows = stmt.query(rusqlite::params![serial, id])?;
        while let Some(row) = rows.next()? {
            let other = format!("{}/{}/", row.get::<_, String>(0)?, row.get::<_, String>(1)?);
            if folded(&other)
                .trim_start_matches('/')
                .starts_with(prefix.trim_start_matches('/'))
            {
                return Err(DbError::Recycle(
                    ErrorCode::InvalidArgument,
                    "这个文件夹里还有其他作品",
                ));
            }
        }
    }
    Ok((work, root, target))
}
fn finish_trash(
    tx: &Transaction<'_>,
    id: EditionId,
    bin: &dyn Recycle,
    work: WorkId,
    root: PathBuf,
    target: PathBuf,
) -> Result<(WorkId, bool), DbError> {
    tx.execute("DELETE FROM editions WHERE id=?1", [id])?;
    let removed = tx.execute(
        "DELETE FROM works WHERE id=?1 AND NOT EXISTS
        (SELECT 1 FROM editions WHERE work_id=?1)",
        [work],
    )? != 0;
    if let Err(e) = bin.recycle(&target) {
        let status = e.raw_os_error().unwrap_or_default() as u32;
        if matches!(target.symlink_metadata(),Err(err) if err.kind()==io::ErrorKind::NotFound)
            && root.is_dir()
        {
            log::warn!("回收返回失败但原路径已不存在，按成功更新索引，状态码 0x{status:08X}");
            return Ok((work, removed));
        }
        return Err(match e.kind() {
            _ if status == 0x80070020 => {
                DbError::Recycle(ErrorCode::Busy, "文件被占用，请关闭后重试")
            }
            io::ErrorKind::ResourceBusy | io::ErrorKind::WouldBlock => {
                DbError::Recycle(ErrorCode::Busy, "文件被占用，请关闭后重试")
            }
            _ => DbError::Recycle(
                ErrorCode::Io,
                "无法移到回收站，请检查文件是否被占用或磁盘是否支持回收站",
            ),
        });
    }
    Ok((work, removed))
}
