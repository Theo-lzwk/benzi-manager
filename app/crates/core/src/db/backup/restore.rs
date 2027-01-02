//! 包内容和恢复目标的双重核验。只对调用方隔离的解包副本更新身份和代次。
use super::{migrate, Kind, Manifest};
use crate::db::{self, partition, registration};
use crate::error::DbError;
use rusqlite::{params, Connection, OpenFlags};
use std::{fs::File, io::Read, path::Path};

/// 操作号由宿主签发，不能从路径推断。
pub fn operation_id() -> Result<String, DbError> {
    let mut id = [0; 16];
    getrandom::fill(&mut id).map_err(DbError::Random)?;
    id[6] = (id[6] & 15) | 64;
    id[8] = (id[8] & 63) | 128;
    Ok(format!("{:032x}", u128::from_be_bytes(id)))
}

/// 流式核对整个原包（包含未解压字段与尾字节），不把文件名当作内容身份。
pub fn package_revision(path: &Path) -> Result<String, DbError> {
    let mut file = File::open(path)?;
    let mut hash = twox_hash::XxHash3_128::new();
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.write(&buf[..n]);
    }
    Ok(format!("{:032x}", hash.finish_128()))
}

/// 使用当前只读事务核对全部业务行、结构、序号和版本。
pub fn restore_revision(conn: &Connection) -> Result<String, DbError> {
    db::check_connection_files(conn)?;
    partition::restore_revision(conn)
}

// 历史清单和迁移校验和均不能证明包中没有额外触发器。迁移前先对照该版可信 DDL。
pub(super) fn schema(conn: &Connection, kind: Kind, version: i32) -> Result<(), DbError> {
    let mut known = Connection::open_in_memory()?;
    migrate::apply(
        &mut known,
        Path::new(""),
        kind,
        &kind.migrations()[..version as usize],
    )?;
    let ddl = |c: &Connection| -> Result<Vec<String>, DbError> {
        let mut stmt = c.prepare(
            "SELECT json_array(type,name,tbl_name,sql) FROM sqlite_schema ORDER BY type,name",
        )?;
        let values = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(values)
    };
    if ddl(conn)? != ddl(&known)? {
        return Err(DbError::MigrationHistory);
    }
    Ok(())
}

pub(super) fn validate_refs(conn: &Connection) -> Result<(), DbError> {
    let mut stmt = conn.prepare("SELECT provider,external_id FROM work_online_refs")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let provider: String = row.get(0)?;
        let id: String = row.get(1)?;
        if crate::plugins::find(&provider).is_none()
            || id.is_empty()
            || !id.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(DbError::Conflict("外部来源编号包含无法安全导出的内容"));
        }
    }
    Ok(())
}

/// 对照用户确认过的隔离库修订再更新同库信息。无原始 UID 时只能由宿主明确指定目标。
pub fn finish_restore(
    dir: &Path,
    manifest: &Manifest,
    revision: &str,
    uid: &str,
    generation: u64,
    config: &str,
) -> Result<partition::Candidate, DbError> {
    let path = dir.join("library.db");
    let mut conn = db::open_sqlite(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA journal_mode=DELETE; PRAGMA secure_delete=ON; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    let tx = conn.transaction()?;
    if generation == 0 || restore_revision(&tx)? != revision {
        return Err(DbError::Conflict("恢复副本内容已变化"));
    }
    if manifest.library_version < 22 && manifest.library_uid.is_none() {
        if tx.prepare("SELECT 1 FROM local_batches")?.exists([])? {
            return Err(DbError::MigrationHistory);
        }
        tx.execute(
            "UPDATE meta SET value=?1 WHERE key='db_uuid'",
            [partition::uuid(uid)?],
        )?;
        tx.execute("UPDATE local_options SET uid=?1 WHERE singleton=1", [uid])?;
    } else if manifest.library_uid.as_deref() != Some(uid) || registration::identity(&tx)? != uid {
        return Err(DbError::Conflict("不能跨库覆盖"));
    }
    tx.execute(
        "INSERT OR REPLACE INTO meta VALUES('data_generation',?1)",
        [generation.to_string()],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO settings VALUES('backup.config',?1,0)",
        params![config],
    )?;
    // 旧包不能恢复阅读自动授权或在新代次重放请求。
    tx.execute_batch(
        "DELETE FROM reading_receipts;
        UPDATE reading_policy SET authorized='[]',revision=revision+1;",
    )?;
    registration::check_integrity(&tx)?;
    tx.commit()?;
    conn.execute_batch("VACUUM;")?;
    let candidate = partition::record(&conn, uid, generation)?;
    db::allow_close_checkpoint(&conn)?;
    conn.close().map_err(|(_, e)| DbError::from(e))?;
    File::options().write(true).open(path)?.sync_all()?;
    partition::verify_candidate(dir, &candidate)?;
    Ok(candidate)
}
