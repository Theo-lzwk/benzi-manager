//! 按完整内容根拆分单个已登记的库。这里只产生待核验的副本，不移动内容或发布登记。
//!
//! 宿主保管预览、决定与日志，负责再次核对窗口、登记、物理根在线及数据目录归属。
//! 确认前须冻结写入口和调度器，直到发布结束。恢复时仍须复核原库和两份副本。

mod audit;
mod copy;
mod history;
mod ownership;
pub(super) mod reading;
mod relations;
mod staging;

pub use copy::{prepare_confirmed_copy, prepare_copy, preview_copy, CopyPreview};
pub(super) use staging::record;
pub use staging::{stage, verify, verify_candidate, Candidate, Staged};

pub(super) fn restore_revision(db: &Connection) -> Result<String, DbError> {
    Ok(audit::inspect(db)?.revision)
}

use super::registration;
use crate::error::DbError;
use ownership::Split;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 预览和提交都使用从宿主当前登记取得的身份。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub uid: String,
    pub generation: u64,
    pub registry_revision: u64,
}

/// 两个独立目的库。整数 ID 只在各自库中有效。
#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Retained,
    Moved,
}

impl Side {
    fn directory(self) -> &'static str {
        match self {
            Side::Retained => "retained",
            Side::Moved => "moved",
        }
    }
}

/// 只有同时允许两侧保留的对象才能选 Both。
#[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    Retained,
    Moved,
    Both,
    /// 原组合在两侧都不再成立，仅在旧快照中保留记录。
    AcknowledgeLoss,
}

impl Choice {
    /// 判断本条人工决定是否允许给定一侧保留。
    pub fn includes(self, side: Side) -> bool {
        matches!(
            (self, side),
            (Choice::Both, _) | (Choice::Retained, Side::Retained) | (Choice::Moved, Side::Moved)
        )
    }
}

/// 一个必须明确处理的冲突。key 是本次预览内的唯一标识。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Conflict {
    pub key: String,
    pub label: String,
    pub count: u64,
    pub allowed: Vec<Choice>,
}

/// 明示不可歧义的保留、保护、移除或重建数量。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Impact {
    pub label: String,
    pub count: u64,
    pub side: Option<Side>,
}

#[derive(Default)]
struct PreviewData {
    conflicts: Vec<Conflict>,
    impacts: Vec<Impact>,
}

/// 使用列表接收决定，避免重复键在反序列化时被覆盖。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub key: String,
    pub choice: Choice,
}

type Choices = BTreeMap<String, Choice>;

/// 可在未决冲突前精确核对的版本归属与作品计数。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Projection {
    pub uid: String,
    pub generation: u64,
    pub roots: BTreeSet<i64>,
    pub works: u64,
    pub editions: u64,
    pub missing: u64,
    pub unreadable: u64,
    pub progress: u64,
    pub reading_sessions: u64,
    pub edition_favorites: u64,
    pub page_marks: u64,
}

/// 只读预览。修订只作本地变更检测，不能作为授权凭据。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreviewDetails {
    pub operation_id: String,
    pub source: Binding,
    pub source_revision: String,
    pub edition_revision: String,
    pub required_bytes: u64,
    pub before: BTreeMap<String, u64>,
    pub retained: Projection,
    pub moved: Projection,
    pub shared_works: BTreeSet<i64>,
    pub conflicts: Vec<Conflict>,
    pub impacts: Vec<Impact>,
}

/// 宿主只向客户端展示必要信息，确认时取回宿主持有的原件。
#[derive(Clone, Debug, Deserialize, Serialize, Eq, PartialEq)]
#[serde(transparent)]
pub struct Preview(PreviewDetails);

impl Preview {
    /// 读取已锁定的预览摘要。
    pub fn details(&self) -> &PreviewDetails {
        &self.0
    }

    /// 检查本次预览的决定集合。提交时会重新核对预览和决定。
    pub fn check_decisions(&self, decisions: &[Decision]) -> Result<(), DbError> {
        self.choices(decisions).map(drop)
    }

    fn choices(&self, decisions: &[Decision]) -> Result<Choices, DbError> {
        let mut choices = Choices::new();
        for decision in decisions {
            if choices
                .insert(decision.key.clone(), decision.choice)
                .is_some()
            {
                return Err(DbError::InvalidArgument("拆分决定重复"));
            }
        }
        if choices.len() != self.0.conflicts.len()
            || self.0.conflicts.iter().any(|item| {
                !choices
                    .get(&item.key)
                    .is_some_and(|v| item.allowed.contains(v))
            })
        {
            return Err(DbError::InvalidArgument(
                "拆分决定缺失、多余或不适用于该对象",
            ));
        }
        Ok(choices)
    }

    fn recheck(&self, src: &Connection, binding: &Binding) -> Result<Split, DbError> {
        let (current, split) = inspect(
            src,
            binding,
            &self.0.moved.roots.iter().copied().collect::<Vec<_>>(),
            &self.0.operation_id,
            &self.0.moved.uid,
        )?;
        if &current != self {
            return Err(DbError::Conflict("拆分预览已过期，请重新检查"));
        }
        Ok(split)
    }
}

/// 预览不创建目录、快照、任务或登记。必须使用已有的主库连接。
pub fn preview(
    src: &Connection,
    binding: &Binding,
    moved_roots: &[i64],
) -> Result<Preview, DbError> {
    preview_with(src, binding, moved_roots, |_, _| Ok(())).map(|(preview, ())| preview)
}

/// 在同一次只读预览中补充窗口显示信息。显示数据不参与持久确认或操作日志。
pub fn preview_with<T>(
    src: &Connection,
    binding: &Binding,
    moved_roots: &[i64],
    display: impl FnOnce(&Connection, &PreviewDetails) -> Result<T, DbError>,
) -> Result<(Preview, T), DbError> {
    super::check_connection_files(src)?;
    let tx = src.unchecked_transaction()?;
    let (preview, _) = inspect(&tx, binding, moved_roots, &random_uid()?, &random_uid()?)?;
    let display = display(&tx, preview.details())?;
    tx.commit()?;
    Ok((preview, display))
}

fn inspect(
    src: &Connection,
    binding: &Binding,
    moved_roots: &[i64],
    operation_id: &str,
    new_uid: &str,
) -> Result<(Preview, Split), DbError> {
    if !issued_id(operation_id)
        || !issued_id(new_uid)
        || new_uid == binding.uid
        || operation_id == new_uid
        || operation_id == binding.uid
        || binding.registry_revision == 0
        || binding.generation == 0
    {
        return Err(DbError::InvalidArgument("拆分身份、登记修订或代次无效"));
    }
    let generation = binding
        .generation
        .checked_add(1)
        .ok_or(DbError::InvalidArgument("资料库代次溢出"))?;
    let audit = audit::inspect(src)?;
    if audit.uid != binding.uid || !audit::generation_matches(src, binding.generation)? {
        return Err(DbError::Conflict("登记与拆分源库身份或代次不符"));
    }
    let split = Split::load(src, moved_roots, new_uid)?;
    let mut out = PreviewData::default();
    split.preview(src, &mut out)?;
    history::preview(src, &split, &mut out)?;
    relations::preview(src, &split, &mut out)?;
    out.conflicts.sort_by(|a, b| a.key.cmp(&b.key));
    if out
        .conflicts
        .windows(2)
        .any(|pair| pair[0].key == pair[1].key)
        || out
            .conflicts
            .iter()
            .any(|item| item.key.is_empty() || item.allowed.is_empty())
    {
        return Err(DbError::Conflict("不可识别的拆分冲突"));
    }
    // 不依赖 SQLite 遍历顺序或分组哈希表的随机种子。
    out.impacts
        .sort_by(|a, b| (&a.label, a.side, a.count).cmp(&(&b.label, b.side, b.count)));
    let details = PreviewDetails {
        operation_id: operation_id.into(),
        source: binding.clone(),
        source_revision: audit.revision,
        edition_revision: audit.edition_revision,
        required_bytes: registration::required_space(src)?,
        before: audit.counts,
        retained: split.projection(src, Side::Retained, generation)?,
        moved: split.projection(src, Side::Moved, 1)?,
        shared_works: split.shared_works.clone(),
        conflicts: out.conflicts,
        impacts: out.impacts,
    };
    Ok((Preview(details), split))
}

// 与 db::repo::settings::initialize_meta 使用同样的 v4 UUID 形式。
fn issued_id(id: &str) -> bool {
    registration::is_id(id)
        && id.as_bytes()[12] == b'4'
        && matches!(id.as_bytes()[16], b'8' | b'9' | b'a' | b'b')
}

fn random_uid() -> Result<String, DbError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(DbError::Random)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub(super) fn uuid(uid: &str) -> Result<String, DbError> {
    if !registration::is_id(uid) {
        return Err(DbError::InvalidArgument("另存库身份格式无效"));
    }
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &uid[..8],
        &uid[8..12],
        &uid[12..16],
        &uid[16..20],
        &uid[20..]
    ))
}
