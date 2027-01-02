use super::*;

#[test]
fn reading_tags_revalidate_an_accepted_request_when_the_document_reloads() {
    let data = tempfile::tempdir().unwrap();
    let (app, _) = open_app(data.path());
    let host = app.state::<AppState>();
    let desktop = host.desktop().unwrap();
    let context = desktop.context("main").unwrap().unwrap();
    let request = desktop.request("main", &context, true).unwrap();
    let receipt = Receipt::new(context, Arc::default());
    request.run(|service| {
        let accepted = Operation {
            service,
            receipt: &receipt,
        };
        let settings = accepted.reading_tags_management().unwrap();
        desktop.document_started("main").unwrap();
        let stale = accepted.reading_tags_configure(ReadingConfigureArgs {
            revision: settings.revision,
            operation_id: "expired".into(),
            command: ReadingCommand::Configure {
                mode: ReadingMode::Manual,
                authorized: vec![],
            },
        });
        assert_eq!(stale.unwrap_err().code, ErrorCode::Conflict);
    });
    host.shutdown();
}

#[cfg(windows)]
#[test]
fn reading_tags_round_trip_through_registered_handler() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("synthetic");
    let folder = root.join("sample");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("01.bmp"), synthetic_bmp()).unwrap();
    let file = folder.join("ComicInfo.xml");
    let xml="<ComicInfo><Tags>artist:alpha, unknown:bravo, other:cloud</Tags><PageCount>1</PageCount></ComicInfo>";
    fs::write(&file, xml).unwrap();
    let (app, window) = open_app(&tmp.path().join("data"));
    let service = app.state::<AppState>().service().unwrap();
    wait_for(|| service.scheduler().is_ok());
    call::<RootDto>(&window, "roots_add", json!({"args":{"path":root}}));
    wait_for(|| {
        call::<Vec<RootDto>>(&window, "roots_list", json!({}))[0]
            .last_full_scan_at
            .is_some()
    });
    let work = call::<LibraryQueryResult>(&window, "library_query", query_body()).ids[0];
    let read =
        || call::<ReadingSnapshot>(&window, "reading_tags_get", json!({"args":{"workId":work}}));
    let manage = || call::<ReadingSettings>(&window, "reading_tags_management", json!({}));
    assert!(matches!(read().status, ReadingStatus::Disabled));
    assert!(manage().rules.is_none());
    let mut local: LocalImportStatus = call(&window, "local_import_status", json!({}));
    local.rules.author = LocalImportMode::Auto;
    local.rules.content = LocalImportMode::Pending;
    call::<LocalImportStatus>(
        &window,
        "local_import_save",
        json!({"args":{
        "libraryUid":local.library_uid,"enabled":true,"onScan":false,"rules":local.rules,"confirmAuto":true}}),
    );
    service.db.write(move|tx|{
        tx.execute("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
        VALUES (?1,'author','alpha','alpha',0.8,'filename',1,1),(?1,'content','spare','spare',0.8,'filename',1,1)",[work.0])?;
        Ok(())
    }).unwrap();
    let old = read();
    assert_eq!(old.remaining, 3);
    assert_eq!(old.counts.get(""), Some(&1));
    assert!(old
        .candidates
        .iter()
        .any(|c| c.namespace.is_none() && matches!(c.state, ReadingState::Clarify)));
    let author = old.candidates.iter().find(|c| c.name == "alpha").unwrap();
    assert_eq!(author.pending_ids.len(), 1);
    assert!(old
        .suggestions
        .iter()
        .all(|s| !author.pending_ids.contains(&s.id)));
    assert!(old.suggestions.iter().any(|s| s.name == "spare"));
    assert_eq!(old.revision, read().revision);
    let config = |ns: &str| {
        json!({"args":{"revision":manage().revision,"operationId":"configure",
        "command":{"kind":"configure","mode":"learning","authorized":[ns]}}})
    };
    assert_eq!(
        fail(&window, "reading_tags_configure", config("content")),
        ErrorCode::InvalidArgument
    );
    let configure = config("author");
    let saved: ReadingSettings = call(&window, "reading_tags_configure", configure.clone());
    assert!(!saved.replay && saved.authorized == [TagNamespace::Author]);
    assert!(call::<ReadingSettings>(&window, "reading_tags_configure", configure).replay);
    let select = |revision: &str, op: &str, id: &str, action: &str| json!({"args":{"workId":work,"revision":revision,"operationId":op,"action":{"kind":"select","action":action,"ids":[id]}}});
    let submit = |args| call::<ReadingOutcome>(&window, "reading_tags_submit", args);
    let stale = select(&old.revision, "add", &author.id, "addAndFavorite");
    assert_eq!(
        fail(&window, "reading_tags_submit", stale),
        ErrorCode::Conflict
    );
    let ready = read();
    let add = select(&ready.revision, "add", &author.id, "addAndFavorite");
    assert_eq!(
        fail(
            &window,
            "reading_tags_submit",
            select(&ready.revision, "fake", "unknown", "add")
        ),
        ErrorCode::InvalidArgument
    );
    assert!(!ready.can_automatic);
    assert_eq!(
        fail(
            &window,
            "reading_tags_submit",
            json!({"args":{
            "workId":work,"revision":ready.revision,"operationId":"spoof",
            "action":{"kind":"automatic","ids":[author.id]}}})
        ),
        ErrorCode::InvalidArgument
    );
    let added = submit(add.clone());
    assert!(matches!(added.applied, ReadingApplied::Committed));
    assert!(matches!(submit(add).applied, ReadingApplied::Replay));
    assert_eq!(added.snapshot.remaining, 2);
    let tag = added
        .snapshot
        .formal
        .iter()
        .find(|t| t.name == "alpha")
        .unwrap()
        .id;
    assert!(manage()
        .targets
        .iter()
        .any(|t| t.tag == tag && t.favorite && t.works == 1));
    call::<()>(
        &window,
        "work_remove_tag",
        json!({"args":{"workId":work,"tagId":tag}}),
    );
    let remaining = read();
    assert_eq!(remaining.remaining, 2);
    assert!(!remaining.formal.iter().any(|t| t.id == tag));
    let block = select(
        &remaining.revision,
        "block",
        &remaining.candidates[0].id,
        "block",
    );
    let blocked = submit(block);
    assert_eq!(blocked.snapshot.remaining, 1);
    let management = manage();
    assert!(!management.blocks.is_empty());
    assert!(serde_json::to_value(&blocked.snapshot)
        .unwrap()
        .get("blocks")
        .is_none());
    call::<ReadingSettings>(
        &window,
        "reading_tags_configure",
        json!({"args":{
        "revision":management.revision,"operationId":"restore","command":{"kind":"unblock","id":management.blocks[0].id}}}),
    );
    assert_eq!(read().remaining, 2);
    assert_eq!(fs::read_to_string(file).unwrap(), xml);
    app.state::<AppState>().shutdown();
}
