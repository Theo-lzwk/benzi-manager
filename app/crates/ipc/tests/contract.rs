use benzi_ipc::{
    generate::{bindings, bindings_path},
    *,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::{collections::HashSet, fmt::Debug, fs};

#[test]
fn bindings_up_to_date() {
    let generated = bindings().unwrap();
    let saved = fs::read(bindings_path()).unwrap_or_default();
    assert!(
        generated.as_bytes() == saved,
        "bindings.ts 已过期，请在 app/ 下运行 cargo run -p benzi-ipc --bin gen-bindings"
    );
    assert!(!generated.contains("bigint"));
}

fn round_trip<T: Debug + PartialEq + DeserializeOwned + Serialize>(name: &str, expected: &Value) {
    let decoded: T =
        serde_json::from_value(expected.clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
    let encoded = serde_json::to_value(&decoded).unwrap();
    assert_eq!(&encoded, expected, "{name}");
    assert_eq!(serde_json::from_value::<T>(encoded).unwrap(), decoded);
}

#[test]
fn dto_json_round_trips_match_wire_fixtures() {
    round_trip::<WindowDecorationsArgs>(
        "WindowDecorationsArgs",
        &serde_json::json!({"decorated": false}),
    );
    let mut fixtures: Value = serde_json::from_str(include_str!("wire-fixtures.json")).unwrap();
    // 保留旧请求样本以验证缺省行为，再补齐当前响应字段做完整往返校验。
    let legacy: LibraryQuery = serde_json::from_value(fixtures["LibraryQuery"].clone()).unwrap();
    assert!(legacy.expand_aliases);
    fixtures["LibraryQuery"]["expandAliases"] = json!(false);
    let old_detail: WorkDetail = serde_json::from_value(fixtures["WorkDetail"].clone()).unwrap();
    assert_eq!(
        (old_detail.notes, old_detail.notes_updated_at),
        (None, None)
    );
    fixtures["WorkDetail"]["notes"] = Value::Null;
    fixtures["WorkDetail"]["notesUpdatedAt"] = Value::Null;
    round_trip::<SetNotesArgs>("SetNotesArgs", &json!({"workId":1,"notes":null}));
    round_trip::<WorkNotesDto>("WorkNotesDto", &json!({"notes":"感想","notesUpdatedAt":42}));
    fixtures["TagUsageDto"]["ipNames"] = Value::Null;
    fixtures["TagUsageDto"]["aliases"] = json!([]);
    fixtures["TagUsageDto"]["otherNames"] = json!(["合成别名"]);
    round_trip::<SearchAssistArgs>("SearchAssistArgs", &json!({"text":"合成别名","limit":8}));
    round_trip::<SearchAssist>(
        "SearchAssist",
        &json!({"suggestions":[{
        "tag":fixtures["TagUsageDto"]["tag"],"matchedAlias":"合成别名","workCount":2
    }],"related":["合成旧名"]}),
    );
    macro_rules! check {
        ($($dto:ident),+ $(,)?) => {
            $(round_trip::<$dto>(stringify!($dto), &fixtures[stringify!($dto)]);)+
        };
    }
    round_trip::<sourced::SuggestionsPage>("SuggestionsPage", &fixtures["SuggestionsPage"]);
    check!(
        GlossSettings,
        GlossUpdated,
        BackupSettings,
        UiPreferences,
        BackupFile,
        BackupPath,
        BackupPreview,
        RestoreBackupArgs,
        BackupStartup,
        OfflinePackDto,
        OfflinePackArgs,
        OfflinePackImportArgs,
        PluginToggleDto,
        PluginsSetConfigArgs,
        PluginSourceDto,
        PluginsStateDto,
        OnlineSettings,
        WorkOnlineRefDto,
        MetadataSearchArgs,
        MetadataCandidateDto,
        SourceErrorDto,
        MetadataSearchResult,
        MetadataPreviewArgs,
        MetadataTagDiffDto,
        MetadataPreviewDto,
        MetadataApplyTag,
        MetadataApplyArgs,
        MetadataApplyResult,
        GallerySearchArgs,
        GalleryFetchArgs,
        GalleryCandidate,
        OnlineMapArgs,
        OnlineListArgs,
        OnlineTag,
        EhtagStatus,
        AppInfo,
        ServicesStatus,
        VolumeDto,
        RootDto,
        LibraryQuery,
        CollectionArgs,
        CollectionMoveArgs,
        CollectionCreateArgs,
        CollectionUpdateArgs,
        SmartCollection,
        LibraryQueryResult,
        LibraryFacets,
        TagChip,
        WorkCard,
        EditionDto,
        WorkDetail,
        TagDto,
        WorkTagDto,
        SeriesDto,
        SeriesRenameArgs,
        SeriesMembersArgs,
        WorkSeriesDto,
        FolderRuleDto,
        FolderNodeDto,
        OpenEditionResult,
        JobsSummary,
        PhaseProgress,
        AppLogArgs,
        Settings,
        DuplicatesListArgs,
        DuplicatesIgnoreArgs,
        DuplicatesUnignoreArgs,
        StatsArgs,
        StatsOverview,
        AddRootArgs,
        RestoreIndexArgs,
        RemoveRootArgs,
        RescanArgs,
        CardsArgs,
        WorkArgs,
        SetRatingArgs,
        AddTagArgs,
        RemoveTagArgs,
        WorksArgs,
        WorksTagArgs,
        WorksUntagArgs,
        WorksRatingArgs,
        TagsListArgs,
        TagsUsageArgs,
        TagUsageDto,
        TagUsagePage,
        TagsMergeArgs,
        TagsChangeArgs,
        TagsRenameArgs,
        TagAliasDto,
        TagAliasUpsertArgs,
        TagAliasDeleteArgs,
        FoldersArgs,
        FolderRuleArgs,
        EditionArgs,
        AdSettings,
        AdSignature,
        AdReason,
        AdEnableArgs,
        AdRemoval,
        AdDeleteArgs,
        AdImportArgs,
        ProgressArgs,
        HistoryArgs,
        HistoryCursor,
        HistoryEntry,
        HistoryPage,
        HistoryDeleteArgs,
        SuggestionsListArgs,
        SuggestionIdsArgs,
        SuggestionsFilterArgs,
        SuggestionsPage,
        SuggestionsSummaryDto,
        SuggestionsChanged,
        PageProbeArgs,
        ViewportArgs,
        PauseArgs,
        WindowCloseArgs,
        SetFullscreenArgs,
        ScanProgress,
        ScanSummary,
        LibraryChanged,
        ThumbReady,
        ThumbReadyItem,
        IpcError,
    );
    round_trip::<RatingSource>("RatingSource", &json!("manual"));
    round_trip::<WorkId>("WorkId", &json!(3));
    round_trip::<EditionId>("EditionId", &json!(4));
    round_trip::<RootId>("RootId", &json!(2));
    round_trip::<VolumeId>("VolumeId", &json!(1));
    round_trip::<TagId>("TagId", &json!(5));
    round_trip::<JobId>("JobId", &json!(7));
    for name in ["PageProbeSuccess", "PageProbeFailure"] {
        round_trip::<Option<ErrorCode>>(name, &fixtures[name]);
    }
}

#[test]
fn nullable_command_fields_must_be_present() {
    assert!(serde_json::from_value::<SetRatingArgs>(json!({"workId": 3, "rating": 8.5})).is_err());
    assert!(serde_json::from_value::<SetRatingArgs>(json!({"workId": 3})).is_err());
    assert!(serde_json::from_value::<SetRatingArgs>(json!({"workId": 3, "rating": null})).is_ok());
    assert!(serde_json::from_value::<WorksRatingArgs>(json!({"workIds": [3]})).is_err());
    assert!(serde_json::from_value::<PruneMissingArgs>(json!({})).is_err());
    assert_eq!(
        serde_json::from_value::<PruneMissingArgs>(json!({"rootId": null}))
            .unwrap()
            .root_id,
        None
    );
    assert_eq!(
        serde_json::from_value::<PruneMissingArgs>(json!({"rootId": 3}))
            .unwrap()
            .root_id,
        Some(RootId(3))
    );
    assert!(serde_json::from_value::<HistoryArgs>(json!({"limit": 50})).is_err());
    assert!(serde_json::from_value::<HistoryArgs>(json!({"limit": 50, "before": null})).is_ok());
    assert!(serde_json::from_value::<SuggestionsListArgs>(json!({
        "limit": 50, "highOnly": false, "namespace": null
    }))
    .is_err());
    assert!(serde_json::from_value::<SuggestionsFilterArgs>(json!({"highOnly": true})).is_err());
    let fixtures: Value = serde_json::from_str(include_str!("wire-fixtures.json")).unwrap();
    for field in ["ratingMax", "unrated", "formats", "seriesId"] {
        let mut query = fixtures["LibraryQuery"].clone();
        query.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<LibraryQuery>(query).is_err(),
            "{field}"
        );
    }
}

#[test]
fn error_shape_and_retryability_match_the_contract() {
    for code in [
        "invalid_argument",
        "not_found",
        "already_exists",
        "conflict",
        "path_not_allowed",
        "library_offline",
        "root_offline",
        "root_missing",
        "permission_denied",
        "io",
        "unsupported_format",
        "corrupt_file",
        "path_not_unicode",
        "database",
        "db_too_new",
        "migration_failed",
        "busy",
        "cancelled",
        "timeout",
        "not_implemented",
        "region_blocked",
        "network",
        "rate_limited",
        "parse_failed",
        "online_disabled",
        "internal",
    ] {
        let variant: ErrorCode = serde_json::from_value(json!(code)).unwrap();
        let retryable = matches!(
            code,
            "network"
                | "rate_limited"
                | "io"
                | "busy"
                | "timeout"
                | "library_offline"
                | "root_offline"
                | "root_missing"
        );
        let error = IpcError::new(variant, "操作失败").with_detail("测试详情");
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({
                "code": code,
                "message": "操作失败",
                "detail": "测试详情",
                "retryable": retryable,
            })
        );
    }
}

#[test]
fn command_and_event_names_are_unique() {
    assert_eq!(COMMANDS.len(), 152);
    assert_eq!(EVENTS.len(), 12);
    let mut names = HashSet::new();
    for command in COMMANDS {
        assert!(names.insert(command.name), "命令重名：{}", command.name);
        assert!(
            command.name.split('_').all(|word| {
                !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase())
            }),
            "命令名不是 snake_case：{}",
            command.name
        );
    }
    assert!(names.contains("app_log"));
    assert!(names.contains("app_open_logs"));
    for name in [
        "local_import_status",
        "local_import_save",
        "local_import_discover",
        "local_import_recalculate",
        "local_import_progress",
        "local_import_cancel_check",
        "local_import_folders",
        "local_import_execute",
        "local_import_preview",
        "local_import_start",
        "local_import_control",
        "local_import_undo",
        "collections_list",
        "collections_create",
        "collections_update",
        "collections_delete",
        "collections_move",
        "library_facets",
        "works_add_tag",
        "works_remove_tag",
        "work_set_notes",
        "works_set_rating",
        "works_tag_counts",
        "tags_usage",
        "tags_merge",
        "tags_rename",
        "offline_packs_list",
        "offline_packs_import",
        "offline_packs_uninstall",
        "plugins_list",
        "plugins_set_config",
        "online_settings_get",
        "online_settings_set",
        "ehtag_status",
        "ehtag_update",
        "tags_change",
        "local_vocabulary",
        "local_mapping_list",
        "local_mapping_save",
        "online_tags_map_list",
        "metadata_refs_list",
        "metadata_search",
        "metadata_preview",
        "metadata_apply",
        "gallery_search",
        "gallery_fetch",
        "online_tags_map_set",
        "tag_aliases_list",
        "tag_aliases_upsert",
        "tag_aliases_delete",
        "app_window_close",
        "app_window_decorations",
        "window_set_fullscreen",
        "window_is_fullscreen",
        "history_list",
        "history_delete",
        "history_clear",
        "suggestions_summary",
        "suggestions_list",
        "suggestions_for_work",
        "suggestions_accept",
        "suggestions_accept_non_local",
        "suggestions_reject",
        "suggestions_accept_where",
        "suggestions_rebuild",
        "page_probe",
    ] {
        assert!(names.contains(name), "命令缺失：{name}");
    }
    assert!(names.contains("edition_trash"));
    assert!(names.contains("ads_removal_preview") && names.contains("ads_remove_pages"));
    assert!(names.contains("edition_reveal"));
    assert!(names.contains("app_update_check") && names.contains("app_update_install"));
    names.clear();
    for event in EVENTS {
        assert!(names.insert(event.name), "事件重名：{}", event.name);
    }
    assert!(names.contains("app:close-requested"));
    assert!(names.contains("gloss:updated"));
    assert!(names.contains("update:progress"));
    assert!(names.contains("suggestions:changed"));
}
