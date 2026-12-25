//! 主库标识和 JSON 设置。

use super::tags::TagNamespace;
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

/// 数据库设置支持的日志级别。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    #[default]
    Info,
    Debug,
}

/// S002 定义的整组应用设置。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settings {
    pub library_index_copy: bool,
    pub scan_threads: Option<u32>,
    pub watch_quiet_secs: u32,
    pub thumb_threads: Option<u32>,
    pub thumb_size: u32,
    pub thumb_quality: u32,
    pub heart_ratings: [u32; 3],
    pub log_level: LogLevel,
    pub suggest_auto_accept: Vec<TagNamespace>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            library_index_copy: false,
            scan_threads: None,
            watch_quiet_secs: 3,
            thumb_threads: None,
            thumb_size: 400,
            thumb_quality: 80,
            heart_ratings: [6, 8, 10],
            log_level: LogLevel::Info,
            suggest_auto_accept: Vec::new(),
        }
    }
}

const INDEX_COPY: &str = "library.index_copy";
const SCAN_THREADS: &str = "scan.threads";
const WATCH_QUIET_SECS: &str = "scan.watch_quiet_secs";
const THUMB_THREADS: &str = "thumbs.threads";
const THUMB_SIZE: &str = "thumbs.size";
const THUMB_QUALITY: &str = "thumbs.quality";
const HEART_RATINGS: &str = "folders.heart_ratings";
const LOG_LEVEL: &str = "log.level";
const SUGGEST_AUTO_ACCEPT: &str = "suggest.auto_accept";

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
    ratings.iter().all(|rating| (1..=10).contains(rating))
}

/// 在读连接上读取同一快照中的设置；缺省或非法的键单独回退到默认值。
pub fn get(conn: &Connection) -> Result<Settings, DbError> {
    let mut stmt =
        conn.prepare("SELECT key,value FROM settings WHERE key IN (?1,?2,?3,?4,?5,?6,?7,?8,?9)")?;
    let rows = stmt
        .query_map(
            params![
                INDEX_COPY,
                SCAN_THREADS,
                WATCH_QUIET_SECS,
                THUMB_THREADS,
                THUMB_SIZE,
                THUMB_QUALITY,
                HEART_RATINGS,
                LOG_LEVEL,
                SUGGEST_AUTO_ACCEPT,
            ],
            // 保留原始文本字节，使非法 UTF-8 和其他 JSON 错误都只影响当前键。
            |r| Ok((r.get(0)?, r.get_ref(1)?.as_bytes()?.to_vec())),
        )?
        .collect::<rusqlite::Result<_>>()?;
    let default = Settings::default();
    Ok(Settings {
        library_index_copy: read_value(&rows, INDEX_COPY, false, |_| true),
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
        log_level: read_value(&rows, LOG_LEVEL, default.log_level, |_| true),
        suggest_auto_accept: read_value(
            &rows,
            SUGGEST_AUTO_ACCEPT,
            default.suggest_auto_accept,
            |_| true,
        ),
    })
}

/// 判断日志级别是否已保存，以区分数据库缺省值和显式设置。
pub fn log_level_configured(conn: &Connection) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
        [LOG_LEVEL],
        |row| row.get(0),
    )?)
}

/// 写入前校验整组设置；超出范围返回 `invalid_argument`，无需数据库连接。
pub fn validate(settings: &Settings) -> Result<(), DbError> {
    for (key, valid) in [
        (SCAN_THREADS, valid_threads(&settings.scan_threads)),
        (
            WATCH_QUIET_SECS,
            valid_quiet_secs(&settings.watch_quiet_secs),
        ),
        (THUMB_THREADS, valid_threads(&settings.thumb_threads)),
        (THUMB_SIZE, valid_size(&settings.thumb_size)),
        (THUMB_QUALITY, valid_quality(&settings.thumb_quality)),
        (HEART_RATINGS, valid_ratings(&settings.heart_ratings)),
    ] {
        if !valid {
            return Err(DbError::InvalidArgument(key));
        }
    }
    Ok(())
}

/// 在写事务中校验并保存整组设置，保留其他版本所用的键。
pub fn set(tx: &Transaction<'_>, settings: &Settings, updated_at: i64) -> Result<(), DbError> {
    validate(settings)?;
    if get(tx)?.library_index_copy != settings.library_index_copy {
        crate::index_copy::tracking::configure(tx, settings.library_index_copy)?;
    }
    let values: [(&str, Value); 9] = [
        (INDEX_COPY, json!(settings.library_index_copy)),
        (SCAN_THREADS, json!(settings.scan_threads)),
        (WATCH_QUIET_SECS, json!(settings.watch_quiet_secs)),
        (THUMB_THREADS, json!(settings.thumb_threads)),
        (THUMB_SIZE, json!(settings.thumb_size)),
        (THUMB_QUALITY, json!(settings.thumb_quality)),
        (HEART_RATINGS, json!(settings.heart_ratings)),
        (LOG_LEVEL, json!(settings.log_level)),
        (SUGGEST_AUTO_ACCEPT, json!(settings.suggest_auto_accept)),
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
