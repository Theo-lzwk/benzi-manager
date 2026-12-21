//! 独立缩略图库中的封面与生成失败缓存。

use super::EditionId;
use crate::error::{DbError, ErrorCode};
use rusqlite::{params, Connection, OptionalExtension, Transaction};

/// 读取封面时返回的版本号与编码数据。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cover {
    pub rev: String,
    pub bytes: Vec<u8>,
}

/// 存入缩略图库的封面及其生成参数。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewCover {
    pub edition_id: EditionId,
    pub cover: Cover,
    pub page_index: i64,
    pub width: i64,
    pub height: i64,
    pub created_at: i64,
}

fn check_rev(rev: &str) -> Result<(), DbError> {
    if rev.len() != 16
        || !rev
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(DbError::InvalidArgument("封面版本号须为 16 位小写十六进制"));
    }
    Ok(())
}

/// 在缩略图库写事务中插入或替换封面，并清除旧的失败记录。
pub fn put(tx: &Transaction<'_>, cover: &NewCover) -> Result<(), DbError> {
    put_hashed(tx, cover, None)
}

pub(crate) fn put_hashed(
    tx: &Transaction<'_>,
    cover: &NewCover,
    dhash: Option<i64>,
) -> Result<(), DbError> {
    check_rev(&cover.cover.rev)?;
    tx.execute(
        "INSERT INTO covers(edition_id,rev,page_index,width,height,bytes,created_at,dhash)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(edition_id) DO UPDATE SET
         rev=excluded.rev,page_index=excluded.page_index,width=excluded.width,height=excluded.height,
         bytes=excluded.bytes,dhash=excluded.dhash,created_at=excluded.created_at",
        params![cover.edition_id, cover.cover.rev, cover.page_index, cover.width, cover.height,
            cover.cover.bytes, cover.created_at,dhash],
    )?;
    tx.execute(
        "DELETE FROM cover_failures WHERE edition_id=?1",
        [cover.edition_id],
    )?;
    Ok(())
}

/// 更新匹配的封面及失败标记，保留原始内容。分别返回两个表是否命中。
pub fn relabel(
    tx: &Transaction<'_>,
    edition: EditionId,
    previous: &str,
    current: &str,
) -> Result<(bool, bool), DbError> {
    check_rev(current)?;
    let args = params![edition, previous, current];
    let cover = tx.execute(
        "UPDATE covers SET rev=?3 WHERE edition_id=?1 AND rev=?2",
        args,
    )?;
    let failure = tx.execute(
        "UPDATE cover_failures SET rev=?3 WHERE edition_id=?1 AND rev=?2",
        args,
    )?;
    Ok((cover != 0, failure != 0))
}

/// 在缩略图库读连接上读取封面版本号与编码数据。
pub fn get(conn: &Connection, edition: EditionId) -> Result<Option<Cover>, DbError> {
    get_matching_page(conn, edition, None)
}

/// 读取指定页面的缓存，广告标记改变选页时拒绝旧页面。
pub fn get_for_page(
    conn: &Connection,
    edition: EditionId,
    page: u32,
) -> Result<Option<Cover>, DbError> {
    get_matching_page(conn, edition, Some(page))
}

fn get_matching_page(
    conn: &Connection,
    edition: EditionId,
    page: Option<u32>,
) -> Result<Option<Cover>, DbError> {
    Ok(conn
        .query_row(
            "SELECT rev,bytes FROM covers WHERE edition_id=?1 AND (?2 IS NULL OR page_index=?2)",
            params![edition, page],
            |r| {
                Ok(Cover {
                    rev: r.get(0)?,
                    bytes: r.get(1)?,
                })
            },
        )
        .optional()?)
}

/// 在缩略图库读连接上只取封面版本号。
pub fn get_rev(conn: &Connection, edition: EditionId) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT rev FROM covers WHERE edition_id=?1",
            [edition],
            |r| r.get(0),
        )
        .optional()?)
}

/// 在缩略图库写事务中删除指定版本的封面；失败标记仍可用于抑制重试。
pub fn delete(tx: &Transaction<'_>, edition: EditionId) -> Result<bool, DbError> {
    Ok(tx.execute("DELETE FROM covers WHERE edition_id=?1", [edition])? != 0)
}

/// 某个版本生成封面失败的标记。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoverFailure {
    pub edition_id: EditionId,
    pub rev: String,
    pub code: ErrorCode,
    pub failed_at: i64,
}

/// 在缩略图库写事务中记录失败，版本号更新时替换旧标记。
pub fn record_failure(tx: &Transaction<'_>, failure: &CoverFailure) -> Result<(), DbError> {
    check_rev(&failure.rev)?;
    tx.execute(
        "INSERT INTO cover_failures(edition_id,rev,code,failed_at) VALUES (?1,?2,?3,?4)
         ON CONFLICT(edition_id) DO UPDATE SET rev=excluded.rev,code=excluded.code,failed_at=excluded.failed_at
         WHERE cover_failures.rev<>excluded.rev",
        params![failure.edition_id, failure.rev, failure.code, failure.failed_at],
    )?;
    Ok(())
}

/// 在缩略图库读连接上按 edition_id 与当前 rev 查询失败标记。
pub fn get_failure(
    conn: &Connection,
    edition: EditionId,
    rev: &str,
) -> Result<Option<CoverFailure>, DbError> {
    Ok(conn
        .query_row(
            "SELECT rev,code,failed_at FROM cover_failures WHERE edition_id=?1 AND rev=?2",
            params![edition, rev],
            |r| {
                Ok(CoverFailure {
                    edition_id: edition,
                    rev: r.get(0)?,
                    code: r.get(1)?,
                    failed_at: r.get(2)?,
                })
            },
        )
        .optional()?)
}

/// 清理时各表移除的记录数。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OrphansRemoved {
    pub covers: usize,
    pub failures: usize,
}

/// 在缩略图库写事务中删除有效 ID 集合之外的封面和失败标记。
pub fn prune_orphans(tx: &Transaction<'_>, live: &[EditionId]) -> Result<OrphansRemoved, DbError> {
    let ids = serde_json::json!(live.iter().map(|id| id.0).collect::<Vec<_>>()).to_string();
    let covers = tx.execute(
        "DELETE FROM covers WHERE edition_id NOT IN (SELECT value FROM json_each(?1))",
        [&ids],
    )?;
    let failures = tx.execute(
        "DELETE FROM cover_failures WHERE edition_id NOT IN (SELECT value FROM json_each(?1))",
        [&ids],
    )?;
    tx.execute(
        "DELETE FROM page_hashes WHERE edition_id NOT IN (SELECT value FROM json_each(?1))",
        [&ids],
    )?;
    Ok(OrphansRemoved { covers, failures })
}
