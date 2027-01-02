//! 桌面窗口选择。序号使用规范十进制字符串，避免经 JavaScript 往返时丢失精度。
use super::*;

/// 只接受宿主签发的完整上下文，不接受客户端提供的窗口名。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryContext {
    pub library_uid: String,
    pub data_generation: String,
    pub selection_epoch: String,
}

/// 未选择时也可获取版本号与受限原因。仅 legacy 允许导入无前缀的旧偏好。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DesktopBootstrap {
    pub version: String,
    pub context: Option<LibraryContext>,
    pub legacy: bool,
    pub theme: Option<String>,
    pub fault: Option<IpcError>,
    pub update_unavailable: Option<String>,
}

/// 预设不影响身份和目录。
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum LibraryPreset {
    Doujin,
    Manga,
    Ebook,
}

/// 仅包含允许编辑的资料库属性。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryAppearance {
    pub display_name: String,
    pub preset: LibraryPreset,
    pub icon: String,
    pub theme: Option<String>,
}

/// 索引不可读与空库区分，离线根仍可查阅已有索引。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DesktopLibrary {
    pub library_uid: String,
    pub data_generation: String,
    pub appearance: LibraryAppearance,
    pub order: u32,
    pub work_count: Option<String>,
    pub offline: bool,
    pub unavailable: Option<IpcError>,
}

/// 固定选择仅接受已登记身份。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum LibraryStartup {
    Last,
    Fixed(String),
    Choose,
}

/// 登记修订与列表在同一快照中返回。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DesktopLibraries {
    pub revision: String,
    pub context: Option<LibraryContext>,
    pub startup: LibraryStartup,
    pub last_uid: Option<String>,
    pub libraries: Vec<DesktopLibrary>,
}

/// 新建空库后，通过选中库的既有根目录命令进行归属核验。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum LibraryEdit {
    Create(LibraryAppearance),
    Update {
        #[serde(rename = "libraryUid")]
        library_uid: String,
        appearance: LibraryAppearance,
    },
    Reorder(Vec<String>),
    Startup(LibraryStartup),
}

/// 提交管理操作时必须回传期望登记修订。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryManagement {
    pub revision: String,
    pub operation: LibraryEdit,
}

/// 切换或释放目标。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryTarget {
    pub library_uid: String,
}

/// 仅当前窗口、当前选择可使用。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SwitchTicket {
    pub ticket: String,
}

/// 解除登记前取得影响清单。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetachTarget {
    pub library_uid: String,
    pub revision: String,
}

/// 任务和会话来自目标索引。解除只取消登记，不删除数据。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDetachPreview {
    pub token: String,
    pub library_uid: String,
    pub revision: String,
    pub display_name: String,
    pub active_jobs: String,
    pub remote_sessions: String,
    pub current: bool,
    pub last_library: bool,
}

/// 只有显式同意且预览仍有效才执行解除。
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetachConfirmation {
    pub library_uid: String,
    pub revision: String,
    pub token: String,
    pub confirmed: bool,
}
