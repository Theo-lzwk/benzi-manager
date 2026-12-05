use super::MAX_BATCH_SIZE;
use crate::{error::DbError, query::search_fold};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

const FOLD_VERSION: &str = "1";

pub(super) fn backfill(conn: &mut Connection) -> Result<(), DbError> {
    let version: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key='search_fold_version'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if version.as_deref() == Some(FOLD_VERSION) {
        return Ok(());
    }

    // 版本只在所有批次成功后写入。中断后重算已提交的批次也安全。
    for (select, update) in [
        (
            "SELECT id,title FROM works WHERE id>=?1 ORDER BY id LIMIT ?2",
            "UPDATE works SET search_key=?2 WHERE id=?1",
        ),
        (
            "SELECT id,name FROM tags WHERE id>=?1 ORDER BY id LIMIT ?2",
            "UPDATE tags SET search_key=?2 WHERE id=?1",
        ),
        (
            "SELECT id,name FROM series WHERE id>=?1 ORDER BY id LIMIT ?2",
            "UPDATE series SET search_key=?2 WHERE id=?1",
        ),
    ] {
        let mut next = Some(i64::MIN);
        while let Some(first) = next {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let rows = {
                let mut stmt = tx.prepare_cached(select)?;
                let rows = stmt.query_map(params![first, MAX_BATCH_SIZE], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            {
                let mut stmt = tx.prepare_cached(update)?;
                for (id, name) in &rows {
                    stmt.execute(params![id, search_fold(name)])?;
                }
            }
            tx.commit()?;
            next = rows.last().and_then(|(id, _)| id.checked_add(1));
        }
    }
    conn.execute(
        "INSERT INTO meta(key,value) VALUES ('search_fold_version',?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [FOLD_VERSION],
    )?;
    Ok(())
}
