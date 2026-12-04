//! 卷和资料根目录。

use super::{check_path, text_enum, RootId, VolumeId};
use crate::error::DbError;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};

text_enum! {
    /// 硬件总线类型。
    BusType {
        Usb => "usb", Sata => "sata", Nvme => "nvme", Sas => "sas",
        Scsi => "scsi", Virtual => "virtual", Unknown => "unknown",
    }
}

/// 由平台层查询的卷信息。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VolumeInfo {
    pub serial: u32,
    pub guid_path: Option<String>,
    pub label: Option<String>,
    pub fs_name: Option<String>,
    pub bus_type: BusType,
    pub seek_penalty: Option<bool>,
    pub last_mount: Option<String>,
    pub last_seen_at: i64,
}

/// 已入库的卷。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Volume {
    pub id: VolumeId,
    pub info: VolumeInfo,
}

/// 在写事务中按卷序列号插入或更新卷信息。
pub fn upsert_volume(tx: &Transaction<'_>, info: &VolumeInfo) -> Result<VolumeId, DbError> {
    Ok(tx.query_row(
        "INSERT INTO volumes(serial,guid_path,label,fs_name,bus_type,seek_penalty,last_mount,last_seen_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(serial) DO UPDATE SET guid_path=excluded.guid_path,label=excluded.label,
             fs_name=excluded.fs_name,bus_type=excluded.bus_type,seek_penalty=excluded.seek_penalty,
             last_mount=excluded.last_mount,last_seen_at=excluded.last_seen_at
         RETURNING id",
        params![info.serial, info.guid_path, info.label, info.fs_name, info.bus_type, info.seek_penalty,
                info.last_mount, info.last_seen_at],
        |r| r.get(0),
    )?)
}

/// 在读连接上按 ID 列出卷。
pub fn list_volumes(conn: &Connection) -> Result<Vec<Volume>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id,serial,guid_path,label,fs_name,bus_type,seek_penalty,last_mount,last_seen_at
         FROM volumes ORDER BY id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(Volume {
            id: r.get(0)?,
            info: VolumeInfo {
                serial: r.get(1)?,
                guid_path: r.get(2)?,
                label: r.get(3)?,
                fs_name: r.get(4)?,
                bus_type: r.get(5)?,
                seek_penalty: r.get(6)?,
                last_mount: r.get(7)?,
                last_seen_at: r.get(8)?,
            },
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 记录挂载点和最后一次确认卷在线的时间。离线时保留最近的挂载点。
pub fn record_mount(
    tx: &Transaction<'_>,
    id: VolumeId,
    mount: Option<&str>,
    seen_at: i64,
    details: Option<&VolumeInfo>,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE volumes SET last_mount=coalesce(?2,last_mount),
         last_seen_at=max(last_seen_at,?3) WHERE id=?1",
        params![id, mount, seen_at],
    )?;
    if let Some(info) = details {
        tx.execute(
            "UPDATE volumes SET guid_path=?2,label=?3,fs_name=?4,bus_type=?5,seek_penalty=?6
             WHERE id=?1",
            params![
                id,
                info.guid_path,
                info.label,
                info.fs_name,
                info.bus_type,
                info.seek_penalty
            ],
        )?;
    }
    Ok(())
}

/// 列出根目录的位置（根 ID、卷 ID、卷相对路径），无需统计版本。
pub fn list_locations(conn: &Connection) -> Result<Vec<(RootId, VolumeId, String)>, DbError> {
    let mut stmt = conn.prepare("SELECT id,volume_id,rel_path FROM roots ORDER BY id")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 新增根目录所需的信息。
#[derive(Clone, Debug)]
pub struct NewRoot {
    pub volume_id: VolumeId,
    pub rel_path: String,
    pub display_name: String,
    pub enabled: bool,
    pub added_at: i64,
}

/// 根目录和当前的版本统计。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Root {
    pub id: RootId,
    pub volume_id: VolumeId,
    pub rel_path: String,
    pub display_name: String,
    pub enabled: bool,
    pub added_at: i64,
    pub last_full_scan_at: Option<i64>,
    pub last_check_at: Option<i64>,
    pub edition_count: i64,
    pub missing_count: i64,
}

/// 在写事务中新增根目录。
pub fn insert(tx: &Transaction<'_>, root: &NewRoot) -> Result<RootId, DbError> {
    check_path(&root.rel_path)?;
    let id = tx.query_row(
        "INSERT INTO roots(volume_id,rel_path,display_name,enabled,added_at)
         VALUES (?1,?2,?3,?4,?5) RETURNING id",
        params![
            root.volume_id,
            root.rel_path,
            root.display_name,
            root.enabled,
            root.added_at
        ],
        |r| r.get(0),
    )?;
    Ok(id)
}

macro_rules! select_roots {
    ($clause:literal) => {
        concat!(
            "SELECT r.id,r.volume_id,r.rel_path,r.display_name,r.enabled,r.added_at,r.last_full_scan_at,r.last_check_at,
                    COUNT(e.id),COUNT(e.id) FILTER (WHERE e.status='missing')
             FROM roots r LEFT JOIN editions e ON e.root_id=r.id ",
            $clause
        )
    };
}

fn root_row(r: &Row<'_>) -> rusqlite::Result<Root> {
    Ok(Root {
        id: r.get(0)?,
        volume_id: r.get(1)?,
        rel_path: r.get(2)?,
        display_name: r.get(3)?,
        enabled: r.get(4)?,
        added_at: r.get(5)?,
        last_full_scan_at: r.get(6)?,
        last_check_at: r.get(7)?,
        edition_count: r.get(8)?,
        missing_count: r.get(9)?,
    })
}

/// 在读连接上列出根目录及其版本计数。
pub fn list(conn: &Connection) -> Result<Vec<Root>, DbError> {
    let mut stmt = conn.prepare(select_roots!("GROUP BY r.id ORDER BY r.id"))?;
    let rows = stmt.query_map([], root_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在读连接上按 ID 读取根目录及其版本计数。
pub fn get(conn: &Connection, id: RootId) -> Result<Option<Root>, DbError> {
    Ok(conn
        .query_row(select_roots!("WHERE r.id=?1 GROUP BY r.id"), [id], root_row)
        .optional()?)
}

/// 列出与待删除根共享作品的其他根；在删除版本前调用。
pub fn roots_sharing_works(conn: &Connection, root: RootId) -> Result<Vec<RootId>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT other.root_id
         FROM (SELECT DISTINCT work_id FROM editions WHERE root_id=?1) affected
         JOIN editions other ON other.work_id=affected.work_id AND other.root_id<>?1
         ORDER BY other.root_id",
    )?;
    let rows = stmt.query_map([root], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// 在写事务中删除根及其版本和仅属于该根的作品，同时取消指向该根的排队任务。
pub fn delete(tx: &Transaction<'_>, root: RootId) -> Result<bool, DbError> {
    tx.execute(
        "DELETE FROM works
         WHERE id IN (SELECT work_id FROM editions WHERE root_id=?1)
         AND NOT EXISTS (SELECT 1 FROM editions WHERE work_id=works.id AND root_id<>?1)",
        [root],
    )?;
    if tx.execute("DELETE FROM roots WHERE id=?1", [root])? == 0 {
        return Ok(false);
    }
    tx.execute(
        "UPDATE jobs SET state='cancelled',updated_at=?2,finished_at=?2
         WHERE target_kind='root' AND target_id=?1 AND state='queued'",
        params![root, crate::db::migrate::now_ms()],
    )?;
    Ok(true)
}

/// 在写事务中更新扫描时间，只更新传入的时间字段。
pub fn update_scan_times(
    tx: &Transaction<'_>,
    root: RootId,
    full_scan_at: Option<i64>,
    check_at: Option<i64>,
) -> Result<bool, DbError> {
    Ok(tx.execute(
        "UPDATE roots SET last_full_scan_at=coalesce(?2,last_full_scan_at),
                          last_check_at=coalesce(?3,last_check_at) WHERE id=?1",
        params![root, full_scan_at, check_at],
    )? != 0)
}
