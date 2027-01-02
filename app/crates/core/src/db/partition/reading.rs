//! 拆分期间外键级联关闭。作品关系随用户选择，个人决定和学习贡献仅留在原库。
use super::{audit::digest, Side};
use crate::{error::DbError, local_metadata::mapping};
use rusqlite::Connection;

const INVALID: DbError = DbError::Conflict("阅读标签身份、原词键或学习记录与资料库不一致");

/// 仅在备份、恢复或拆分的完整审计中核对派生键，普通开库不扫描证据。
pub(in crate::db) fn validate(db: &Connection) -> Result<(), DbError> {
    if db
        .prepare(
            "SELECT 1 WHERE NOT EXISTS(SELECT 1 FROM reading_policy WHERE singleton=1)
       UNION ALL SELECT 1 FROM tags t LEFT JOIN reading_targets r ON r.tag_id=t.id
         WHERE r.tag_id IS NULL OR length(r.identity)<>32 OR r.identity GLOB '*[^0-9a-f]*'
       UNION ALL SELECT 1 FROM reading_policy p,json_each(p.authorized) j WHERE j.type<>'text'",
        )?
        .exists([])?
    {
        return Err(INVALID);
    }
    let mut stmt = db.prepare("SELECT raw,raw_ns,raw_norm FROM local_evidence")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if mapping::key(&row.get::<_, String>(0)?) != (row.get(1)?, row.get(2)?) {
            return Err(INVALID);
        }
    }
    Ok(())
}

pub(super) fn apply(db: &Connection, side: Side) -> Result<(), DbError> {
    db.execute("DELETE FROM reading_receipts", [])?;
    if side == Side::Moved {
        db.execute_batch(
            "DELETE FROM reading_policy;
           INSERT INTO reading_policy(singleton) VALUES(1);
           DELETE FROM reading_block_keys;
           DELETE FROM reading_blocks;
           DELETE FROM reading_targets;
           INSERT INTO reading_targets(tag_id) SELECT id FROM tags;
           UPDATE reading_choices SET active=-1 WHERE active=1;",
        )?;
    } else {
        db.execute(
            "DELETE FROM reading_targets WHERE tag_id NOT IN (SELECT id FROM tags)",
            [],
        )?;
    }
    Ok(())
}

pub(super) fn verify(
    src: &Connection,
    db: &Connection,
    side: Side,
    split: Option<(String, String, String)>,
) -> Result<(), DbError> {
    if db.prepare("SELECT 1 FROM reading_receipts")?.exists([])? {
        return Err(INVALID);
    }
    let moved = side == Side::Moved;
    for (table, order) in [
        ("reading_choices", "work_id,tag_id"),
        ("reading_keys", "work_id,tag_id,namespace,key"),
        ("reading_denials", "work_id,namespace,key"),
    ] {
        let fields = if moved && table == "reading_choices" {
            "work_id,tag_id,CASE WHEN active=1 THEN -1 ELSE active END"
        } else {
            "*"
        };
        let base = format!("SELECT {fields} FROM {table}");
        let expected = if let Some((works, excluded, _)) = &split {
            digest(
                src,
                &format!(
                    "{base} WHERE work_id IN (SELECT value FROM json_each(?1))
                AND work_id NOT IN (SELECT value FROM json_each(?2)) ORDER BY {order}"
                ),
                (works, excluded),
            )?
        } else {
            digest(src, &format!("{base} ORDER BY {order}"), [])?
        };
        if expected != digest(db, &format!("SELECT * FROM {table} ORDER BY {order}"), [])? {
            return Err(INVALID);
        }
    }
    if moved {
        if db.prepare("SELECT 1 FROM reading_targets WHERE favorite OR silenced OR next_prompt<>0
            UNION ALL SELECT 1 FROM reading_policy WHERE authorized<>'[]' OR mode<>'learning' OR revision<>1
            UNION ALL SELECT 1 FROM reading_blocks UNION ALL SELECT 1 FROM reading_block_keys")?.exists([])?{
            return Err(INVALID);
        }
        let mut prior = src.prepare("SELECT 1 FROM reading_targets WHERE identity=?1")?;
        let mut targets = db.prepare("SELECT identity FROM reading_targets")?;
        for id in targets.query_map([], |r| r.get::<_, String>(0))? {
            if prior.exists([id?])? {
                return Err(INVALID);
            }
        }
    } else {
        let (_, _, tags) = split.ok_or(INVALID)?;
        if digest(src,"SELECT * FROM reading_targets WHERE tag_id IN (SELECT value FROM json_each(?)) ORDER BY tag_id",[tags])?
            !=digest(db,"SELECT * FROM reading_targets ORDER BY tag_id",[])?{return Err(INVALID);}
        // local_options 重写与删去对侧标签均使旧规则快照失效。
        let prior: i64 = src.query_row("SELECT revision FROM reading_policy", [], |r| r.get(0))?;
        let current: i64 = db.query_row("SELECT revision FROM reading_policy", [], |r| r.get(0))?;
        if current <= prior {
            return Err(INVALID);
        }
        for sql in [
            "SELECT mode,authorized FROM reading_policy",
            "SELECT * FROM reading_blocks ORDER BY id",
            "SELECT * FROM reading_block_keys ORDER BY block_id,namespace,key",
        ] {
            if digest(src, sql, [])? != digest(db, sql, [])? {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
