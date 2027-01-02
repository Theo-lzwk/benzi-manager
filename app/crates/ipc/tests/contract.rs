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

#[test]
fn command_scopes_match_the_registration_callback() {
    // 与宿主相同的旧回调格式。取实际注册名，不从生成的映射反推。
    macro_rules! registered {
        ($($kind:ident $name:ident($($args:ty)?) -> $returns:ty;)+) => {
            const REGISTERED: &[&str] = &[$(stringify!($name)),+];
        };
    }
    ipc_commands!(registered);
    assert_eq!(
        REGISTERED,
        COMMANDS.iter().map(|c| c.name).collect::<Vec<_>>()
    );
    for &name in REGISTERED {
        let expected = match name {
            "app_log" | "app_open_logs" | "app_open_data_dir" => IpcScope::Process,
            "app_window_close"
            | "window_bootstrap"
            | "libraries_list"
            | "libraries_manage"
            | "library_prepare"
            | "library_commit"
            | "library_cancel"
            | "library_release"
            | "library_detach_preview"
            | "library_detach"
            | "partition_preview"
            | "partition_confirm"
            | "partition_status"
            | "partition_restart"
            | "app_window_decorations"
            | "window_set_fullscreen"
            | "window_is_fullscreen" => IpcScope::Window,
            // 包含 app_info、更新网络配置、远程授权及备份等混合操作。
            _ => IpcScope::Library,
        };
        assert_eq!(command_scope(name), Some(expected), "{name}");
    }
    assert_eq!(MANUAL_COMMAND_SCOPES.len(), 2);
    for name in ["sync_caption", "plugin:dialog|open"] {
        assert!(!REGISTERED.contains(&name));
        assert_eq!(command_scope(name), Some(IpcScope::Window));
    }
    for name in [
        "",
        "app_unknown",
        "appInfo",
        "plugin:event|emit",
        "sync_caption ",
    ] {
        assert_eq!(command_scope(name), None);
    }
}

#[test]
fn events_and_protocols_are_separate_and_require_exact_names() {
    for event in EVENTS {
        let expected = match event.name {
            "update:progress" => IpcScope::Process,
            "app:close-requested" => IpcScope::Window,
            _ => IpcScope::Library,
        };
        assert_eq!(event_scope(event.name), Some(expected), "{}", event.name);
        assert_eq!(command_scope(event.name), None);
    }
    assert_eq!(PROTOCOL_SCOPES.len(), 3);
    for route in ["cover", "page", "thumb"] {
        assert_eq!(protocol_scope(route), Some(IpcScope::Library));
        assert_eq!(command_scope(route), None);
    }
    for name in ["", "app:unknown", "app_info", "page/1/0", "thumb:unknown"] {
        assert_eq!(event_scope(name), None);
        assert_eq!(protocol_scope(name), None);
    }
}

fn matches_scope_map(
    generated: &str,
    name: &str,
    mut entries: impl Iterator<Item = (&'static str, IpcScope)>,
) -> bool {
    let start = format!("export const {name} = Object.freeze({{\n");
    let Some((_, rest)) = generated.split_once(&start) else {
        return false;
    };
    let Some((rows, _)) = rest.split_once("} as const satisfies Record<string, IpcScope>);") else {
        return false;
    };
    let mut seen = HashSet::new();
    let mut lines = rows.lines();
    entries.all(|(wire, scope)| {
        let value = match scope {
            IpcScope::Process => "process",
            IpcScope::Window => "window",
            IpcScope::Library => "library",
        };
        let row = format!("  \"{wire}\": \"{value}\",");
        seen.insert(wire) && lines.next() == Some(row.as_str())
    }) && lines.next().is_none()
}

#[test]
fn generated_scope_maps_reject_missing_duplicate_or_changed_entries() {
    let source = bindings().unwrap();
    let commands_match = |text: &str| {
        matches_scope_map(
            text,
            "COMMAND_SCOPES",
            COMMANDS.iter().map(|c| (c.name, c.scope)),
        )
    };
    assert!(commands_match(&source));
    assert!(matches_scope_map(
        &source,
        "EVENT_SCOPES",
        EVENTS.iter().map(|e| (e.name, e.scope))
    ));
    assert!(matches_scope_map(
        &source,
        "MANUAL_COMMAND_SCOPES",
        MANUAL_COMMAND_SCOPES.iter().copied()
    ));
    assert!(matches_scope_map(
        &source,
        "PROTOCOL_SCOPES",
        PROTOCOL_SCOPES.iter().copied()
    ));

    let row = "  \"remote_settings_set\": \"library\",\n";
    assert!(!commands_match(&source.replace(row, "")));
    assert!(!commands_match(&source.replace(row, &row.repeat(2))));
    assert!(!commands_match(
        &source.replace(row, &row.replace("library", "process"))
    ));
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
    let uid = "00000000000000000000000000000001";
    let mut context = json!({"libraryUid":uid,"dataGeneration":"9007199254740993","selectionEpoch":"18446744073709551615"});
    round_trip::<LibraryContext>("LibraryContext", &context);
    context["window"] = json!("main");
    assert!(serde_json::from_value::<LibraryContext>(context).is_err());
    round_trip::<LibraryManagement>(
        "LibraryManagement",
        &json!({
            "revision":"9007199254740993", "operation":{"update":{"libraryUid":uid,
            "appearance":{"displayName":"合成库","preset":"manga","icon":"book","theme":null}}}
        }),
    );
    round_trip::<DesktopBootstrap>(
        "DesktopBootstrap",
        &json!({
            "version":"test","context":null,"legacy":false,"theme":null,"fault":null,
            "updateUnavailable":"尚未选择资料库"
        }),
    );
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
        TagSelection,
        TagCandidate,
        TagCandidatePage,
        AddExistingTagArgs,
        WorksExistingTagArgs,
        TagDeletePreview,
        TagDeleteArgs,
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
fn partition_confirmation_requires_explicit_target_and_loss_acknowledgement() {
    let mut request = json!({"mode":"copy","name":"另存","path":"sample.bzbak","roots":[]});
    assert!(serde_json::from_value::<PartitionRequest>(request.clone()).is_ok());
    request["operationId"] = json!("client-selected");
    assert!(serde_json::from_value::<PartitionRequest>(request).is_err());

    let mut value = json!({"token":"preview","confirmed":true,"targetUid":null,"claimLegacy":true,
        "decisions":[{"key":"history:scope","choice":"acknowledgeLoss"}]});
    let decoded: PartitionConfirmation = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(
        decoded.decisions[0].choice,
        PartitionChoice::AcknowledgeLoss
    );
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    value.as_object_mut().unwrap().remove("targetUid");
    assert!(serde_json::from_value::<PartitionConfirmation>(value).is_err());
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
fn remote_permissions_require_explicit_target_and_versioned_grants() {
    for name in ["remote_permissions_get", "remote_permissions_set"] {
        assert_eq!(command_scope(name), Some(IpcScope::Library));
    }
    let grant = json!({"libraryUid":"example","dataGeneration":"1","role":"reader"});
    let mut v = json!({"revision":"r","sessionId":null,"grants":[grant]});
    for id in [Value::Null, json!(4)] {
        v["sessionId"] = id;
        let args: RemotePermissionsArgs = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(args).unwrap(), v);
    }
    for bad in [
        json!({"revision":"r","grants":[]}),
        json!({"sessionId":null,"grants":[]}),
        json!({"revision":"r","sessionId":null,"grants":[{"libraryUid":"example","role":"reader"}]}),
        json!({"revision":"r","sessionId":null,"grants":[{"libraryUid":"example","dataGeneration":"1","role":"owner"}]}),
    ] {
        assert!(serde_json::from_value::<RemotePermissionsArgs>(bad).is_err());
    }
}

#[test]
fn reading_operations_reject_extra_evidence_and_unbound_answers() {
    let parse = |action: Value| {
        serde_json::from_value::<ReadingSubmitArgs>(json!({
            "workId": 1, "revision": "revision", "operationId": "once", "action": action
        }))
    };
    assert!(parse(json!({"kind":"automatic"})).is_ok());
    assert!(parse(json!({"kind":"automatic","ids":["fake"]})).is_err());
    assert!(parse(json!({"kind":"select","ids":["fake"],"action":"add","targetId":1})).is_err());
    assert!(parse(json!({"kind":"respond","answer":"favorite","tag":1})).is_err());
    assert!(serde_json::from_value::<ReadingConfigureArgs>(json!({
        "operationId":"test", "revision":"revision","command":{"kind":"never","tag":1}
    }))
    .is_err());
}

#[test]
fn existing_tags_require_exact_selection_and_explicit_single_confirmation() {
    let fixtures: Value = serde_json::from_str(include_str!("wire-fixtures.json")).unwrap();
    let mut add = fixtures["AddExistingTagArgs"].clone();
    add["name"] = json!("不能后退到创建");
    assert!(serde_json::from_value::<AddExistingTagArgs>(add).is_err());
    let mut bulk = fixtures["WorksExistingTagArgs"].clone();
    bulk["selection"]["identity"] = json!("伪造");
    assert!(serde_json::from_value::<WorksExistingTagArgs>(bulk).is_err());
    for missing in ["token", "confirmed", "selection"] {
        let mut args = fixtures["TagDeleteArgs"].clone();
        args.as_object_mut().unwrap().remove(missing);
        assert!(serde_json::from_value::<TagDeleteArgs>(args).is_err());
    }
    for extra in ["cascade", "tagIds", "force"] {
        let mut args = fixtures["TagDeleteArgs"].clone();
        args[extra] = json!(true);
        assert!(serde_json::from_value::<TagDeleteArgs>(args).is_err());
    }
}

#[test]
fn command_and_event_names_are_unique() {
    assert_eq!(COMMANDS.len(), 177);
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
        "work_add_existing_tag",
        "works_add_existing_tag",
        "tags_candidates",
        "tags_delete_preview",
        "tags_delete",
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
        "reading_tags_get",
        "reading_tags_submit",
        "reading_tags_management",
        "reading_tags_configure",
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
