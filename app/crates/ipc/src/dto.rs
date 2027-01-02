#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    Installed,
    Portable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdateStatus {
    UpToDate,
    Available,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Downloading,
    Installing,
}

use crate::IpcError;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

mod desktop;
mod partition;
mod reading;
pub use desktop::*;
pub use partition::*;
pub use reading::*;

/// 用户决定的关窗动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CloseAction {
    Tray,
    Exit,
    Cancel,
}

/// 处理主窗口关闭请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WindowCloseArgs {
    pub action: CloseAction,
}

/// 设置非全屏时的窗口装饰。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct WindowDecorationsArgs {
    pub decorated: bool,
}

/// 设置主窗口全屏状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SetFullscreenArgs {
    pub fullscreen: bool,
}

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, TS)]
        #[serde(transparent)]
        pub struct $name(#[ts(type = "number")] pub i64);
    )+};
}

ids!(WorkId, EditionId, RootId, VolumeId, TagId, JobId);

macro_rules! wire_enums {
    ($($name:ident { $($variant:ident),+ $(,)? })+) => {$(
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }
    )+};
}

wire_enums! {
    RemoteRole { Admin, Reader }
    RemoteBindMode { Lan, Loopback }
    RemoteAddressKind { Lan, Tailscale, External, Loopback, Other }
    PageMatch { Exact, Near, Different, Unknown }
    MetadataTagStatus { New, Existing, Pending, Rejected, Skipped }
    GlossSource { Dictionary, Google }
    DuplicateKind { Exact, Versions, Suspected }
    PageFormat { Jpeg, Png, Webp, Gif, Avif, Bmp, Unknown }
    BusType { Usb, Sata, Nvme, Sas, Scsi, Virtual, Unknown }
    ScanMode { Incremental, Full, Verify }
    SortKey { Added, Title, Rating, LastRead, PageCount, Random }
    StatusFilter { Ok, Missing, All }
    FacetStatus { Ok, Missing }
    EditionStatus { Ok, Missing, Unreadable, Offline }
    EditionFormat { Folder, Zip, Cbz }
    TagNamespace { Author, Circle, Ip, Character, Content, Language, Group, Attribute, Source, Type, Personal }
    TagSource { Manual, Plugin, Rule, Folder, Filename }
    RatingSource { Manual, Folder }
    SeriesSource { Manual, Folder, Rule }
    DirKind { Book, Category, Multivolume, Other }
    FolderMeaning {
        None, Acquired, Event, Rating, Author, Circle, Type, PersonalTag,
        Series, Single, AuthorContainer, TopicContainer, Ignore,
    }
    FolderRuleSource { Manual, Suggested }
    ScanPhase { Listing, Checking, Ingesting, Fingerprinting }
    ScanStatus { Ok, Partial, Failed, Cancelled }
    ServicesState { Starting, Ready, Failed }
    JobPhase { Scan, Cover, Fingerprint, Verify, FolderRules, ThumbsGc, RestoreIndex, AdCheck }
    AppLogLevel { Error, Warn, Info }
    LogLevel { Info, Debug }
    RootOfflineReason { VolumeOffline, RootMissing }
    HistoryUnavailable { VolumeOffline, RootMissing, Missing }
    SuggestionOrigin { Filename, Title, Online, Local }
    LocalMappingAction { Map, Block, Clear }
    LocalTermStatus { Mapped, Blocked, Ambiguous, Known, Pending }
    LocalImportMode { Skip, Pending, Auto }
    LocalImportCommand { Pause, Resume, Cancel, Retry }
}

// 兼容旧版 RootDto 往返。外层 None 仅表示旧数据缺字段，内层 None 表示显式 null。
fn present_copy_time<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(deserializer).map(Some)
}

/// 实际从索引移除的版本和作品数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PruneMissingResult {
    #[ts(type = "number")]
    pub editions_removed: u64,
    #[ts(type = "number")]
    pub works_removed: u64,
}

/// 只允许从原候选行原样传回。短期凭据不暴露库内阅读身份。
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TagSelection {
    pub tag_id: TagId,
    pub namespace: TagNamespace,
    pub name: String,
    pub token: String,
}

/// 仅关联已选条目，禁止附带新建参数。
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddExistingTagArgs {
    pub work_id: WorkId,
    pub selection: TagSelection,
}

/// 一个目标标签，全部作品在同一事务中核验和添加。
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorksExistingTagArgs {
    pub work_ids: Vec<WorkId>,
    pub selection: TagSelection,
}

/// 单个标签的预检凭据须由用户明确确认，拒绝附带批量或级联选项。
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TagDeleteArgs {
    pub selection: TagSelection,
    pub token: String,
    pub confirmed: bool,
}

macro_rules! wire_structs {
    ($($name:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),+ $(,)? })+) => {$(
        #[derive(Clone, Debug, Deserialize, PartialEq, Serialize, TS)]
        #[serde(rename_all = "camelCase")]
        pub struct $name {
            $($(#[$attr])* pub $field: $ty),+
        }
    )+};
}

fn default_expand() -> bool {
    true
}

wire_structs! {
    RemoteAddressCandidate {label:String,url:String,kind:RemoteAddressKind,recommended:bool}
    RemoteServerStatus {#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] guest_enabled:Option<bool>,running:bool,enabled:bool,bind_mode:RemoteBindMode,port:u16,external_url:Option<String>,trust_proxy:bool,server_name:String,has_password:bool,active_sessions:u32,addresses:Vec<RemoteAddressCandidate>,last_error:Option<String>}
    RemoteSettingsArgs {#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] guest_enabled:Option<bool>,#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] guest_password:Option<String>,enabled:bool,bind_mode:RemoteBindMode,port:u16,external_url:Option<String>,trust_proxy:bool,server_name:String,new_password:Option<String>,revoke_sessions_on_password_change:bool}
    RemoteSettingsResult {status:RemoteServerStatus,generated_pin:Option<String>}
    RemotePairingArgs {#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] role:Option<RemoteRole>,base_url:String,#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] force_refresh:Option<bool>}
    RemotePinRevealArgs {role:RemoteRole}
    RemotePinResult {pin:Option<String>}
    RemotePinRegenerateArgs {#[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional)] role:Option<RemoteRole>,revoke_sessions:bool}
    RemotePairingDto {pair_url:String,#[ts(type="number")] expires_at:i64,ttl_secs:u32,qr:QrMatrixDto}
    QrMatrixDto {size:u32,modules:String}
    RemoteRevokeArgs {#[ts(type="number | null")] session_id:Option<i64>}
    RemoteLibraryDto {library_uid:String,data_generation:String,name:String}
    RemoteGrantDto {library_uid:String,data_generation:String,role:RemoteRole}
    RemoteSessionGrantsDto {#[ts(type="number")] session_id:i64,grants:Vec<RemoteGrantDto>}
    RemotePermissionsDto {revision:String,libraries:Vec<RemoteLibraryDto>,defaults:Vec<RemoteGrantDto>,sessions:Vec<RemoteSessionGrantsDto>}
    RemotePermissionsArgs {revision:String,#[serde(deserialize_with="serde::Deserialize::deserialize")] #[ts(type="number | null")] session_id:Option<i64>,grants:Vec<RemoteGrantDto>}
    RemoteSessionDto {role:RemoteRole,online:bool,permanent:bool,device_id:Option<String>,#[ts(type="number")] id:i64,device_name:String,user_agent:String,#[ts(type="number")] created_at:i64,#[ts(type="number")] last_seen_at:i64,#[ts(type="number")] expires_at:i64}
    UpdateCheckResult {
        status: UpdateStatus, current_version: String, version: Option<String>, date: Option<String>, body: Option<String>, install_mode: InstallMode,
    }
    UpdateProgressEvent {
        #[ts(type = "number")]
        downloaded: u64,
        #[ts(type = "number | null")]
        total: Option<u64>,
        phase: UpdatePhase,
    }
    AppInfo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        install_mode: Option<InstallMode>,
        version: String,
        data_dir: String,
        library: Option<String>,
        library_readable: bool,
        schema_version: u32,
        services: ServicesStatus,
    }
    ServicesStatus {
        state: ServicesState,
        error: Option<IpcError>,
    }
    VolumeDto {
        id: VolumeId,
        serial_hex: String,
        label: Option<String>,
        mount_path: Option<String>,
        online: bool,
        bus_type: BusType,
        seek_penalty: Option<bool>,
    }
    IndexCopyInfo {
        #[ts(type = "number")]
        written_at: i64,
        works: u32,
        editions: u32,
    }
    RootDto {
        #[ts(optional = nullable)]
        index_copy: Option<IndexCopyInfo>,
        // 旧前端夹具可省略；线上始终序列化为值或 null。
        #[ts(optional = nullable)]
        pending_index_copy: Option<IndexCopyInfo>,
        id: RootId,
        volume_id: VolumeId,
        display_name: String,
        path: Option<String>,
        last_known_path: String,
        online: bool,
        // 旧前端夹具可省略；线上始终序列化为值或 null。
        #[ts(optional = nullable)]
        offline_reason: Option<RootOfflineReason>,
        enabled: bool,
        #[ts(type = "number")]
        edition_count: u64,
        #[ts(type = "number")]
        missing_count: u64,
        #[ts(type = "number | null")]
        last_full_scan_at: Option<i64>,
        #[ts(type = "number | null")]
        last_check_at: Option<i64>,
        #[serde(default, deserialize_with = "present_copy_time", skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable, type = "number | null")]
        index_copy_at: Option<Option<i64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional = nullable)]
        index_copy_protected: Option<bool>,
        scanning: bool,
    }
    CollectionArgs {
        #[ts(type = "number")]
        id: i64,
    }
    CollectionMoveArgs {
        #[ts(type = "number")]
        id: i64,
        position: u32,
    }
    CollectionCreateArgs {
        name: String,
        query: LibraryQuery,
    }
    CollectionUpdateArgs {
        #[ts(type = "number")]
        id: i64,
        #[ts(optional = nullable)]
        name: Option<String>,
        #[ts(optional = nullable)]
        query: Option<LibraryQuery>,
    }
    PreviewCover { edition_id: EditionId, cover_rev: Option<String> }
    SmartCollection {
        #[ts(optional)]
        preview_covers: Option<Vec<PreviewCover>>,
        #[ts(type = "number")]
        id: i64,
        name: String,
        query: LibraryQuery,
        tags: Vec<TagDto>,
        series_name: Option<String>,
        missing_tags: Vec<String>,
        #[ts(type = "number")]
        count: u64,
    }
    LibraryQuery {
        #[serde(default = "default_expand")]
        expand_aliases: bool,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        text: Option<String>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        root_id: Option<RootId>,
        include_tags: Vec<TagId>,
        exclude_tags: Vec<TagId>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        rating_min: Option<i32>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        rating_max: Option<i32>,
        unrated: bool,
        formats: Vec<EditionFormat>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[ts(type = "number | null")]
        series_id: Option<i64>,
        status: StatusFilter,
        sort: SortKey,
        descending: bool,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[ts(type = "number | null")]
        random_seed: Option<u64>,
    }
    LibraryQueryResult {
        ids: Vec<WorkId>,
        #[ts(type = "number")]
        total: u64,
    }
    LibraryFacets {
        #[ts(type = "number")]
        total: u64,
        formats: Vec<FormatCount>,
        statuses: Vec<StatusCount>,
        roots: Vec<RootCount>,
        ratings: Vec<RatingCount>,
        series: Vec<SeriesCount>,
        tags: Vec<TagCount>,
    }
    FormatCount {
        format: EditionFormat,
        #[ts(type = "number")]
        count: u64,
    }
    StatusCount {
        status: FacetStatus,
        #[ts(type = "number")]
        count: u64,
    }
    RootCount {
        root_id: RootId,
        #[ts(type = "number")]
        count: u64,
    }
    RatingCount {
        bucket: Option<u8>,
        #[ts(type = "number")]
        count: u64,
    }
    SeriesCount {
        #[ts(type = "number")]
        series_id: i64,
        name: String,
        #[ts(type = "number")]
        count: u64,
    }
    TagCount {
        tag: TagDto,
        #[ts(type = "number")]
        count: u64,
    }
    TagChip {
        id: TagId,
        namespace: TagNamespace,
        name: String,
        source: TagSource,
    }
    WorkCard {
        id: WorkId,
        title: String,
        rating: Option<i32>,
        primary_edition_id: EditionId,
        format: EditionFormat,
        page_count: u32,
        status: EditionStatus,
        cover_rev: String,
        tags: Vec<TagChip>,
        #[ts(type = "number")]
        added_at: i64,
        #[ts(type = "number | null")]
        last_read_at: Option<i64>,
        progress_page: Option<u32>,
    }
    EditionDto {
        id: EditionId,
        root_id: RootId,
        rel_path: String,
        format: EditionFormat,
        #[ts(type = "number")]
        size_bytes: u64,
        page_count: u32,
        status: EditionStatus,
        fingerprint: Option<String>,
        #[ts(type = "number")]
        added_at: i64,
        #[ts(type = "number | null")]
        missing_since: Option<i64>,
    }
    WorkDetail {
        card: WorkCard,
        editions: Vec<EditionDto>,
        tags: Vec<WorkTagDto>,
        series: Vec<WorkSeriesDto>,
        folder_path: Vec<String>,
        #[ts(type = "number | null")]
        acquired_at: Option<i64>,
        rating_source: Option<RatingSource>,
        #[serde(default)]
        #[ts(optional = nullable)]
        notes: Option<String>,
        #[serde(default)]
        #[ts(optional = nullable, type = "number | null")]
        notes_updated_at: Option<i64>,
    }
    TagDto {
        id: TagId,
        namespace: TagNamespace,
        name: String,
        #[ts(type = "number")]
        work_count: u64,
    }
    WorkTagDto {
        tag: TagDto,
        source: TagSource,
        confidence: f64,
        confirmed: bool,
    }
    SeriesListArgs { query: Option<String>, limit: Option<u32> }
    SeriesMembersArgs {
        #[ts(type = "number")]
        series_id: i64,
    }
    SeriesCoverArgs {
        #[ts(type = "number")]
        series_id: i64,
        edition_id: Option<EditionId>,
    }
    SeriesRenameArgs {
        #[ts(type = "number")]
        series_id: i64,
        name: String,
    }
    SeriesDto {
        #[ts(optional)]
        preview_covers: Option<Vec<PreviewCover>>,
        // 旧调用方可省略封面，实际响应始终包含值或 null。
        #[ts(optional = nullable)]
        cover_edition_id: Option<EditionId>,
        #[ts(optional = nullable)]
        cover_rev: Option<String>,
        #[ts(type = "number")]
        series_id: i64,
        name: String,
        #[ts(type = "number")]
        work_count: i64,
    }
    WorkSetSeriesArgs { work_id: WorkId, name: String, ordinal: Option<f64> }
    WorkRemoveSeriesArgs {
        work_id: WorkId,
        #[ts(type = "number")]
        series_id: i64,
    }
    WorksSeriesArgs { work_ids: Vec<WorkId>, name: String, auto_ordinal: bool }
    WorkSeriesDto {
        #[ts(type = "number")]
        series_id: i64,
        name: String,
        ordinal: Option<f64>,
        source: SeriesSource,
    }
    FolderRuleDto {
        meaning: FolderMeaning,
        value: Option<String>,
        source: FolderRuleSource,
    }
    FolderNodeDto {
        root_id: RootId,
        rel_path: String,
        name: String,
        kind: DirKind,
        #[ts(type = "number")]
        book_count: u64,
        has_children: bool,
        rule: Option<FolderRuleDto>,
        suggested: Option<FolderRuleDto>,
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        suggested_tags: Option<Vec<String>>,
    }
    OpenEditionResult {
        #[serde(skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        work_id: Option<WorkId>,
        edition_id: EditionId,
        page_count: u32,
        start_page: u32,
        rev: String,
    }
    JobsSummary {
        #[ts(type = "[number, number, number, number]")]
        queued: (u64, u64, u64, u64),
        #[ts(type = "number")]
        running: u64,
        #[ts(type = "number")]
        failed: u64,
        paused: bool,
        applying_folder_rules: bool,
        phases: Vec<PhaseProgress>,
    }
    PhaseProgress {
        phase: JobPhase,
        #[ts(type = "number")]
        queued: u64,
        #[ts(type = "number")]
        running: u64,
        #[ts(type = "number")]
        done: u64,
        #[ts(type = "number")]
        failed: u64,
    }
    AppLogArgs { level: AppLogLevel, message: String }
    Settings {
        #[ts(optional)]
        #[serde(default)]
        library_index_copy: Option<bool>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        scan_threads: Option<u32>,
        watch_quiet_secs: u32,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        thumb_threads: Option<u32>,
        thumb_size: u32,
        thumb_quality: u8,
        heart_ratings: (u8, u8, u8),
        log_level: LogLevel,
        #[serde(default)]
        suggest_auto_accept: Vec<TagNamespace>,
    }
    WorkOnlineRefDto {
        provider: String,
        external_id: String,
        extra_json: Option<String>,
        #[ts(type = "number")]
        fetched_at: i64,
    }
    MetadataSearchArgs {
        work_id: WorkId,
        query: String,
        providers: Vec<String>,
    }
    MetadataCandidateDto {
        provider: String,
        external_id: String,
        extra_json: Option<String>,
        title: String,
        title_jpn: Option<String>,
        category: Option<String>,
        page_count: Option<u32>,
        language: Option<String>,
        #[ts(type = "number | null")]
        posted_at: Option<i64>,
        tags_preview: Vec<String>,
        page_match: PageMatch,
        related_providers: Vec<String>,
    }
    SourceErrorDto {
        provider: String,
        code: crate::ErrorCode,
        message: String,
    }
    MetadataSearchResult {
        candidates: Vec<MetadataCandidateDto>,
        errors: Vec<SourceErrorDto>,
    }
    MetadataPreviewArgs {
        work_id: WorkId,
        provider: String,
        external_id: Option<String>,
        extra_json: Option<String>,
        direct_input: Option<String>,
    }
    MetadataTagDiffDto {
        raw_tag: String,
        namespace: Option<TagNamespace>,
        name: String,
        status: MetadataTagStatus,
        reason: String,
        provider: String,
        default_selected: bool,
        online_alias: Option<String>,
    }
    MetadataPreviewDto {
        provider: String,
        external_id: String,
        extra_json: Option<String>,
        title: String,
        title_jpn: Option<String>,
        category: Option<String>,
        page_count: Option<u32>,
        tags: Vec<MetadataTagDiffDto>,
    }
    MetadataApplyTag {
        raw_tag: String,
    }
    MetadataApplyArgs {
        work_id: WorkId,
        provider: String,
        external_id: String,
        extra_json: Option<String>,
        tags: Vec<MetadataApplyTag>,
    }
    MetadataApplyResult {
        added_suggestions: u32,
        auto_accepted: u32,
        skipped: u32,
    }
    GallerySearchArgs { query: String }
    GalleryCandidate { title: String, gid: u32, token: String, pages: u32, language: String, uploaded: String }
    GalleryFetchArgs { work_id: WorkId, link: Option<String> }
    BackupSettings { directory: String, thumbnails: bool, interval_days: u8, keep: u32 }
    UiPreferences { entries: Vec<(String, String)> }
    BackupFile { path: String, #[ts(type = "number")] bytes: u64 }
    BackupPath { path: String }
    BackupPreview { created_at: String, version: String, #[ts(type = "number")] works: u64, token: String }
    RestoreBackupArgs { token: String, preferences: UiPreferences }
    BackupStartup { preferences: Option<UiPreferences>, failed: bool }
    OfflinePackDto {
        id: String, name: String, installed: bool, version: Option<String>,
        #[ts(type = "number")] item_count: u64, imported_at: Option<f64>,
        #[ts(type = "number")] bytes: u64, source_format: Option<String>
    }
    OfflinePackArgs { pack_id: String }
    OfflinePackImportArgs { pack_id: String, path: String }
    PluginToggleDto { id: String, enabled: bool }
    PluginsSetConfigArgs { sources: Vec<PluginToggleDto>, timeout_secs: u32, proxy_url: Option<String> }
    PluginSourceDto {
        id: String, name: String, description: String, supported_kinds: Vec<String>,
        allowed_hosts: Vec<String>, supports_search: bool, supports_direct_lookup: bool,
        offline: bool, enabled: bool
    }
    PluginsStateDto { online_enabled: bool, timeout_secs: u32, proxy_url: Option<String>, plugins: Vec<PluginSourceDto> }
    OnlineSettings { enabled: bool, new_tag_name: String, content_limit: u8 }
    LocalImportRules {
        archives: bool, author: LocalImportMode, circle: LocalImportMode, ip: LocalImportMode,
        character: LocalImportMode, language: LocalImportMode, content: LocalImportMode, attribute: LocalImportMode,
    }
    LocalImportSettings {
        library_uid: String, enabled: bool, on_scan: bool, rules: LocalImportRules, confirm_auto: bool,
        #[ts(optional,type="number")] revision: Option<i64>,
        #[ts(optional,type="number[]")] cancel_batch_ids: Option<Vec<i64>>,
    }
    LocalImportStatus {
        library_uid: String, enabled: bool, on_scan: bool, rules: LocalImportRules, auto_confirmed: bool,
        batches: Vec<LocalImportBatch>,
        #[ts(optional,type="number")] revision: Option<i64>,
        #[ts(optional,type="number[]")] cancellable_batch_ids: Option<Vec<i64>>,
    }
    LocalImportCounts {
        #[ts(type="number")] checked: i64,
        #[ts(type="number")] valid: i64,
        #[ts(type="number")] existing: i64,
        #[ts(type="number")] blocked: i64,
        #[ts(type="number")] pending: i64,
        #[ts(type="number")] added: i64,
        #[ts(type="number")] conflicts: i64,
        #[ts(type="number")] failed: i64,
        #[ts(type="number")] skipped: i64,
    }
    LocalImportBatch {
        #[ts(type="number")] id: i64,
        state: String, scope: String,
        #[ts(type="number")] created_at: i64,
        #[ts(type="number")] total: i64,
        counts: LocalImportCounts,
    }
    LocalImportSelection {
        library_uid: String,
        #[ts(optional)] check_id: Option<String>,
        #[serde(deserialize_with = "Deserialize::deserialize")] root_id: Option<RootId>,
        #[serde(deserialize_with = "Deserialize::deserialize")] directory: Option<String>, recursive: bool,
        work_ids: Vec<WorkId>, excluded_raw_tags: Vec<String>,
    }
    LocalImportDiscovery {
        sample: LocalImportSample,
        #[ts(type="number")] valid_works: i64,
        #[ts(type="number")] missing: i64,
        #[ts(type="number")] abnormal: i64,
        #[ts(type="number")] skipped: i64,
        issues: Vec<LocalImportWork>,
    }
    LocalImportRecalculate { selection: LocalImportSelection, token: String }
    LocalImportExecute { selection: LocalImportSelection, token: String, full: bool }
    LocalImportProgress { check_id: Option<String>, #[ts(type="number")] checked: i64, #[ts(type="number")] total: i64 }
    LocalImportCancelCheck { library_uid: String, check_id: String }
    LocalImportScope { library_uid: String, root_id: Option<RootId> }
    LocalImportSample {
        token: String, #[ts(type="number")] total: i64, works: Vec<LocalImportWork>, counts: LocalImportCounts,
    }
    LocalImportWork { work_id: WorkId, title: String, editions: Vec<LocalImportEvidence>, tags: Vec<LocalImportDiff> }
    LocalImportEvidence { edition_id: EditionId, source: String, status: String, reason: String }
    LocalImportDiff { namespace: String, name: String, raw_tag: String, action: String, reason: String }
    LocalImportStart { library_uid: String, root_id: Option<RootId>, token: String, full: bool }
    LocalImportStarted { #[ts(type="number")] batch_id: i64 }
    LocalImportControl { library_uid: String, #[ts(type="number")] batch_id: i64, action: LocalImportCommand }
    LocalImportUndoArgs { library_uid: String, #[ts(type="number")] batch_id: i64, confirm: bool }
    LocalImportUndo { #[ts(type="number")] removable: i64, #[ts(type="number")] protected: i64 }
    EhtagStatus { version: Option<String>, downloaded_at: Option<f64>, failed: bool }
    LocalMappingList { library_uid: String }
    LocalMappingSave {
        library_uid: String, changes: Vec<LocalMapping>,
        #[ts(optional,type="number")] revision: Option<i64>,
        #[ts(optional,type="number[]")] cancel_batch_ids: Option<Vec<i64>>,
    }
    LocalVocabulary {
        rows: Vec<LocalTerm>,
        #[ts(type="number")] revision: i64,
        #[ts(type="number[]")] cancellable_batch_ids: Vec<i64>,
    }
    LocalTerm {
        raw_tag: String, namespace: Option<TagNamespace>, name: String, status: LocalTermStatus,
        #[ts(type="number")] work_count: i64,
        target: Option<TagDto>, candidates: Vec<TagDto>, translation: Option<String>,
        #[ts(optional)] can_reset: Option<bool>,
    }
    TagsChangeArgs {
        library_uid: String, tag_id: TagId, old_name: String, old_namespace: TagNamespace,
        namespace: TagNamespace, name: String, token: Option<String>,
    }
    TagsChange {
        tag: TagDto, conflict: Option<TagDto>, raw_tags: Vec<String>, uncertain: Vec<String>,
        #[ts(optional,type="number")] history_works: Option<i64>,
        #[ts(type="number[]")] cancellable_batch_ids: Vec<i64>,
        token: String,
    }
    LocalMapping { raw_tag: String, action: LocalMappingAction, namespace: Option<TagNamespace>, name: Option<String> }
    OnlineListArgs { search: Option<String>, unmapped: bool }
    OnlineTag {
        namespace: String, raw: String, zh: Option<String>, encounters: u32,
        target: Option<TagDto>, pref: Option<String>,
    }
    OnlineMapArgs { namespace: String, raw: String, action: String, target: Option<String>, namespace_override: Option<TagNamespace> }

    DuplicatesListArgs { kind: Option<DuplicateKind>, include_ignored: bool }
    DuplicatesIgnoreArgs { kind: DuplicateKind, key: String, members: Vec<EditionId> }
    DuplicatesUnignoreArgs { kind: DuplicateKind, key: String, members: Vec<EditionId> }
    DuplicateGroup {
        kind: DuplicateKind,
        key: String,
        ignored: bool,
        suggested: EditionId,
        member_ids: Vec<EditionId>,
        members: Vec<DuplicateMember>,
    }
    DuplicateMember {
        edition_id: EditionId,
        work_id: WorkId,
        title: String,
        format: EditionFormat,
        page_count: u32,
        #[ts(type = "number")]
        size_bytes: i64,
        languages: Vec<String>,
        attributes: Vec<String>,
        root_name: String,
        rel_path: String,
        #[ts(type = "number")]
        added_at: i64,
        rating: Option<i32>,
        cover_rev: String,
    }
    StatsArgs { utc_offset_minutes: i32 }
    StatsOverview {
        #[ts(type = "number")]
        works: u64,
        #[ts(type = "number")]
        editions: u64,
        #[ts(type = "number")]
        pages: u64,
        #[ts(type = "number")]
        bytes: u64,
        #[ts(type = "number")]
        missing_editions: u64,
        formats: Vec<StatsFormat>,
        ratings: Vec<StatsRating>,
        tags: Vec<StatsNamespace>,
        added_by_month: Vec<StatsMonth>,
        reading: StatsReading,
    }
    StatsFormat {
        format: EditionFormat,
        #[ts(type = "number")]
        editions: u64,
        #[ts(type = "number")]
        bytes: u64,
    }
    StatsRating {
        rating: Option<i32>,
        #[ts(type = "number")]
        works: u64,
    }
    StatsNamespace {
        namespace: TagNamespace,
        #[ts(type = "number")]
        total: u64,
        top: Vec<TagCount>,
    }
    StatsMonth {
        month: String,
        #[ts(type = "number")]
        works: u64,
    }
    StatsReading {
        #[ts(type = "number")]
        total_ms: u64,
        #[ts(type = "number")]
        sessions: u64,
        #[ts(type = "number")]
        pages_turned: u64,
        days: Vec<StatsDay>,
        top_works: Vec<StatsWork>,
    }
    StatsDay {
        date: String,
        #[ts(type = "number")]
        ms: u64,
        #[ts(type = "number")]
        pages_turned: u64,
    }
    StatsWork {
        work_id: WorkId,
        edition_id: EditionId,
        title: String,
        cover_rev: Option<String>,
        #[ts(type = "number")]
        ms: u64,
        #[ts(type = "number")]
        sessions: u64,
    }

    RestoreIndexArgs { root_id: RootId, #[ts(optional)] restore: Option<bool> }
    AddRootArgs { path: String }
    RemoveRootArgs { root_id: RootId }
    PruneMissingArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        root_id: Option<RootId>,
    }
    RescanArgs { root_id: RootId, mode: ScanMode }
    GlossSettings { enabled: bool, source: GlossSource }
    GlossUpdated { texts: Vec<String> }
    TextGlossArgs { texts: Vec<String> }
    Segment { text: String, gloss: Option<String> }
    CardsArgs { ids: Vec<WorkId> }
    WorkArgs { work_id: WorkId }
    SetNotesArgs {
        work_id: WorkId,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        notes: Option<String>,
    }
    WorkNotesDto {
        notes: Option<String>,
        #[ts(type = "number | null")]
        notes_updated_at: Option<i64>,
    }
    SetRatingArgs {
        work_id: WorkId,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        rating: Option<i32>,
    }
    AddTagArgs { work_id: WorkId, namespace: TagNamespace, name: String }
    RemoveTagArgs { work_id: WorkId, tag_id: TagId }
    WorksArgs { work_ids: Vec<WorkId> }
    WorksTagArgs { work_ids: Vec<WorkId>, namespace: TagNamespace, name: String }
    WorksUntagArgs { work_ids: Vec<WorkId>, tag_id: TagId }
    WorksRatingArgs {
        work_ids: Vec<WorkId>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        rating: Option<i32>,
    }
    TagsListArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        namespace: Option<TagNamespace>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        prefix: Option<String>,
        limit: u32,
    }
    TagsUsageArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        namespace: Option<TagNamespace>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        query: Option<String>,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[ts(type = "number | null")]
        cursor: Option<i64>,
        limit: u32,
    }
    SearchAssistArgs { text: String, limit: u32 }
    SearchAssist { suggestions: Vec<SearchSuggestion>, related: Vec<String> }
    SearchSuggestion {
        tag: TagDto,
        matched_alias: Option<String>,
        #[ts(type = "number")]
        work_count: u64,
    }
    IpNames { en: String, zh: String, ja: String }
    TagUsageDto {
        ip_names: Option<IpNames>,
        aliases: Vec<TagAliasDto>,
        other_names: Vec<String>,
        tag: TagDto,
        #[ts(type = "number")]
        works: u64,
        alias_of: Option<String>,
    }
    TagUsagePage {
        items: Vec<TagUsageDto>,
        #[ts(type = "number | null")]
        next: Option<i64>,
    }
    TagCandidate {
        usage: TagUsageDto,
        raw_tags: Vec<String>,
        matched_name: bool,
        matched_exact_name: bool,
        matched_aliases: Vec<String>,
        matched_raw_tags: Vec<String>,
        matched_translations: Vec<String>,
        selection: TagSelection,
    }
    TagCandidatePage {
        items: Vec<TagCandidate>,
        #[ts(type = "number | null")]
        next: Option<i64>,
    }
    TagDeletePreview { selection: TagSelection, token: String }
    TagsMergeArgs { from_tag_id: TagId, to_tag_id: TagId }
    TagsRenameArgs { tag_id: TagId, name: String }
    TagAliasDto {
        #[ts(type = "number")]
        id: i64,
        pattern: String,
        namespace: Option<TagNamespace>,
        name: Option<String>,
    }
    TagAliasUpsertArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[ts(type = "number | null")]
        id: Option<i64>,
        pattern: String,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        namespace: Option<TagNamespace>,
        name: Option<String>,
    }
    TagAliasDeleteArgs {
        #[ts(type = "number")]
        id: i64,
    }
    FoldersArgs {
        root_id: RootId,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        parent: Option<String>,
    }
    FolderRuleArgs {
        root_id: RootId,
        rel_path: String,
        meaning: FolderMeaning,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        value: Option<String>,
    }
    AdSignature {
        #[ts(type = "number")] id: i64,
        group: Option<String>,
        sample_edition_id: Option<EditionId>,
        sample_page: Option<u32>,
        #[ts(type = "number")] created_at: i64,
        hits: u32,
    }
    AdReason { page: u32, reason: String }
    AdSettings { enabled: bool, qr: bool, signatures: Vec<AdSignature> }
    AdEnableArgs { enabled: bool, qr: bool }
    AdDeleteArgs { #[ts(type = "number")] id: i64 }
    AdImportArgs { json: String }
    AdRemoval { edition_id: EditionId, path: String, folder: bool, pages: Vec<u32>, revision: String }
    EditionArgs { edition_id: EditionId }
    PageCopyArgs { edition_id: EditionId, page: u32, dir: String }
    PageCopyResult { path: String }
    PageInfo {
        name: String,
        #[ts(type = "number")]
        bytes: u64,
        format: PageFormat,
        #[ts(type = "number | null")]
        modified_at: Option<i64>,
    }
    ProgressArgs { edition_id: EditionId, page: u32 }
    FavoriteArgs { #[ts(type = "number")] id: i64 }
    FavoritesListArgs { offset: u32, limit: u32 }
    FavoritePage { #[ts(type = "number")] id: i64, page: u32 }
    FavoriteTarget { edition_id: EditionId, page: u32 }
    FavoriteDto {
        #[ts(type = "number")]
        id: i64,
        work_id: WorkId,
        work_title: String,
        edition_id: Option<EditionId>,
        page: u32,
        page_name: String,
        #[ts(type = "number")]
        created_at: i64,
        available: bool,
    }
    FavoritesPage { #[ts(type = "number")] total: u64, items: Vec<FavoriteDto> }
    HistoryCursor {
        #[ts(type = "number")]
        ended_at: i64,
        #[ts(type = "number")]
        id: i64,
    }
    HistoryArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        before: Option<HistoryCursor>,
        #[ts(type = "number")]
        limit: i64,
    }
    HistoryEntry {
        #[ts(type = "number")]
        session_id: i64,
        #[serde(default, skip_serializing_if="Option::is_none")] #[ts(optional,type="number")] session_count:Option<i64>,
        edition_id: EditionId,
        work_id: WorkId,
        title: String,
        cover_rev: Option<String>,
        #[ts(type = "number")]
        started_at: i64,
        #[ts(type = "number")]
        ended_at: i64,
        start_page: u32,
        end_page: u32,
        max_page: u32,
        page_count: u32,
        #[ts(type = "number")]
        pages_turned: i64,
        available: bool,
        // 允许仍未增加该字段的前端测试夹具；线上始终序列化为值或 null。
        #[ts(optional = nullable)]
        unavailable: Option<HistoryUnavailable>,
    }
    HistoryPage { entries: Vec<HistoryEntry>, next: Option<HistoryCursor> }
    HistoryDeleteArgs {
        #[ts(type = "number[]")]
        session_ids: Vec<i64>,
    }
    SuggestionsNamespaceDto {
        namespace: TagNamespace,
        #[ts(type = "number")]
        count: u64,
        #[ts(type = "number")]
        high: u64,
    }
    SuggestionsSummaryDto {
        #[ts(type = "number")]
        total: u64,
        #[ts(type = "number")]
        works: u64,
        by_namespace: Vec<SuggestionsNamespaceDto>,
    }
    SuggestionsListArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        namespace: Option<TagNamespace>,
        high_only: bool,
        #[serde(deserialize_with = "Deserialize::deserialize")]
        #[ts(type = "number | null")]
        cursor: Option<i64>,
        #[ts(type = "number")]
        limit: i64,
    }
    SuggestionIdsArgs {
        #[ts(type = "number[]")]
        ids: Vec<i64>,
    }
    SuggestionsFilterArgs {
        #[serde(deserialize_with = "Deserialize::deserialize")]
        namespace: Option<TagNamespace>,
        high_only: bool,
    }
    PageProbeArgs {
        edition_id: EditionId,
        #[ts(type = "number")]
        index: i64,
    }
    ViewportArgs { edition_ids: Vec<EditionId> }
    PauseArgs { paused: bool }

    ScanProgress {
        job_id: JobId,
        root_id: RootId,
        mode: ScanMode,
        phase: ScanPhase,
        #[ts(type = "number")]
        dirs_done: u64,
        #[ts(type = "number | null")]
        dirs_total: Option<u64>,
        #[ts(type = "number")]
        editions_found: u64,
    }
    ScanSummary {
        job_id: JobId,
        root_id: RootId,
        mode: ScanMode,
        status: ScanStatus,
        #[ts(type = "number")]
        duration_ms: u64,
        #[ts(type = "number")]
        added: u64,
        #[ts(type = "number")]
        updated: u64,
        #[ts(type = "number")]
        missing: u64,
        #[ts(type = "number")]
        relinked: u64,
        #[ts(type = "number")]
        issues: u64,
    }
    LibraryChanged {
        added: Vec<WorkId>,
        updated: Vec<WorkId>,
        removed: Vec<WorkId>,
        reset: bool,
    }
    SuggestionsChanged {
        #[ts(type = "number")]
        total: u64,
    }
    ThumbReady { items: Vec<ThumbReadyItem> }
    ThumbReadyItem { edition_id: EditionId, rev: String }
}

// 保留旧服务使用的构造字段，线上契约额外返回来源。
macro_rules! suggestion_types {
 ($($extra:tt)*) => { wire_structs! {
    SuggestionDto {
        #[ts(type = "number")]
        id: i64,
        namespace: TagNamespace,
        name: String,
        confidence: f64,
        origin: SuggestionOrigin, $($extra)*
    }
    WorkSuggestionsDto {
        work_id: WorkId,
        title: String,
        cover_rev: Option<String>,
        edition_id: Option<EditionId>,
        items: Vec<SuggestionDto>,
    }
    SuggestionsPage {
        works: Vec<WorkSuggestionsDto>,
        #[ts(type = "number | null")]
        next: Option<i64>,
    }

} };
}
suggestion_types!();
pub mod sourced {
    use super::*;
    suggestion_types!(#[ts(optional = nullable)] #[serde(default,skip_serializing_if="Option::is_none")] source_provider:Option<String>,);
}
