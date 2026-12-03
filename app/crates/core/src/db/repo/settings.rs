//! 主库标识和 JSON 设置。

use crate::error::DbError;
use rusqlite::{params, Connection, Transaction};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

/// 在建库时写入的永久标识与版本信息。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DbMeta {
    pub db_uuid: String,
    pub created_at: i64,
    pub created_by_version: String,
}

pub(in crate::db) fn initialize_meta(tx: &Transaction<'_>) -> Result<(), DbError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(DbError::Random)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(bytes));
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    tx.execute(
        "INSERT INTO meta(key,value) VALUES ('db_uuid',?1),('created_at',?2),('created_by_version',?3)",
        params![uuid, crate::db::migrate::now_ms().to_string(), env!("CARGO_PKG_VERSION")],
    )?;
    Ok(())
}

/// 在读连接上读取建库信息。
pub fn get_meta(conn: &Connection) -> Result<DbMeta, DbError> {
    conn.query_row(
        "SELECT uuid.value, CAST(created.value AS INTEGER), version.value FROM meta uuid
         JOIN meta created ON created.key='created_at'
         JOIN meta version ON version.key='created_by_version' WHERE uuid.key='db_uuid'",
        [],
        |r| {
            Ok(DbMeta {
                db_uuid: r.get(0)?,
                created_at: r.get(1)?,
                created_by_version: r.get(2)?,
            })
        },
    )
    .map_err(Into::into)
}

/// S002 定义的整组应用设置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub scan_threads: Option<u32>,
    pub watch_quiet_secs: u32,
    pub thumb_threads: Option<u32>,
    pub thumb_size: u32,
    pub thumb_quality: u32,
    pub heart_ratings: [u32; 3],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scan_threads: None,
            watch_quiet_secs: 3,
            thumb_threads: None,
            thumb_size: 400,
            thumb_quality: 80,
            heart_ratings: [12, 16, 20],
        }
    }
}

const SCAN_THREADS: &str = "scan.threads";
const WATCH_QUIET_SECS: &str = "scan.watch_quiet_secs";
const THUMB_THREADS: &str = "thumbs.threads";
const THUMB_SIZE: &str = "thumbs.size";
const THUMB_QUALITY: &str = "thumbs.quality";
const HEART_RATINGS: &str = "folders.heart_ratings";

fn read_value<T: DeserializeOwned>(
    rows: &std::collections::HashMap<String, Vec<u8>>,
    key: &str,
    default: T,
    valid: impl FnOnce(&T) -> bool,
) -> T {
    if let Some(raw) = rows.get(key) {
        match serde_json::from_slice(raw) {
            Ok(value) if valid(&value) => return value,
            _ => log::warn!("设置 {key} 无效，已使用默认值"),
        }
    }
    default
}

fn valid_threads(threads: &Option<u32>) -> bool {
    threads.is_none_or(|n| (1..=64).contains(&n))
}

fn valid_quiet_secs(seconds: &u32) -> bool {
    (1..=60).contains(seconds)
}

fn valid_size(size: &u32) -> bool {
    (128..=1024).contains(size)
}

fn valid_quality(quality: &u32) -> bool {
    (1..=100).contains(quality)
}

fn valid_ratings(ratings: &[u32; 3]) -> bool {
    ratings.iter().all(|rating| *rating <= 20)
}

/// 在读连接上读取同一快照中的设置；缺省或非法的键单独回退到默认值。
pub fn get(conn: &Connection) -> Result<Settings, DbError> {
    let mut stmt =
        conn.prepare("SELECT key,value FROM settings WHERE key IN (?1,?2,?3,?4,?5,?6)")?;
    let rows = stmt
        .query_map(
            params![
                SCAN_THREADS,
                WATCH_QUIET_SECS,
                THUMB_THREADS,
                THUMB_SIZE,
                THUMB_QUALITY,
                HEART_RATINGS
            ],
            // 保留原始文本字节，使非法 UTF-8 和其他 JSON 错误都只影响当前键。
            |r| Ok((r.get(0)?, r.get_ref(1)?.as_bytes()?.to_vec())),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let default = Settings::default();
    Ok(Settings {
        scan_threads: read_value(&rows, SCAN_THREADS, default.scan_threads, valid_threads),
        watch_quiet_secs: read_value(
            &rows,
            WATCH_QUIET_SECS,
            default.watch_quiet_secs,
            valid_quiet_secs,
        ),
        thumb_threads: read_value(&rows, THUMB_THREADS, default.thumb_threads, valid_threads),
        thumb_size: read_value(&rows, THUMB_SIZE, default.thumb_size, valid_size),
        thumb_quality: read_value(&rows, THUMB_QUALITY, default.thumb_quality, valid_quality),
        heart_ratings: read_value(&rows, HEART_RATINGS, default.heart_ratings, valid_ratings),
    })
}

/// 写入前校验整组设置；超出范围返回 `invalid_argument`，无需数据库连接。
pub fn validate(settings: &Settings) -> Result<(), DbError> {
    if !valid_threads(&settings.scan_threads)
        || !valid_quiet_secs(&settings.watch_quiet_secs)
        || !valid_threads(&settings.thumb_threads)
        || !valid_size(&settings.thumb_size)
        || !valid_quality(&settings.thumb_quality)
        || !valid_ratings(&settings.heart_ratings)
    {
        return Err(DbError::InvalidArgument("设置的值超出允许范围"));
    }
    Ok(())
}

/// 在写事务中校验并保存整组设置，保留其他版本所用的键。
pub fn set(tx: &Transaction<'_>, settings: &Settings, updated_at: i64) -> Result<(), DbError> {
    validate(settings)?;
    let values: [(&str, Value); 6] = [
        (SCAN_THREADS, json!(settings.scan_threads)),
        (WATCH_QUIET_SECS, json!(settings.watch_quiet_secs)),
        (THUMB_THREADS, json!(settings.thumb_threads)),
        (THUMB_SIZE, json!(settings.thumb_size)),
        (THUMB_QUALITY, json!(settings.thumb_quality)),
        (HEART_RATINGS, json!(settings.heart_ratings)),
    ];
    let mut stmt = tx.prepare_cached(
        "INSERT INTO settings(key,value,updated_at) VALUES (?1,?2,?3)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
    )?;
    for (key, value) in values {
        stmt.execute(params![key, value.to_string(), updated_at])?;
    }
    Ok(())
}
