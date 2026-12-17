//! 注音联网授权和整词缓存。空释义也是命中。
use crate::error::DbError;
use rusqlite::{params, Connection, OptionalExtension, Transaction};

#[derive(Clone, Copy)]
pub struct Settings {
    pub enabled: bool,
    pub google: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            google: true,
        }
    }
}

/// 默认关闭注音。未设置来源时选 Google，显式无效值按离线处理。
pub fn settings(conn: &Connection) -> Result<Settings, DbError> {
    let mut s = Settings::default();
    let mut stmt = conn
        .prepare("SELECT key,value FROM settings WHERE key IN ('gloss.enabled','gloss.source')")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let value: String = row.get(1)?;
        match row.get::<_, String>(0)?.as_str() {
            "gloss.enabled" => s.enabled = value == "true",
            "gloss.source" => s.google = value == r#""google""#,
            _ => {}
        }
    }
    Ok(s)
}

/// 同一事务保存开关和来源。
pub fn save(tx: &Transaction<'_>, s: Settings, now: i64) -> Result<(), DbError> {
    for (key, value) in [
        ("gloss.enabled", s.enabled.to_string()),
        (
            "gloss.source",
            serde_json::json!(if s.google { "google" } else { "dictionary" }).to_string(),
        ),
    ] {
        tx.execute(
            "INSERT INTO settings(key,value,updated_at) VALUES (?1,?2,?3)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![key, value, now],
        )?;
    }
    Ok(())
}

/// 外层表示是否已查询，内层表示是否有可显示的结果。
pub fn lookup(conn: &Connection, word: &str) -> Result<Option<Option<String>>, DbError> {
    Ok(conn
        .prepare_cached("SELECT gloss FROM gloss_cache WHERE word=?1")?
        .query_row([word], |row| row.get(0))
        .optional()?)
}

/// 原子写入一批翻译。
pub fn store(
    tx: &Transaction<'_>,
    rows: &[(String, Option<String>)],
    now: i64,
) -> Result<(), DbError> {
    let mut stmt = tx.prepare_cached("INSERT OR REPLACE INTO gloss_cache VALUES (?1,?2,?3)")?;
    for (word, gloss) in rows {
        stmt.execute(params![word, gloss, now])?;
    }
    Ok(())
}

/// 清空所有查询结果。
pub fn clear(tx: &Transaction<'_>) -> Result<(), DbError> {
    tx.execute("DELETE FROM gloss_cache", [])?;
    Ok(())
}
