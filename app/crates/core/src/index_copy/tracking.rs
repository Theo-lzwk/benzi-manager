//! 在单写连接上收集已提交的副本变更，回滚事务也会撤回脏标记。
use crate::{db::repo::RootId, error::DbError};
use rusqlite::{Connection, Transaction};

const DIRTY:&str="CREATE TEMP TABLE IF NOT EXISTS copy_dirty(root INTEGER PRIMARY KEY, changed INTEGER NOT NULL)";
const TABLES:&[(&str,&str)]=&[
    ("roots","SELECT ROW.id"),
    ("editions","SELECT ROW.root_id"),
    ("works","SELECT root_id FROM editions WHERE work_id=ROW.id"),
    ("work_tags","SELECT root_id FROM editions WHERE work_id=ROW.work_id"),
    ("tag_vetoes","SELECT root_id FROM editions WHERE work_id=ROW.work_id"),
    ("work_series","SELECT root_id FROM editions WHERE work_id=ROW.work_id"),
    ("tags","SELECT e.root_id FROM editions e JOIN work_tags t ON t.work_id=e.work_id WHERE t.tag_id=ROW.id UNION SELECT e.root_id FROM editions e JOIN tag_vetoes t ON t.work_id=e.work_id WHERE t.tag_id=ROW.id"),
    ("series","SELECT e.root_id FROM editions e JOIN work_series s ON s.work_id=e.work_id WHERE s.series_id=ROW.id"),
    ("page_favorites","SELECT root_id FROM editions WHERE work_id=ROW.work_id"),
    ("progress","SELECT root_id FROM editions WHERE id=ROW.edition_id"),
    ("reading_sessions","SELECT root_id FROM editions WHERE id=ROW.edition_id"),
    ("folder_rules","SELECT ROW.root_id"),
];

/// 在切换开关的同一事务启停跟踪。启用时将所有根标记为立即写。
pub fn configure(c: &Connection, enabled: bool) -> Result<(), DbError> {
    c.execute_batch(DIRTY)?;
    for (table, roots) in TABLES {
        for (op, row) in [("INSERT", "NEW"), ("UPDATE", "NEW"), ("DELETE", "OLD")] {
            let trigger = format!("copy_{table}_{op}");
            if enabled {
                let mut query = roots.replace("ROW", row);
                if op == "UPDATE" && *table == "editions" {
                    query.push_str(" UNION SELECT OLD.root_id");
                }
                c.execute_batch(&format!("CREATE TEMP TRIGGER IF NOT EXISTS {trigger} AFTER {op} ON main.{table}
                  BEGIN INSERT INTO copy_dirty(root,changed) SELECT DISTINCT * ,CAST(unixepoch('subsec')*1000 AS INTEGER)
                  FROM ({query}) WHERE true ON CONFLICT(root) DO UPDATE SET changed=CASE WHEN changed=0 THEN 0 ELSE excluded.changed END; END"))?;
            } else {
                c.execute_batch(&format!("DROP TRIGGER IF EXISTS temp.{trigger}"))?;
            }
        }
    }
    c.execute("DELETE FROM copy_dirty", [])?;
    if enabled {
        c.execute(
            "INSERT INTO copy_dirty SELECT id,0 FROM roots WHERE enabled=1",
            [],
        )?;
    }
    Ok(())
}

/// 列出已到期的根，保留标记供取快照前重新检查。
pub fn due_roots(tx: &Transaction<'_>, cutoff: i64) -> Result<Vec<RootId>, DbError> {
    let mut stmt =
        tx.prepare_cached("SELECT root FROM copy_dirty WHERE changed<=?1 ORDER BY root")?;
    let ids = stmt
        .query_map([cutoff], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// 在取快照前重新检查并领取到期的根。领取后遇到写入错误，等下次变化再试；
/// 暂时性的共享冲突由调用方用 [`requeue`] 放回。
pub fn claim_due(tx: &Transaction<'_>, root: RootId, cutoff: i64) -> Result<bool, DbError> {
    Ok(tx.execute(
        "DELETE FROM copy_dirty WHERE root=?1 AND changed<=?2",
        (root, cutoff),
    )? != 0)
}

/// 把领取后暂时写不成的根放回，`changed` 之后按正常防抖到期。
/// 期间已有新的变化时保留那条标记。
pub fn requeue(tx: &Transaction<'_>, root: RootId, changed: i64) -> Result<(), DbError> {
    tx.execute(
        "INSERT INTO copy_dirty(root,changed) VALUES(?1,?2) ON CONFLICT(root) DO NOTHING",
        (root, changed),
    )?;
    Ok(())
}
