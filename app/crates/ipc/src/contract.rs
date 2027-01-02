use crate::{dto::*, ErrorCode};
use serde::Serialize;
use ts_rs::TS;

/// 描述实际调用需要绑定的范围。归属只用于路由，不能替代宿主的上下文校验。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum IpcScope {
    Process,
    Window,
    Library,
}

/// 命令签名和归属的唯一来源。默认回调保留原有 Tauri 注册格式。
#[macro_export]
macro_rules! ipc_commands {
    (@emit $callback:ident [] $($scope:ident $kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        $callback! { $($kind $name($($args)?) -> $returns;)+ }
    };
    (@emit $callback:ident [scoped] $($rows:tt)+) => {
        $callback! { $($rows)+ }
    };
    ($callback:ident $(, $mode:ident)?) => {
        $crate::ipc_commands! { @emit $callback [$($mode)?]
            // prepare 在接收线程登记选择意图，再交给异步工作线程开库。
            Window prepare library_prepare(LibraryTarget) -> SwitchTicket;
            Window bootstrap window_bootstrap() -> DesktopBootstrap;
            Window management libraries_list() -> DesktopLibraries;
            Window management libraries_manage(LibraryManagement) -> DesktopLibraries;
            Window management library_commit(SwitchTicket) -> LibraryContext;
            Window management library_cancel(SwitchTicket) -> ();
            Window management library_release(LibraryTarget) -> bool;
            Window management library_detach_preview(DetachTarget) -> LibraryDetachPreview;
            Window management library_detach(DetachConfirmation) -> ();
            Window management partition_preview(PartitionRequest) -> PartitionPreview;
            Window management partition_confirm(PartitionConfirmation) -> PartitionTicket;
            Window management partition_status() -> Option<PartitionStatus>;
            Window management partition_restart(PartitionTicket) -> ();
            // app_info 返回当前库路径、版本和服务状态，更新命令也读取库内代理配置。
            Library state app_info() -> AppInfo;
            Library updater_command app_update_check() -> UpdateCheckResult;
            Library updater_command app_update_check_automatic() -> Option<UpdateCheckResult>;
            Library updater_command app_update_install() -> ();
            Process log_command app_log(AppLogArgs) -> ();
            Process open_logs_command app_open_logs() -> ();
            Process open_data_dir_command app_open_data_dir() -> ();
            Window window_command app_window_close(WindowCloseArgs) -> ();
            Window window_command app_window_decorations(WindowDecorationsArgs) -> ();
            Window window_command window_set_fullscreen(SetFullscreenArgs) -> ();
            Window window_command window_is_fullscreen() -> bool;
            Library async roots_list() -> Vec<RootDto>;
            Library async roots_add(AddRootArgs) -> RootDto;
            Library async roots_restore_index(RestoreIndexArgs) -> JobId;
            Library async roots_remove(RemoveRootArgs) -> ();
            Library async roots_prune_missing(PruneMissingArgs) -> PruneMissingResult;
            Library async roots_rescan(RescanArgs) -> JobId;
            Library async volumes_list() -> Vec<VolumeDto>;
            Library async collections_list() -> Vec<SmartCollection>;
            Library rating_command collections_create(CollectionCreateArgs) -> CollectionArgs;
            Library rating_command collections_update(CollectionUpdateArgs) -> ();
            Library async collections_delete(CollectionArgs) -> ();
            Library async collections_move(CollectionMoveArgs) -> ();
            Library rating_command library_query(LibraryQuery) -> LibraryQueryResult;
            Library rating_command library_facets(LibraryQuery) -> LibraryFacets;
            Library async gloss_settings_get() -> GlossSettings;
            Library async gloss_settings_set(GlossSettings) -> GlossSettings;
            Library async gloss_cache_clear() -> ();
            Library async text_gloss(TextGlossArgs) -> Vec<Vec<Segment>>;
            Library async library_cards(CardsArgs) -> Vec<WorkCard>;
            Library async work_get(WorkArgs) -> WorkDetail;
            Library async work_set_notes(SetNotesArgs) -> WorkNotesDto;
            Library rating_command work_set_rating(SetRatingArgs) -> ();
            Library async work_add_tag(AddTagArgs) -> WorkTagDto;
            Library async work_add_existing_tag(AddExistingTagArgs) -> WorkTagDto;
            Library async work_remove_tag(RemoveTagArgs) -> ();
            Library async series_members(SeriesMembersArgs) -> Vec<WorkId>;
            Library async series_delete(SeriesMembersArgs) -> ();
            Library async series_set_cover(SeriesCoverArgs) -> ();
            Library async series_rename(SeriesRenameArgs) -> SeriesRenameArgs;
            Library async series_list(SeriesListArgs) -> Vec<SeriesDto>;
            Library async work_set_series(WorkSetSeriesArgs) -> WorkSeriesDto;
            Library async work_remove_series(WorkRemoveSeriesArgs) -> ();
            Library async works_add_series(WorksSeriesArgs) -> SeriesDto;
            Library async works_add_tag(WorksTagArgs) -> TagDto;
            Library async works_add_existing_tag(WorksExistingTagArgs) -> TagDto;
            Library async works_remove_tag(WorksUntagArgs) -> ();
            Library rating_command works_set_rating(WorksRatingArgs) -> ();
            Library async works_tag_counts(WorksArgs) -> Vec<TagCount>;
            Library async search_assist(SearchAssistArgs) -> SearchAssist;
            Library async tags_list(TagsListArgs) -> Vec<TagDto>;
            Library async tags_usage(TagsUsageArgs) -> TagUsagePage;
            Library async tags_candidates(TagsUsageArgs) -> TagCandidatePage;
            Library async tags_delete_preview(TagSelection) -> TagDeletePreview;
            Library async tags_delete(TagDeleteArgs) -> ();
            Library async tags_merge(TagsMergeArgs) -> u32;
            Library async tags_rename(TagsRenameArgs) -> TagDto;
            Library async offline_packs_list() -> Vec<OfflinePackDto>;
            Library async offline_packs_import(OfflinePackImportArgs) -> OfflinePackDto;
            Library async offline_packs_uninstall(OfflinePackArgs) -> OfflinePackDto;
            Library async plugins_list() -> PluginsStateDto;
            Library async plugins_set_config(PluginsSetConfigArgs) -> PluginsStateDto;
            Library async online_settings_get() -> OnlineSettings;
            Library async online_settings_set(OnlineSettings) -> OnlineSettings;
            Library async local_import_status() -> LocalImportStatus;
            Library async local_import_save(LocalImportSettings) -> LocalImportStatus;
            Library async local_import_discover(LocalImportSelection) -> LocalImportDiscovery;
            Library async local_import_recalculate(LocalImportRecalculate) -> LocalImportDiscovery;
            Library async local_import_folders(LocalImportScope) -> Vec<String>;
            Library async local_import_progress() -> LocalImportProgress;
            Library async local_import_cancel_check(LocalImportCancelCheck) -> ();
            Library async local_import_execute(LocalImportExecute) -> LocalImportStarted;
            Library async local_import_preview(LocalImportScope) -> LocalImportSample;
            Library async local_import_start(LocalImportStart) -> LocalImportStarted;
            Library async local_import_control(LocalImportControl) -> ();
            Library async local_import_undo(LocalImportUndoArgs) -> LocalImportUndo;
            Library async ehtag_status() -> EhtagStatus;
            Library async ehtag_update() -> EhtagStatus;
            Library async tags_change(TagsChangeArgs) -> TagsChange;
            Library async local_vocabulary(LocalMappingList) -> LocalVocabulary;
            Library async local_mapping_list(LocalMappingList) -> Vec<LocalMapping>;
            Library async local_mapping_save(LocalMappingSave) -> Vec<LocalMapping>;
            Library async online_tags_map_list(OnlineListArgs) -> Vec<OnlineTag>;
            Library async metadata_refs_list(WorkArgs) -> Vec<WorkOnlineRefDto>;
            Library async metadata_search(MetadataSearchArgs) -> MetadataSearchResult;
            Library async metadata_preview(MetadataPreviewArgs) -> MetadataPreviewDto;
            Library async metadata_apply(MetadataApplyArgs) -> MetadataApplyResult;
            Library async gallery_search(GallerySearchArgs) -> Vec<GalleryCandidate>;
            Library async gallery_fetch(GalleryFetchArgs) -> bool;
            Library async online_tags_map_set(OnlineMapArgs) -> ();
            Library async tag_aliases_list() -> Vec<TagAliasDto>;
            Library async tag_aliases_upsert(TagAliasUpsertArgs) -> TagAliasDto;
            Library async tag_aliases_delete(TagAliasDeleteArgs) -> ();
            Library async folders_list(FoldersArgs) -> Vec<FolderNodeDto>;
            Library async folder_rule_set(FolderRuleArgs) -> JobId;
            Library async edition_trash(EditionArgs) -> ();
            Library async edition_open(EditionArgs) -> OpenEditionResult;
            Library async edition_preview(EditionArgs) -> OpenEditionResult;
            Library reveal_command edition_reveal(EditionArgs) -> ();
            Library reveal_command pages_reveal(ProgressArgs) -> ();
            Library async ads_reasons(EditionArgs) -> Vec<AdReason>;
            Library async ads_removal_preview(EditionArgs) -> AdRemoval;
            Library async ads_remove_pages(AdRemoval) -> u32;
            Library async ads_pages(EditionArgs) -> Vec<u32>;
            Library async ads_check(EditionArgs) -> Vec<u32>;
            Library async ads_mark(ProgressArgs) -> Vec<u32>;
            Library async ads_unmark(ProgressArgs) -> Vec<u32>;
            Library async ads_settings() -> AdSettings;
            Library async ads_enable(AdEnableArgs) -> ();
            Library async ads_delete(AdDeleteArgs) -> ();
            Library async ads_export() -> String;
            Library async ads_import(AdImportArgs) -> ();
            Library async ads_scan() -> ();
            Library async ads_cancel() -> ();
            Library async pages_info(ProgressArgs) -> PageInfo;
            Library async pages_copy_to(PageCopyArgs) -> PageCopyResult;
            Library async pages_open_copy_dir(PageCopyResult) -> ();
            Library async progress_set(ProgressArgs) -> ();
            Library async favorites_add(ProgressArgs) -> FavoriteDto;
            Library async favorites_remove(FavoriteArgs) -> ();
            Library async favorites_list(FavoritesListArgs) -> FavoritesPage;
            Library async favorites_of_edition(EditionArgs) -> Vec<FavoritePage>;
            Library async favorites_open(FavoriteArgs) -> Option<FavoriteTarget>;
            Library async history_list(HistoryArgs) -> HistoryPage;
            Library async history_delete(HistoryDeleteArgs) -> ();
            Library async history_clear() -> ();
            Library async reading_tags_get(WorkArgs) -> ReadingSnapshot;
            Library rating_command reading_tags_submit(ReadingSubmitArgs) -> ReadingOutcome;
            Library async reading_tags_management() -> ReadingSettings;
            Library rating_command reading_tags_configure(ReadingConfigureArgs) -> ReadingSettings;
            Library async suggestions_summary() -> SuggestionsSummaryDto;
            Library async suggestions_list(SuggestionsListArgs) -> sourced::SuggestionsPage;
            Library async suggestions_for_work(WorkArgs) -> Vec<sourced::SuggestionDto>;
            Library async suggestions_accept(SuggestionIdsArgs) -> u32;
            Library async suggestions_accept_non_local(SuggestionIdsArgs) -> u32;
            Library async suggestions_reject(SuggestionIdsArgs) -> u32;
            Library async suggestions_accept_where(SuggestionsFilterArgs) -> u32;
            Library async suggestions_rebuild() -> JobId;
            Library page_probe_command page_probe(PageProbeArgs) -> Option<ErrorCode>;
            Library sync covers_set_viewport(ViewportArgs) -> ();
            Library sync jobs_summary() -> JobsSummary;
            Library sync jobs_set_paused(PauseArgs) -> ();
            Library async backup_settings() -> BackupSettings;
            Library async backup_configure(BackupSettings) -> BackupSettings;
            Library async backup_create(UiPreferences) -> BackupFile;
            Library async backup_preview(BackupPath) -> BackupPreview;
            Library restart_command backup_restore(RestoreBackupArgs) -> ();
            Library async backup_startup() -> BackupStartup;
            Library async backup_preferences(UiPreferences) -> ();
            Library async remote_permissions_get() -> RemotePermissionsDto;
            Library async remote_permissions_set(RemotePermissionsArgs) -> RemotePermissionsDto;
            Library async remote_status() -> RemoteServerStatus;
            Library async remote_settings_set(RemoteSettingsArgs) -> RemoteSettingsResult;
            Library async remote_pin_reveal(RemotePinRevealArgs) -> RemotePinResult;
            Library async remote_pin_regenerate(RemotePinRegenerateArgs) -> RemoteSettingsResult;
            Library async remote_pairing_create(RemotePairingArgs) -> RemotePairingDto;
            Library async remote_sessions_list() -> Vec<RemoteSessionDto>;
            Library async remote_sessions_revoke(RemoteRevokeArgs) -> u32;
            Library sync settings_get() -> Settings;
            Library settings_command settings_set(Settings) -> Settings;
            Library async duplicates_list(DuplicatesListArgs) -> Vec<DuplicateGroup>;
            Library async duplicates_ignore(DuplicatesIgnoreArgs) -> ();
            Library async duplicates_unignore(DuplicatesUnignoreArgs) -> ();
            Library async stats_overview(StatsArgs) -> StatsOverview;
        }
    };
}

pub(crate) struct WireType {
    pub name: fn() -> String,
    pub collect: fn(&mut crate::generate::Declarations),
}

impl WireType {
    const fn of<T: TS + 'static>() -> Self {
        Self {
            name: T::name,
            collect: crate::generate::collect_signature::<T>,
        }
    }
}

/// 一个 IPC 命令的线上签名。
pub struct Command {
    pub name: &'static str,
    pub scope: IpcScope,
    pub(crate) args: Option<WireType>,
    pub(crate) returns: WireType,
}

impl Command {
    /// 返回参数的 TypeScript 类型名，无参数时返回空值。
    pub fn args_type(&self) -> Option<String> {
        self.args.as_ref().map(|args| (args.name)())
    }

    /// 返回成功结果的 TypeScript 类型名。
    pub fn return_type(&self) -> String {
        (self.returns.name)()
    }
}

macro_rules! command_table {
    ($($scope:ident $kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        /// 所有受支持的 IPC 命令。
        pub static COMMANDS: &[Command] = &[
            $(Command {
                name: stringify!($name),
                scope: IpcScope::$scope,
                args: command_table!(@args $($args)?),
                returns: WireType::of::<$returns>(),
            }),+
        ];
    };
    (@args $args:ty) => { Some(WireType::of::<$args>()) };
    (@args) => { None };
}

ipc_commands!(command_table, scoped);

/// 一个 IPC 事件的线上签名。
pub struct Event {
    pub name: &'static str,
    pub scope: IpcScope,
    pub(crate) payload: WireType,
}

impl Event {
    /// 返回事件载荷的 TypeScript 类型名。
    pub fn payload_type(&self) -> String {
        (self.payload.name)()
    }
}

macro_rules! event_table {
    ($($scope:ident $name:literal => $payload:ty),+ $(,)?) => {
        /// 所有受支持的 IPC 事件。
        pub static EVENTS: &[Event] = &[
            $(Event { name: $name, scope: IpcScope::$scope, payload: WireType::of::<$payload>() }),+
        ];
    };
}

event_table! {
    Process "update:progress" => UpdateProgressEvent,
    Library "scan:progress" => ScanProgress,
    Library "scan:finished" => ScanSummary,
    Library "gloss:updated" => GlossUpdated,
    Library "favorites:changed" => (),
    Library "library:changed" => LibraryChanged,
    Library "suggestions:changed" => SuggestionsChanged,
    Library "thumb:ready" => ThumbReady,
    Library "jobs:summary" => JobsSummary,
    Library "volume:changed" => VolumeDto,
    Library "app:services" => ServicesStatus,
    Window "app:close-requested" => (),
}

/// 手工调用的桌面入口，不为它们生成带 args 包装的业务命令。
/// 测试替身的 plugin:event|emit 按事件名查 EVENTS，不作为正式入口放行。
pub const MANUAL_COMMAND_SCOPES: &[(&str, IpcScope)] = &[
    ("sync_caption", IpcScope::Window),
    ("plugin:dialog|open", IpcScope::Window),
];

/// benzi://localhost 和 http://benzi.localhost 共用的首段路由名。
pub const PROTOCOL_SCOPES: &[(&str, IpcScope)] = &[
    ("cover", IpcScope::Library),
    ("page", IpcScope::Library),
    ("thumb", IpcScope::Library),
];

/// 按线上命令名查询归属，含手工入口。未知命令没有默认归属。
pub fn command_scope(name: &str) -> Option<IpcScope> {
    COMMANDS
        .iter()
        .find(|command| command.name == name)
        .map(|command| command.scope)
        .or_else(|| lookup(MANUAL_COMMAND_SCOPES, name))
}

/// 按线上事件名查询归属。
pub fn event_scope(name: &str) -> Option<IpcScope> {
    EVENTS
        .iter()
        .find(|event| event.name == name)
        .map(|event| event.scope)
}

/// 按协议首段路由名查询归属，不代替协议解析和参数校验。
pub fn protocol_scope(route: &str) -> Option<IpcScope> {
    lookup(PROTOCOL_SCOPES, route)
}

fn lookup(entries: &[(&str, IpcScope)], name: &str) -> Option<IpcScope> {
    entries
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, scope)| *scope)
}
