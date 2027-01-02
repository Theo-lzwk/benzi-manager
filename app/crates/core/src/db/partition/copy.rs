//! 已验备份的另存流程。只有宿主有原包、原清单和用户的目标选择。
//! 在相同的只读快照中检查影响并构建，不能用解包升级后出现的 UID 认领旧包。
use super::super::{backup::Manifest, check_connection_files};
use super::{audit, history, random_uid, relations, staging, Candidate, Impact, Side};
use crate::error::DbError;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

/// 来自 backup::prepare 的实际原库版本和身份。original_uid 为 None 时始终按无身份旧包处理。
/// prepared_uid 仅核验解包副本与预览的一致性。操作时仍须绑定原包、用户确认目标及根归属。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CopyPreview {
    pub original_version: i32,
    pub original_uid: Option<String>,
    pub prepared_uid: String,
    pub source_revision: String,
    pub edition_revision: String,
    pub before: BTreeMap<String, u64>,
    pub impacts: Vec<Impact>,
}

fn inspect(src: &Connection, manifest: Option<&Manifest>) -> Result<CopyPreview, DbError> {
    let original_version = manifest.map_or_else(
        || super::super::migrate::library_migrations().len() as i32,
        |m| m.library_version,
    );
    let audit = audit::inspect_at(src, Some(original_version))?;
    let original_uid = (original_version >= 22).then(|| audit.uid.clone());
    if manifest.is_some_and(|m| m.library_uid != original_uid) {
        return Err(DbError::Conflict("备份原始身份与清单不一致"));
    }
    let mut impacts = history::copy_impacts(src)?;
    impacts.extend(relations::copy_impacts(src)?);
    impacts.sort_by(|a, b| (&a.label, a.side, a.count).cmp(&(&b.label, b.side, b.count)));
    Ok(CopyPreview {
        original_version,
        original_uid,
        prepared_uid: audit.uid,
        source_revision: audit.revision,
        edition_revision: audit.edition_revision,
        before: audit.counts,
        impacts,
    })
}

/// 只读预览另存时无法带入的来源历史及失效关系。必须传入本次 backup::prepare 返回的清单。
pub fn preview_copy(src: &Connection, manifest: &Manifest) -> Result<CopyPreview, DbError> {
    check_connection_files(src)?;
    let tx = src.unchecked_transaction()?;
    let preview = inspect(&tx, Some(manifest))?;
    tx.commit()?;
    Ok(preview)
}

/// 为已经预览并明确确认的原包生成全新索引。新身份只由本过程签发。
/// 宿主仍须重验原包内容、待用目录和实际根归属，再持久化返回的候选状态。
pub fn prepare_confirmed_copy(
    src: &Connection,
    manifest: &Manifest,
    preview: &CopyPreview,
    destination: &Path,
) -> Result<Candidate, DbError> {
    prepare(src, Some((manifest, preview)), destination)
}

/// 为没有失效项的已校验库生成隔离副本。有历史影响时只能走另存预览与确认。
/// 从备份包另存一律使用 preview_copy 和 prepare_confirmed_copy 绑定原包版本与 UID。
pub fn prepare_copy(src: &Connection, destination: &Path) -> Result<Candidate, DbError> {
    prepare(src, None, destination)
}

fn prepare(
    src: &Connection,
    confirmation: Option<(&Manifest, &CopyPreview)>,
    destination: &Path,
) -> Result<Candidate, DbError> {
    check_connection_files(src)?;
    let tx = src.unchecked_transaction()?;
    let current = inspect(&tx, confirmation.map(|(manifest, _)| manifest))?;
    match confirmation {
        Some((_, expected)) if &current != expected => {
            return Err(DbError::Conflict("另存原包或影响已变化，请重新预览"));
        }
        None if !current.impacts.is_empty() => {
            return Err(DbError::Conflict("请先预览并确认另存历史的处理范围"));
        }
        _ => {}
    }

    let uid = random_uid()?;
    if current.prepared_uid == uid {
        return Err(DbError::Conflict("另存库身份重复"));
    }
    let candidate = staging::build(&tx, destination, &uid, 1, Side::Moved, |db| {
        history::reset_copy(db, &uid)?;
        super::reading::apply(db, Side::Moved)?;
        db.execute(
            "UPDATE scan_runs SET status='cancelled' WHERE status='running'",
            [],
        )?;
        audit::check_copy(&tx, db)
    })?;
    if current.edition_revision != candidate.edition_revision {
        return Err(DbError::Conflict("另存库的版本发生变化"));
    }
    tx.commit()?;
    Ok(candidate)
}
