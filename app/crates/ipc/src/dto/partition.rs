use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 操作类型，另存只能建立新身份。
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum PartitionMode {
    Split,
    Restore,
    Copy,
}

/// 最后一项明确接受组合失效。
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum PartitionChoice {
    Retained,
    Moved,
    Both,
    AcknowledgeLoss,
}

/// 拆分传入完整根编号，恢复和另存传入备份文件。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionRequest {
    pub mode: PartitionMode,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub name: Option<String>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub path: Option<String>,
    pub roots: Vec<String>,
}

/// 按版本归属的计数，备份未提供的指标为 null。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionCounts {
    pub roots: Vec<String>,
    pub works: String,
    pub editions: String,
    pub missing: Option<String>,
    pub unreadable: Option<String>,
    pub progress: Option<String>,
    pub reading_sessions: Option<String>,
    pub edition_favorites: Option<String>,
    pub page_marks: Option<String>,
}

/// 仅在原窗口展示的待决定对象。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionConflict {
    pub key: String,
    pub label: String,
    pub subject: String,
    pub count: String,
    pub allowed: Vec<PartitionChoice>,
}

/// 已知影响和处理数量。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionImpact {
    pub side: Option<String>,
    pub label: String,
    pub count: String,
}

/// 预览只返回显示信息和短期票据。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionPreview {
    pub token: String,
    pub mode: PartitionMode,
    pub name: Option<String>,
    pub target_uid: Option<String>,
    pub original_uid: Option<String>,
    pub original_version: Option<i32>,
    pub required_bytes: String,
    pub retained: Option<PartitionCounts>,
    pub moved: Option<PartitionCounts>,
    pub conflicts: Vec<PartitionConflict>,
    pub impacts: Vec<PartitionImpact>,
}

/// 按键提交明确决定。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionDecision {
    pub key: String,
    pub choice: PartitionChoice,
}

/// 无身份旧包必须显式认领。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionConfirmation {
    pub token: String,
    pub confirmed: bool,
    pub decisions: Vec<PartitionDecision>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub target_uid: Option<String>,
    pub claim_legacy: bool,
}

/// 只在发起文档有效的重启票据。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionTicket {
    pub ticket: String,
}

/// 重启前的待执行状态和重启后的最终结果。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PartitionStatus {
    pub operation_id: String,
    pub phase: String,
    pub message: String,
    pub source_uid: Option<String>,
    pub new_uid: Option<String>,
}
