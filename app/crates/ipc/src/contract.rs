use crate::{dto::*, ErrorCode};
use ts_rs::TS;

/// 命令签名的唯一来源。回调可据此生成元数据和 Tauri 命令。
#[macro_export]
macro_rules! ipc_commands {
    ($callback:ident) => {
        $callback! {
            state app_info() -> AppInfo;
            updater_command app_update_check() -> UpdateCheckResult;
            updater_command app_update_install() -> ();
            log_command app_log(AppLogArgs) -> ();
            open_logs_command app_open_logs() -> ();
            open_data_dir_command app_open_data_dir() -> ();
            window_command app_window_close(WindowCloseArgs) -> ();
            window_command app_window_decorations(WindowDecorationsArgs) -> ();
            window_command window_set_fullscreen(SetFullscreenArgs) -> ();
            window_command window_is_fullscreen() -> bool;
            async roots_list() -> Vec<RootDto>;
            async roots_add(AddRootArgs) -> RootDto;
            async roots_restore_index(RestoreIndexArgs) -> JobId;
            async roots_remove(RemoveRootArgs) -> ();
            async roots_prune_missing(PruneMissingArgs) -> PruneMissingResult;
            async roots_rescan(RescanArgs) -> JobId;
            async volumes_list() -> Vec<VolumeDto>;
            async collections_list() -> Vec<SmartCollection>;
            rating_command collections_create(CollectionCreateArgs) -> CollectionArgs;
            rating_command collections_update(CollectionUpdateArgs) -> ();
            async collections_delete(CollectionArgs) -> ();
            async collections_move(CollectionMoveArgs) -> ();
            rating_command library_query(LibraryQuery) -> LibraryQueryResult;
            rating_command library_facets(LibraryQuery) -> LibraryFacets;
            async gloss_settings_get() -> GlossSettings;
            async gloss_settings_set(GlossSettings) -> GlossSettings;
            async gloss_cache_clear() -> ();
            async text_gloss(TextGlossArgs) -> Vec<Vec<Segment>>;
            async library_cards(CardsArgs) -> Vec<WorkCard>;
            async work_get(WorkArgs) -> WorkDetail;
            async work_set_notes(SetNotesArgs) -> WorkNotesDto;
            rating_command work_set_rating(SetRatingArgs) -> ();
            async work_add_tag(AddTagArgs) -> WorkTagDto;
            async work_remove_tag(RemoveTagArgs) -> ();
            async series_members(SeriesMembersArgs) -> Vec<WorkId>;
            async series_delete(SeriesMembersArgs) -> ();
            async series_set_cover(SeriesCoverArgs) -> ();
            async series_rename(SeriesRenameArgs) -> SeriesRenameArgs;
            async series_list(SeriesListArgs) -> Vec<SeriesDto>;
            async work_set_series(WorkSetSeriesArgs) -> WorkSeriesDto;
            async work_remove_series(WorkRemoveSeriesArgs) -> ();
            async works_add_series(WorksSeriesArgs) -> SeriesDto;
            async works_add_tag(WorksTagArgs) -> TagDto;
            async works_remove_tag(WorksUntagArgs) -> ();
            rating_command works_set_rating(WorksRatingArgs) -> ();
            async works_tag_counts(WorksArgs) -> Vec<TagCount>;
            async search_assist(SearchAssistArgs) -> SearchAssist;
            async tags_list(TagsListArgs) -> Vec<TagDto>;
            async tags_usage(TagsUsageArgs) -> TagUsagePage;
            async tags_merge(TagsMergeArgs) -> u32;
            async tags_rename(TagsRenameArgs) -> TagDto;
            async offline_packs_list() -> Vec<OfflinePackDto>;
            async offline_packs_import(OfflinePackImportArgs) -> OfflinePackDto;
            async offline_packs_uninstall(OfflinePackArgs) -> OfflinePackDto;
            async plugins_list() -> PluginsStateDto;
            async plugins_set_config(PluginsSetConfigArgs) -> PluginsStateDto;
            async online_settings_get() -> OnlineSettings;
            async online_settings_set(OnlineSettings) -> OnlineSettings;
            async local_import_status() -> LocalImportStatus;
            async local_import_save(LocalImportSettings) -> LocalImportStatus;
            async local_import_discover(LocalImportSelection) -> LocalImportDiscovery;
            async local_import_recalculate(LocalImportRecalculate) -> LocalImportDiscovery;
            async local_import_folders(LocalImportScope) -> Vec<String>;
            async local_import_progress() -> LocalImportProgress;
            async local_import_cancel_check(LocalImportCancelCheck) -> ();
            async local_import_execute(LocalImportExecute) -> LocalImportStarted;
            async local_import_preview(LocalImportScope) -> LocalImportSample;
            async local_import_start(LocalImportStart) -> LocalImportStarted;
            async local_import_control(LocalImportControl) -> ();
            async local_import_undo(LocalImportUndoArgs) -> LocalImportUndo;
            async ehtag_status() -> EhtagStatus;
            async ehtag_update() -> EhtagStatus;
            async tags_change(TagsChangeArgs) -> TagsChange;
            async local_vocabulary(LocalMappingList) -> LocalVocabulary;
            async local_mapping_list(LocalMappingList) -> Vec<LocalMapping>;
            async local_mapping_save(LocalMappingSave) -> Vec<LocalMapping>;
            async online_tags_map_list(OnlineListArgs) -> Vec<OnlineTag>;
            async metadata_refs_list(WorkArgs) -> Vec<WorkOnlineRefDto>;
            async metadata_search(MetadataSearchArgs) -> MetadataSearchResult;
            async metadata_preview(MetadataPreviewArgs) -> MetadataPreviewDto;
            async metadata_apply(MetadataApplyArgs) -> MetadataApplyResult;
            async gallery_search(GallerySearchArgs) -> Vec<GalleryCandidate>;
            async gallery_fetch(GalleryFetchArgs) -> bool;
            async online_tags_map_set(OnlineMapArgs) -> ();
            async tag_aliases_list() -> Vec<TagAliasDto>;
            async tag_aliases_upsert(TagAliasUpsertArgs) -> TagAliasDto;
            async tag_aliases_delete(TagAliasDeleteArgs) -> ();
            async folders_list(FoldersArgs) -> Vec<FolderNodeDto>;
            async folder_rule_set(FolderRuleArgs) -> JobId;
            async edition_trash(EditionArgs) -> ();
            async edition_open(EditionArgs) -> OpenEditionResult;
            async edition_preview(EditionArgs) -> OpenEditionResult;
            reveal_command edition_reveal(EditionArgs) -> ();
            reveal_command pages_reveal(ProgressArgs) -> ();
            async ads_reasons(EditionArgs) -> Vec<AdReason>;
            async ads_removal_preview(EditionArgs) -> AdRemoval;
            async ads_remove_pages(AdRemoval) -> u32;
            async ads_pages(EditionArgs) -> Vec<u32>;
            async ads_check(EditionArgs) -> Vec<u32>;
            async ads_mark(ProgressArgs) -> Vec<u32>;
            async ads_unmark(ProgressArgs) -> Vec<u32>;
            async ads_settings() -> AdSettings;
            async ads_enable(AdEnableArgs) -> ();
            async ads_delete(AdDeleteArgs) -> ();
            async ads_export() -> String;
            async ads_import(AdImportArgs) -> ();
            async ads_scan() -> ();
            async ads_cancel() -> ();
            async pages_info(ProgressArgs) -> PageInfo;
            async pages_copy_to(PageCopyArgs) -> PageCopyResult;
            async pages_open_copy_dir(PageCopyResult) -> ();
            async progress_set(ProgressArgs) -> ();
            async favorites_add(ProgressArgs) -> FavoriteDto;
            async favorites_remove(FavoriteArgs) -> ();
            async favorites_list(FavoritesListArgs) -> FavoritesPage;
            async favorites_of_edition(EditionArgs) -> Vec<FavoritePage>;
            async favorites_open(FavoriteArgs) -> Option<FavoriteTarget>;
            async history_list(HistoryArgs) -> HistoryPage;
            async history_delete(HistoryDeleteArgs) -> ();
            async history_clear() -> ();
            async suggestions_summary() -> SuggestionsSummaryDto;
            async suggestions_list(SuggestionsListArgs) -> sourced::SuggestionsPage;
            async suggestions_for_work(WorkArgs) -> Vec<sourced::SuggestionDto>;
            async suggestions_accept(SuggestionIdsArgs) -> u32;
            async suggestions_accept_non_local(SuggestionIdsArgs) -> u32;
            async suggestions_reject(SuggestionIdsArgs) -> u32;
            async suggestions_accept_where(SuggestionsFilterArgs) -> u32;
            async suggestions_rebuild() -> JobId;
            page_probe_command page_probe(PageProbeArgs) -> Option<ErrorCode>;
            sync covers_set_viewport(ViewportArgs) -> ();
            sync jobs_summary() -> JobsSummary;
            sync jobs_set_paused(PauseArgs) -> ();
            async backup_settings() -> BackupSettings;
            async backup_configure(BackupSettings) -> BackupSettings;
            async backup_create(UiPreferences) -> BackupFile;
            async backup_preview(BackupPath) -> BackupPreview;
            restart_command backup_restore(RestoreBackupArgs) -> ();
            async backup_startup() -> BackupStartup;
            async backup_preferences(UiPreferences) -> ();
            async remote_status() -> RemoteServerStatus;
            async remote_settings_set(RemoteSettingsArgs) -> RemoteSettingsResult;
            async remote_pin_reveal(RemotePinRevealArgs) -> RemotePinResult;
            async remote_pin_regenerate(RemotePinRegenerateArgs) -> RemoteSettingsResult;
            async remote_pairing_create(RemotePairingArgs) -> RemotePairingDto;
            async remote_sessions_list() -> Vec<RemoteSessionDto>;
            async remote_sessions_revoke(RemoteRevokeArgs) -> u32;
            sync settings_get() -> Settings;
            settings_command settings_set(Settings) -> Settings;
            async duplicates_list(DuplicatesListArgs) -> Vec<DuplicateGroup>;
            async duplicates_ignore(DuplicatesIgnoreArgs) -> ();
            async duplicates_unignore(DuplicatesUnignoreArgs) -> ();
            async stats_overview(StatsArgs) -> StatsOverview;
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
    ($($kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
        /// 所有受支持的 IPC 命令。
        pub static COMMANDS: &[Command] = &[
            $(Command {
                name: stringify!($name),
                args: command_table!(@args $($args)?),
                returns: WireType::of::<$returns>(),
            }),+
        ];
    };
    (@args $args:ty) => { Some(WireType::of::<$args>()) };
    (@args) => { None };
}

ipc_commands!(command_table);

/// 一个 IPC 事件的线上签名。
pub struct Event {
    pub name: &'static str,
    pub(crate) payload: WireType,
}

impl Event {
    /// 返回事件载荷的 TypeScript 类型名。
    pub fn payload_type(&self) -> String {
        (self.payload.name)()
    }
}

macro_rules! event_table {
    ($($name:literal => $payload:ty),+ $(,)?) => {
        /// 所有受支持的 IPC 事件。
        pub static EVENTS: &[Event] = &[
            $(Event { name: $name, payload: WireType::of::<$payload>() }),+
        ];
    };
}

event_table! {
    "update:progress" => UpdateProgressEvent,
    "scan:progress" => ScanProgress,
    "scan:finished" => ScanSummary,
    "gloss:updated" => GlossUpdated,
    "favorites:changed" => (),
    "library:changed" => LibraryChanged,
    "suggestions:changed" => SuggestionsChanged,
    "thumb:ready" => ThumbReady,
    "jobs:summary" => JobsSummary,
    "volume:changed" => VolumeDto,
    "app:services" => ServicesStatus,
    "app:close-requested" => (),
}
