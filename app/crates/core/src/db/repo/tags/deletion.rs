//! 仅删除一条确认过且无业务引用的正式标签。外键、触发器和无外键历史须一起审计。
mod names;
mod receipts;

use super::{policy, selection::Choice, Tag, TagId};
use crate::{
    db::{
        migrate,
        repo::{collections, settings},
    },
    error::DbError,
    index_copy::tracking,
    online::Dictionary,
};
use rusqlite::{params, Connection, Transaction};
use std::{path::Path, sync::OnceLock};

const UNKNOWN: DbError = DbError::Conflict("无法可靠核实标签引用，已保留原标签");
const STALE: DbError = DbError::Conflict("标签或预检已变化，请重新预检");

/// 只有已完成本库只读核验的选择才能进入单次确认。不可从 ID 或客户端数据构造。
pub struct Preview {
    choice: Choice,
    revision: u64,
}

struct Schema {
    main: Vec<String>,
    tracking: Vec<String>,
    idle: Vec<String>,
}

fn ddl(db: &Connection, temporary: bool) -> Result<Vec<String>, DbError> {
    let mut stmt = db.prepare_cached(if temporary {
        "SELECT json_array(type,name,tbl_name,sql) FROM temp.sqlite_schema ORDER BY type,name"
    } else {
        "SELECT json_array(type,name,tbl_name,sql) FROM main.sqlite_schema ORDER BY type,name"
    })?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// 与现有备份/拆分相同，按内置迁移在空内存库构造可信结构。当前审计只覆盖第 24 版。
// 新业务表即使没有外键也不能自动放行，不在删除时给用户库补结构、清记录。
fn check_schema(db: &Connection, writing: bool) -> Result<(), DbError> {
    static SCHEMA: OnceLock<Schema> = OnceLock::new();
    if migrate::library_migrations().len() != 24
        || db.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))? != 24
        || !db.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, bool>(0))?
    {
        return Err(UNKNOWN);
    }
    if SCHEMA.get().is_none() {
        let mut empty = Connection::open_in_memory()?;
        migrate::apply_library(&mut empty, Path::new(""), migrate::library_migrations())?;
        let main = ddl(&empty, false)?;
        tracking::configure(&empty, true)?;
        let tracking = ddl(&empty, true)?;
        tracking::configure(&empty, false)?;
        let _ = SCHEMA.set(Schema {
            main,
            tracking,
            idle: ddl(&empty, true)?,
        });
    }
    let schema = SCHEMA.get().ok_or(UNKNOWN)?;
    let temp = ddl(db, true)?;
    // 副本仅在写连接启用。关闭后当次连接仍保留空表，重开后不再存在。
    // 比较完整定义，拒绝遮蔽、同名伪造、缺少部分触发器及任何额外对象。
    if ddl(db, false)? != schema.main
        || (!temp.is_empty() && temp != schema.tracking && temp != schema.idle)
        || (writing && settings::get(db)?.library_index_copy != (temp == schema.tracking))
        || db.prepare("PRAGMA foreign_key_check")?.exists([])?
    {
        return Err(UNKNOWN);
    }
    Ok(())
}

fn direct(db: &Connection, id: TagId) -> Result<(), DbError> {
    for (sql, reason) in [
        ("SELECT 1 FROM work_tags WHERE tag_id=?1", "仍有作品使用这个标签"),
        ("SELECT 1 FROM tag_vetoes WHERE tag_id=?1", "作品移除或拒绝记录仍引用这个标签"),
        ("SELECT 1 FROM ad_signatures WHERE group_tag_id=?1", "广告识别组仍引用这个标签"),
        ("SELECT 1 FROM reading_targets WHERE tag_id=?1 AND (favorite OR silenced OR next_prompt<>0)",
            "这个标签仍有常用或提示偏好"),
        ("SELECT 1 FROM reading_choices WHERE tag_id=?1 UNION ALL SELECT 1 FROM reading_keys WHERE tag_id=?1",
            "阅读标签学习记录仍引用这个标签"),
        ("SELECT 1 FROM reading_denials WHERE tag_id=?1 UNION ALL SELECT 1 FROM reading_blocks WHERE tag_id=?1",
            "阅读否决或屏蔽记录仍引用这个标签"),
        ("SELECT 1 FROM local_changes WHERE kind='auto' AND target=?1",
            "本地导入批次或撤销记录仍引用这个标签"),
        // JobTarget 只定义版本、根、作品和空。合法同号任务与标签无关。
        ("SELECT 1 FROM jobs WHERE target_id=?1
            AND (target_kind IS NULL OR target_kind NOT IN ('edition','root','work'))",
            "无法核实同号任务的目标类型，已保留原标签"),
    ] {
        if db.prepare_cached(sql)?.exists([id])? {
            return Err(DbError::Conflict(reason));
        }
    }
    Ok(())
}

fn check(
    db: &Connection,
    dict: &Dictionary,
    choice: &Choice,
    writing: bool,
) -> Result<(Tag, u64), DbError> {
    check_schema(db, writing)?;
    let tag = choice.current(db)?;
    direct(db, tag.id)?;
    collections::require_unused_tag(db, tag.id)?;
    let mut names = names::Names::new(db, &tag)?;
    names.check(db, dict)?;
    receipts::check(db, &mut names, choice.reading_identity())?;
    names.check_originals(db, dict)?;
    choice.verify(db, dict)?;
    if choice.has_originals() {
        return Err(DbError::Conflict("原词对照仍引用这个标签"));
    }
    Ok((tag, policy::revision(db)?))
}

/// 在单一读快照内检查原候选，生成仅供本次确认使用的预检结果。
pub fn preview(conn: &Connection, dict: &Dictionary, choice: Choice) -> Result<Preview, DbError> {
    let view = conn.unchecked_transaction()?;
    let (_, revision) = check(&view, dict, &choice, false)?;
    Ok(Preview { choice, revision })
}

/// 宿主已核对显式确认并消费一次性凭据；在现有写锁内完整复验，异常须由调用方回滚。
pub fn delete(tx: &Transaction<'_>, dict: &Dictionary, preview: Preview) -> Result<(), DbError> {
    let (tag, current) = check(tx, dict, &preview.choice, true)?;
    if current != preview.revision {
        return Err(STALE);
    }
    let before = tx.total_changes();
    let deleted = tx.execute(
        "DELETE FROM tags WHERE id=?1 AND namespace=?2 AND name=?3
         AND EXISTS(SELECT 1 FROM reading_targets WHERE tag_id=?1 AND identity=?4
            AND favorite=0 AND silenced=0 AND next_prompt=0)",
        params![
            tag.id,
            tag.namespace,
            tag.name,
            preview.choice.reading_identity()
        ],
    )?;
    // 唯一允许的副作用是原外键注销空身份、原触发器递增策略修订。
    if deleted != 1 || tx.total_changes().checked_sub(before) != Some(3)
        || Some(policy::revision(tx)?) != current.checked_add(1)
        || tx.prepare_cached("SELECT 1 FROM reading_targets WHERE tag_id=?1 UNION ALL SELECT 1 FROM tags WHERE id=?1")?
            .exists([tag.id])?
    {
        return Err(UNKNOWN);
    }
    Ok(())
}
