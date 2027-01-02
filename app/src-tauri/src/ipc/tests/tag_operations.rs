//! 使用真实注册表和窗口上下文，只在隔离临时库内模拟桌面请求。
use super::*;
use benzi_core::db::repo::tags::{self, TagNamespace as Ns};

mod delivery;

type Window = WebviewWindow<MockRuntime>;

fn seed(service: &Service) {
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES (1,'样例一','样例一',0,0),(2,'样例二','样例二',0,0);",
            )?;
            assert_eq!(tags::get_or_create(tx, Ns::Personal, "旅行", 1)?.0, 1);
            assert_eq!(tags::get_or_create(tx, Ns::Content, "旅行", 2)?.0, 2);
            Ok(())
        })
        .unwrap();
}

fn query(cursor: Option<i64>, limit: u32) -> Value {
    json!({"args":{"namespace":null,"query":"旅行","cursor":cursor,"limit":limit}})
}

fn choices(window: &Window) -> Vec<TagSelection> {
    let page: TagCandidatePage = call(window, "tags_candidates", query(None, 200));
    page.items
        .into_iter()
        .map(|item| {
            assert!(item.matched_name && item.matched_exact_name);
            assert_eq!(item.usage.tag.id, item.selection.tag_id);
            assert_eq!(item.usage.tag.name, item.selection.name);
            item.selection
        })
        .collect()
}

fn preview(window: &Window, selection: &TagSelection) -> TagDeletePreview {
    let preview: TagDeletePreview = call(window, "tags_delete_preview", json!({"args":selection}));
    assert_eq!(&preview.selection, selection);
    preview
}

fn confirm(preview: &TagDeletePreview, confirmed: bool) -> Value {
    json!({"args":{"selection":preview.selection,"token":preview.token,"confirmed":confirmed}})
}

fn add(selection: &TagSelection) -> Value {
    json!({"args":{"selection":selection,"workId":1}})
}

fn batch(selection: &TagSelection) -> Value {
    json!({"args":{"selection":selection,"workIds":[1,2,2]}})
}

fn conflict(window: &Window, name: &str, args: Value) {
    assert_eq!(fail(window, name, args), ErrorCode::Conflict, "{name}");
}

fn unchanged(service: &Service) {
    service
        .db
        .read(|db| {
            assert_eq!(
                db.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, i64>(0))?,
                2
            );
            assert!(!db.prepare("SELECT 1 FROM work_tags")?.exists([])?);
            Ok(())
        })
        .unwrap();
}

#[test]
fn one_shot_confirm_and_manual_associations_emit_only_committed_changes() {
    let data = tempfile::tempdir().unwrap();
    let (send, changes) = mpsc::channel();
    let (suggest, suggestions) = mpsc::channel();
    let state = AppState::open(app_config(data.path()), move |e| match e {
        crate::events::Event::Library(change) => {
            let _ = send.send(change);
        }
        crate::events::Event::Suggestions(update) => {
            let _ = suggest.send(update.total);
        }
        _ => {}
    })
    .unwrap();
    let (app, window) = mock_app(state);
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    seed(&service);
    let tags = choices(&window);
    assert_eq!(tags.len(), 2);
    assert_ne!(tags[0].token, tags[1].token);
    let unused = &tags[1];
    let chosen = &tags[0];
    let before = preview(&window, unused);
    let mut wrong = unused.clone();
    wrong.token.clone_from(&chosen.token);
    conflict(&window, "work_add_existing_tag", add(&wrong));
    conflict(&window, "works_add_existing_tag", batch(&wrong));
    conflict(&window, "tags_delete_preview", json!({"args":wrong}));
    let mut swapped = confirm(&before, true);
    swapped["args"]["selection"] = json!(chosen);
    conflict(&window, "tags_delete", swapped);
    conflict(&window, "tags_delete", confirm(&before, true));
    let canceled = preview(&window, unused);
    conflict(&window, "tags_delete", confirm(&canceled, false));
    conflict(&window, "tags_delete", confirm(&canceled, true));
    let old = preview(&window, unused);
    let latest = preview(&window, unused);
    conflict(&window, "tags_delete", confirm(&old, true));
    let mut forged = confirm(&latest, true);
    forged["args"]["token"] = json!(chosen.token);
    conflict(&window, "tags_delete", forged);
    let mut malformed = add(chosen);
    malformed["args"]["name"] = json!("禁止退回创建");
    assert!(get_ipc_response(
        &window,
        selected(&window, "work_add_existing_tag", malformed)
    )
    .is_err());
    let mut implicit = confirm(&latest, true);
    implicit["args"]
        .as_object_mut()
        .unwrap()
        .remove("confirmed");
    assert!(get_ipc_response(&window, selected(&window, "tags_delete", implicit)).is_err());
    conflict(
        &window,
        "works_add_existing_tag",
        json!({"args":{"workIds":[1,99],"selection":chosen}}),
    );
    unchanged(&service);
    assert!(matches!(
        changes.recv_timeout(Duration::from_millis(325)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert!(suggestions.try_recv().is_err());

    call::<()>(&window, "tags_delete", confirm(&latest, true));
    let reset = changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    assert!(
        reset.reset
            && reset.added.is_empty()
            && reset.removed.is_empty()
            && reset.updated.is_empty()
    );
    conflict(&window, "tags_delete", confirm(&latest, true));
    conflict(&window, "work_add_existing_tag", add(unused));
    conflict(&window, "works_add_existing_tag", batch(unused));
    assert_eq!(choices(&window).len(), 1);
    assert!(suggestions.try_recv().is_err());

    let single: WorkTagDto = call(&window, "work_add_existing_tag", add(chosen));
    assert_eq!(single.tag.id, chosen.tag_id);
    assert_eq!(single.source, TagSource::Manual);
    assert!(single.confirmed);
    assert_eq!(single.tag.work_count, 1);
    let event = changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    assert!(!event.reset);
    assert_eq!(event.updated, [WorkId(1)]);
    assert_eq!(suggestions.recv_timeout(BACKGROUND_TIMEOUT).unwrap(), 0);

    let result: TagDto = call(&window, "works_add_existing_tag", batch(chosen));
    assert_eq!(result.id, chosen.tag_id);
    assert_eq!(result.work_count, 2);
    let event = changes.recv_timeout(BACKGROUND_TIMEOUT).unwrap();
    assert!(!event.reset);
    assert_eq!(event.updated, [WorkId(1), WorkId(2)]);
    assert_eq!(suggestions.recv_timeout(BACKGROUND_TIMEOUT).unwrap(), 0);
    conflict(&window, "tags_delete_preview", json!({"args":chosen}));
    assert!(changes.try_recv().is_err());
    let old_entry: WorkTagDto = call(
        &window,
        "work_add_tag",
        json!({"args":{"workId":2,"namespace":"personal","name":" 旅行 "}}),
    );
    assert_eq!(old_entry.tag.id, chosen.tag_id);
    assert_eq!(choices(&window).len(), 1);
    state.shutdown();
}

#[test]
fn new_reference_rollback_and_id_reuse_invalidate_the_old_preview_and_selection() {
    let data = tempfile::tempdir().unwrap();
    let (send, changes) = mpsc::channel();
    let state = AppState::open(app_config(data.path()), move |e| {
        if matches!(
            e,
            crate::events::Event::Library(_) | crate::events::Event::Suggestions(_)
        ) {
            let _ = send.send(());
        }
    })
    .unwrap();
    let (app, window) = mock_app(state);
    let state = app.state::<AppState>();
    let service = state.service().unwrap();
    seed(&service);
    let selection = choices(&window).remove(1);
    let issued = preview(&window, &selection);
    service
        .db
        .write(|tx| {
            tx.execute_batch("INSERT INTO tag_vetoes VALUES(1,2,1);")?;
            Ok(())
        })
        .unwrap();
    conflict(&window, "tags_delete", confirm(&issued, true));
    service
        .db
        .write(|tx| {
            assert_eq!(tx.execute("DELETE FROM tag_vetoes WHERE tag_id=2", [])?, 1);
            Ok(())
        })
        .unwrap();
    conflict(&window, "tags_delete", confirm(&issued, true));
    let second = preview(&window, &selection);
    service
        .db
        .write(|tx| {
            tx.execute("DELETE FROM tags WHERE id=2", [])?;
            assert_eq!(tags::get_or_create(tx, Ns::Content, "旅行", 2)?.0, 2);
            Ok(())
        })
        .unwrap();
    conflict(&window, "tags_delete", confirm(&second, true));
    conflict(&window, "work_add_existing_tag", add(&selection));
    conflict(&window, "works_add_existing_tag", batch(&selection));
    conflict(&window, "tags_delete_preview", json!({"args":selection}));
    let fresh = choices(&window).remove(1);
    service
        .db
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER reject_second BEFORE INSERT ON work_tags
             WHEN NEW.work_id=2 BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(get_ipc_response(
        &window,
        selected(&window, "works_add_existing_tag", batch(&fresh))
    )
    .is_err());
    unchanged(&service);
    assert!(matches!(
        changes.recv_timeout(Duration::from_millis(400)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    state.shutdown();
}

fn switch(window: &Window, uid: &str) -> LibraryContext {
    let ticket: SwitchTicket = call(
        window,
        "library_prepare",
        json!({"args":{"libraryUid":uid}}),
    );
    call(window, "library_commit", json!({"args":ticket}))
}

#[test]
fn a_b_a_and_reload_do_not_refresh_old_credentials_for_the_same_id() {
    let data = tempfile::tempdir().unwrap();
    let (app, window) = open_app(data.path());
    let state = app.state::<AppState>();
    let original: DesktopBootstrap = call(&window, "window_bootstrap", json!({}));
    let a = original.context.unwrap();
    seed(&state.service().unwrap());
    let first: TagCandidatePage = call(&window, "tags_candidates", query(None, 1));
    let second: TagCandidatePage = call(&window, "tags_candidates", query(first.next, 1));
    assert!(first.next.is_some() && second.next.is_none());
    conflict(
        &window,
        "tags_candidates",
        json!({"args":{"namespace":"content","cursor":first.next,"query":"旅行","limit":1}}),
    );
    let selected = &second.items[0].selection;
    let deletion = preview(&window, selected);
    let before: DesktopLibraries = call(&window, "libraries_list", json!({}));
    let list: DesktopLibraries = call(
        &window,
        "libraries_manage",
        json!({"args":{
            "revision":before.revision,"operation":{"create":{"displayName":"合成另库","preset":"manga","icon":"book","theme":"dark"}}
        }}),
    );
    let b = &list.libraries.last().unwrap().library_uid;
    assert_eq!(switch(&window, b).library_uid, b.as_str());
    seed(&state.running_library(b).unwrap().unwrap());
    let reject = |uid| {
        let current = choices(&window);
        assert_eq!(current[1].tag_id, selected.tag_id);
        assert_eq!(current[1].namespace, selected.namespace);
        assert_eq!(current[1].name, selected.name);
        conflict(&window, "tags_candidates", query(first.next, 1));
        conflict(&window, "work_add_existing_tag", add(selected));
        conflict(&window, "works_add_existing_tag", batch(selected));
        conflict(&window, "tags_delete_preview", json!({"args":selected}));
        conflict(&window, "tags_delete", confirm(&deletion, true));
        let header = serde_json::to_string(&a).unwrap();
        assert!(get_ipc_response(
            &window,
            with_header("work_add_existing_tag", add(selected), &header)
        )
        .is_err());
        unchanged(&state.running_library(uid).unwrap().unwrap());
    };
    reject(b);
    let again = switch(&window, &a.library_uid);
    assert_ne!(again.selection_epoch, a.selection_epoch);
    reject(&a.library_uid);
    let fresh = choices(&window).remove(1);
    let active = preview(&window, &fresh);
    state.desktop().unwrap().document_started("main").unwrap();
    let boot: DesktopBootstrap = call(&window, "window_bootstrap", json!({}));
    assert_ne!(boot.context.unwrap().selection_epoch, again.selection_epoch);
    conflict(&window, "work_add_existing_tag", add(&fresh));
    conflict(&window, "tags_delete", confirm(&active, true));
    unchanged(&state.running_library(&a.library_uid).unwrap().unwrap());
    state.shutdown();
}

// 请求进入写队列前已通过 Bound，且仍持有旧凭据。文档换代不依赖清空凭据才生效。
#[test]
fn accepted_writes_recheck_the_live_document_inside_the_transaction() {
    let data = tempfile::tempdir().unwrap();
    let (app, _) = open_app(data.path());
    let state = app.state::<AppState>();
    let desktop = state.desktop().unwrap();
    let context = desktop.context("main").unwrap().unwrap();
    let request = desktop.request("main", &context, true).unwrap();
    let receipt = Receipt::new(context, Arc::default());
    request.run(|service| {
        seed(service);
        let accepted = Operation {
            service,
            receipt: &receipt,
        };
        let page = accepted
            .tags_candidates(TagsUsageArgs {
                namespace: None,
                query: None,
                cursor: None,
                limit: 200,
            })
            .unwrap();
        let selection = page.items[1].selection.clone();
        let confirmation = accepted.tags_delete_preview(selection.clone()).unwrap();
        desktop.document_started("main").unwrap();
        let single = accepted.work_add_existing_tag(AddExistingTagArgs {
            work_id: WorkId(1),
            selection: selection.clone(),
        });
        let batch = accepted.works_add_existing_tag(WorksExistingTagArgs {
            work_ids: vec![WorkId(1), WorkId(2)],
            selection,
        });
        let deletion = accepted.tags_delete(TagDeleteArgs {
            selection: confirmation.selection,
            token: confirmation.token,
            confirmed: true,
        });
        for refused in [
            single.unwrap_err(),
            batch.unwrap_err(),
            deletion.unwrap_err(),
        ] {
            assert_eq!(refused.code, ErrorCode::Conflict);
        }
        unchanged(service);
    });
    state.shutdown();
}
