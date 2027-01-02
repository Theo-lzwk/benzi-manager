use super::{LocalImportRules, TagId, TagNamespace, WorkId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingMode {
    Manual,
    Learning,
    Curated,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingAnswer {
    Favorite,
    Later,
    Never,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingAction {
    Clarify,
    Add,
    AddAndFavorite,
    Ignore,
    Block,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingState {
    Clarify,
    Manual,
    Eligible,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingStatus {
    Disabled,
    Empty,
    Unavailable,
    Ready,
    Conflict,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ReadingApplied {
    Committed,
    Replay,
    AlreadyAdded,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ReadingOperation {
    Select {
        action: ReadingAction,
        ids: Vec<String>,
    },
    Automatic {},
    Respond {
        original: String,
        tag: TagId,
        answer: ReadingAnswer,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", tag = "kind", deny_unknown_fields)]
pub enum ReadingCommand {
    Configure {
        mode: ReadingMode,
        authorized: Vec<TagNamespace>,
    },
    Favorite {
        tag: TagId,
        value: bool,
    },
    Unblock {
        #[ts(type = "number")]
        id: i64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingSubmitArgs {
    pub work_id: WorkId,
    pub operation_id: String,
    pub revision: String,
    pub action: ReadingOperation,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingConfigureArgs {
    pub operation_id: String,
    pub revision: String,
    pub command: ReadingCommand,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingFormal {
    pub id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub source: String,
    pub confirmed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingCandidate {
    pub id: String,
    pub namespace: Option<TagNamespace>,
    pub name: String,
    pub target_id: Option<TagId>,
    pub raw_tags: Vec<String>,
    #[ts(type = "number[]")]
    pub pending_ids: Vec<i64>,
    pub state: ReadingState,
    pub reason: String,
    pub actions: Vec<ReadingAction>,
    pub single_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingSnapshot {
    pub suggestions: Vec<super::sourced::SuggestionDto>,
    pub work_id: WorkId,
    pub revision: String,
    pub formal: Vec<ReadingFormal>,
    pub candidates: Vec<ReadingCandidate>,
    #[ts(type = "Record<string, number>")]
    pub counts: BTreeMap<String, usize>,
    pub remaining: usize,
    pub mode: ReadingMode,
    pub can_automatic: bool,
    pub status: ReadingStatus,
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingOutcome {
    pub snapshot: ReadingSnapshot,
    pub applied: ReadingApplied,
    pub prompts: Vec<TagId>,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingTarget {
    pub tag: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub favorite: bool,
    pub silenced: bool,
    #[ts(type = "number")]
    pub works: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingBlock {
    #[ts(type = "number")]
    pub id: i64,
    pub tag: Option<TagId>,
    pub namespace: String,
    pub key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadingSettings {
    pub revision: String,
    pub mode: ReadingMode,
    pub authorized: Vec<TagNamespace>,
    pub rules: Option<LocalImportRules>,
    pub targets: Vec<ReadingTarget>,
    pub blocks: Vec<ReadingBlock>,
    pub replay: bool,
}
