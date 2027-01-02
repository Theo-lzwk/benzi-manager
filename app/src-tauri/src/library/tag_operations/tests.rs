//! 词表只从临时数据目录读取。发布通过已有离线假响应入口完成。
use super::*;
use crate::{online::tests::install_dictionary, state::selection_tests::pair};
use benzi_core::{db::backup, online};
use std::{
    fs,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

const WAIT: Duration = Duration::from_secs(30);

fn seed(service: &Service) {
    service.db.write(|tx| {
        tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(2,'B','b',1,1)", [])?;
        tags::get_or_create(tx, tags::TagNamespace::Content, "目标", 2)?;
        online::record(tx, "other", "newterm", true)
    }).unwrap();
}

fn row(service: &Service, context: &Context) -> selection::Candidate {
    service
        .candidate_page(
            wire::TagsUsageArgs {
                namespace: None,
                query: None,
                cursor: None,
                limit: 10,
            },
            selection::Library {
                uid: context.library_uid.clone(),
                generation: context.data_generation,
            },
            None,
        )
        .unwrap()
        .items
        .remove(0)
}

fn dictionary(name: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "version": 6, "data": [{"namespace": "other", "data": {"newterm": {"name":name}}}]
    }))
    .unwrap()
}

fn conflict<T>(result: Result<T, IpcError>) {
    let failure = result.err().expect("应拒绝过期或不完整的词表");
    assert_eq!(failure.code, wire::ErrorCode::Conflict);
    assert!(failure.detail.unwrap().contains("词表"));
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Single,
    Batch,
    Delete,
}

fn publication(action: Action, after_write: bool) {
    let tmp = tempdir().unwrap();
    let (state, other) = pair(tmp.path());
    let service = state.service().unwrap();
    seed(&service);
    let desk = state.desktop().unwrap();
    let context = desk.context("main").unwrap().unwrap();
    let request = desk.request("main", &context, true).unwrap();
    let deleting = action == Action::Delete;
    install_dictionary(&other, &dictionary(if deleting { "别处" } else { "目标" }));
    let candidate = row(&service, &context);
    assert_eq!(candidate.raw_tags.is_empty(), deleting);
    let choice = candidate.choice;
    let plan = deleting.then(|| service.preview_tag_deletion(choice.clone()).unwrap());
    let before = service.db.read(backup::restore_revision).unwrap();
    let snapshot = service.local_dictionary().unwrap().0;
    let references = Arc::strong_count(&snapshot);
    let (entered, started) = mpsc::channel();
    let (resume, pause) = mpsc::channel();
    let (after, mutated) = mpsc::channel();
    let (finish, held) = mpsc::channel();
    let ctx = context.clone();
    thread::scope(|scope| {
        let blocker = (!after_write).then(|| {
            scope.spawn(|| {
                service.db.write(move |_| {
                    entered.send(()).unwrap();
                    pause.recv_timeout(WAIT).unwrap();
                    Ok(())
                })
            })
        });
        if blocker.is_some() {
            started.recv_timeout(WAIT).unwrap();
        }
        let attempt = scope.spawn(move || {
            request.run(|live| {
                if !after_write {
                    return match action {
                        Action::Single => live
                            .add_existing_to_work(ctx, wire::WorkId(1), choice)
                            .map(drop),
                        Action::Batch => live
                            .add_existing_to_works(
                                ctx,
                                vec![wire::WorkId(1), wire::WorkId(2)],
                                choice,
                            )
                            .map(drop),
                        Action::Delete => live.delete_unused_tag(ctx, plan.unwrap()),
                    };
                }
                // 让真实写锁与事务保持打开。此时 SQL 已改变行，等待发布后才到事务尾复核。
                live.write_tags(ctx, deleting, move |tx, dict| {
                    if let Some(plan) = plan {
                        tags::deletion::delete(tx, dict, plan)?;
                        assert!(!tx.prepare("SELECT 1 FROM tags")?.exists([])?);
                    } else {
                        let mut works = vec![wire::WorkId(1)];
                        if action == Action::Batch {
                            works.push(wire::WorkId(2));
                        }
                        let selected = work_selection(works).unwrap();
                        works::add_existing_tag(tx, &selected, &choice, dict, now_ms())?;
                        let links: i64 =
                            tx.query_row("SELECT count(*) FROM work_tags", [], |r| r.get(0))?;
                        assert_eq!(links, if action == Action::Batch { 2 } else { 1 });
                    }
                    after.send(()).unwrap();
                    held.recv_timeout(WAIT).unwrap();
                    Ok(())
                })
            })
        });
        if after_write {
            mutated.recv_timeout(WAIT).unwrap();
        } else {
            let until = Instant::now() + WAIT;
            while Arc::strong_count(&snapshot) <= references {
                assert!(Instant::now() < until && !attempt.is_finished());
                thread::sleep(Duration::from_millis(3));
            }
        }
        install_dictionary(&other, &dictionary(if deleting { "目标" } else { "别处" }));
        assert!(!Arc::ptr_eq(
            &snapshot,
            &service.local_dictionary().unwrap().0
        ));
        let latest = row(&service, &context);
        assert_ne!(latest.raw_tags.is_empty(), deleting);
        if deleting {
            assert!(service.preview_tag_deletion(latest.choice).is_err());
        }
        if let Some(blocker) = blocker {
            resume.send(()).unwrap();
            blocker.join().unwrap().unwrap();
        } else {
            finish.send(()).unwrap();
        }
        conflict(attempt.join().unwrap());
    });
    assert_eq!(before, service.db.read(backup::restore_revision).unwrap());
    service
        .db
        .read(|conn| {
            assert!(!conn.prepare("SELECT 1 FROM work_tags")?.exists([])?);
            assert!(conn
                .prepare("SELECT 1 FROM tags WHERE id=1 AND name='目标'")?
                .exists([])?);
            Ok(())
        })
        .unwrap();
    state.shutdown();
}

#[test]
fn waiting_single_batch_and_deletion_reject_a_new_publication() {
    for action in [Action::Single, Action::Batch, Action::Delete] {
        publication(action, false);
    }
}

#[test]
fn publication_after_provisional_writes_rolls_back_before_commit() {
    for action in [Action::Single, Action::Batch, Action::Delete] {
        publication(action, true);
    }
}

// 同一路径上程序外的替换不会经由公共发布。即使版本、长度和修改时间都没变，也不能使用旧表。
#[test]
fn replacement_after_loading_invalidates_both_preview_and_confirmation() {
    for (before, replacement) in [
        (dictionary("别处"), dictionary("目标")),
        (
            dictionary(""),
            String::from_utf8(dictionary(""))
                .unwrap()
                .replace("newterm", "oldterm")
                .into_bytes(),
        ),
        (dictionary("别处"), b"{".to_vec()),
    ] {
        let tmp = tempdir().unwrap();
        let (state, other) = pair(tmp.path());
        let service = state.service().unwrap();
        seed(&service);
        let context = state.desktop().unwrap().context("main").unwrap().unwrap();
        install_dictionary(&other, &before);
        let path = service.catalog.data.join("ehtag").join("db.text.json");
        let choice = row(&service, &context).choice;
        let plan = service.preview_tag_deletion(choice.clone()).unwrap();
        let revision = service.db.read(backup::restore_revision).unwrap();
        let old_time = path.metadata().unwrap().modified().unwrap();
        if replacement.len() > 1 {
            assert_eq!(before.len(), replacement.len());
        }
        fs::write(&path, &replacement).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        assert_eq!(
            service.local_dictionary().unwrap().1.version.as_deref(),
            Some("6")
        );
        conflict(service.preview_tag_deletion(choice.clone()));
        conflict(service.delete_unused_tag(context, plan));
        assert_eq!(service.db.read(backup::restore_revision).unwrap(), revision);
        assert_eq!(fs::read(&path).unwrap(), replacement);
        fs::write(&path, before).unwrap();
        service.preview_tag_deletion(choice.clone()).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_DICTIONARY_BYTES + 1)
            .unwrap();
        conflict(service.preview_tag_deletion(choice));
        assert_eq!(service.db.read(backup::restore_revision).unwrap(), revision);
        state.shutdown();
    }
}

#[test]
fn same_size_file_swap_inside_a_transaction_does_not_commit() {
    use std::io::Write;
    for in_place in [false, true] {
        let tmp = tempdir().unwrap();
        let (state, other) = pair(tmp.path());
        let service = state.service().unwrap();
        seed(&service);
        let context = state.desktop().unwrap().context("main").unwrap().unwrap();
        install_dictionary(&other, &dictionary("别处"));
        let path = service.catalog.data.join("ehtag").join("db.text.json");
        let plan = service
            .preview_tag_deletion(row(&service, &context).choice)
            .unwrap();
        let revision = service.db.read(backup::restore_revision).unwrap();
        let mut replacement = tempfile::NamedTempFile::new_in(path.parent().unwrap()).unwrap();
        replacement.write_all(&dictionary("目标")).unwrap();
        replacement.as_file().sync_all().unwrap();
        let original = path.metadata().unwrap();
        assert_eq!(
            original.len(),
            replacement.as_file().metadata().unwrap().len()
        );
        replacement
            .as_file()
            .set_modified(original.modified().unwrap())
            .unwrap();
        let (entered, started) = mpsc::channel();
        let (finish, resume) = mpsc::channel();
        thread::scope(|scope| {
            let attempt = scope.spawn(|| {
                service.write_tags(context, true, move |tx, dict| {
                    tags::deletion::delete(tx, dict, plan)?;
                    entered.send(()).unwrap();
                    resume.recv_timeout(WAIT).unwrap();
                    Ok(())
                })
            });
            started.recv_timeout(WAIT).unwrap();
            // 事务等待时没有句柄阻止原子替换或其他写方。原地写也不能靠恢复时间绕过逐字节核对。
            assert!(fs::OpenOptions::new().write(true).open(&path).is_ok());
            assert!(fs::File::open(&path).is_ok());
            if in_place {
                fs::write(&path, dictionary("目标")).unwrap();
                fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(original.modified().unwrap())
                    .unwrap();
                assert_eq!(
                    original.modified().unwrap(),
                    path.metadata().unwrap().modified().unwrap()
                );
            } else {
                replacement.persist(&path).unwrap();
            }
            finish.send(()).unwrap();
            conflict(attempt.join().unwrap());
        });
        assert_eq!(service.db.read(backup::restore_revision).unwrap(), revision);
        state.shutdown();
    }
}

#[test]
fn installed_corruption_is_distinct_from_absence_or_failed_refresh_with_a_valid_old_table() {
    for case in ["absent", "corrupt", "failed", "failed_first", "lost"] {
        let tmp = tempdir().unwrap();
        let folder = tmp.path().join("data").join("ehtag");
        if case == "corrupt" {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("db.text.json"), "{").unwrap();
        }
        let (state, other) = pair(tmp.path());
        let service = state.service().unwrap();
        seed(&service);
        let context = state.desktop().unwrap().context("main").unwrap().unwrap();
        if case == "failed_first" {
            assert!(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| install_dictionary(
                    &other, b"{"
                )))
                .is_err()
            );
            let status = service.local_dictionary().unwrap().1;
            assert!(status.failed && status.version.is_none() && status.downloaded_at.is_none());
        }
        if matches!(case, "failed" | "lost") {
            install_dictionary(&other, &dictionary("别处"));
            if case == "failed" {
                // 原离线夹具用 unwrap 断言发布成功，这次故意提供无效响应并核实旧表。
                assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    install_dictionary(&other, b"{")
                }))
                .is_err());
                let (cached, status) = service.local_dictionary().unwrap();
                assert!(status.failed && status.version.as_deref() == Some("6"));
                assert_eq!(cached.zh("other", "newterm"), Some("别处"));
            } else {
                fs::remove_file(folder.join("db.text.json")).unwrap();
            }
        }
        let before = service.db.read(backup::restore_revision).unwrap();
        let choice = row(&service, &context).choice;
        let plan = service.preview_tag_deletion(choice);
        if matches!(case, "corrupt" | "lost") {
            conflict(plan);
            assert_eq!(before, service.db.read(backup::restore_revision).unwrap());
        } else {
            service.delete_unused_tag(context, plan.unwrap()).unwrap();
            assert_ne!(before, service.db.read(backup::restore_revision).unwrap());
            assert!(!service
                .db
                .read(|c| Ok(c.prepare("SELECT 1 FROM tags")?.exists([])?))
                .unwrap());
        }
        state.shutdown();
    }
}

#[cfg(windows)]
#[test]
fn open_writer_case_variants_and_publication_round_trip_respect_the_file_boundary() {
    let tmp = tempdir().unwrap();
    let (state, other) = pair(tmp.path());
    let service = state.service().unwrap();
    seed(&service);
    let context = state.desktop().unwrap().context("main").unwrap().unwrap();
    let none = TagVocabulary::capture(&service, true).unwrap();
    let table = dictionary("别处");
    install_dictionary(&other, &table);
    assert!(none.check(&service, true).is_err());
    let path = service.catalog.data.join("EHTAG").join("DB.TEXT.JSON");
    assert_eq!(fs::read(&path).unwrap(), table);
    let choice = row(&service, &context).choice;
    let before = service.db.read(backup::restore_revision).unwrap();
    let plan = service.preview_tag_deletion(choice.clone()).unwrap();
    let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    conflict(service.preview_tag_deletion(choice.clone()));
    conflict(service.delete_unused_tag(context, plan));
    // 正式词关联只核对本机已发布的快照，不要求独占公开词表。
    let associate = TagVocabulary::capture(&service, false).unwrap();
    assert!(associate.file.is_none());
    associate.check(&service, true).unwrap();
    assert!(service.local_dictionary().unwrap().1.version.is_some());
    assert_eq!(fs::read(&path).unwrap(), table);
    drop(writer);
    let first = TagVocabulary::capture(&service, true).unwrap();
    assert!(fs::OpenOptions::new().write(true).open(&path).is_ok());
    let second = TagVocabulary::capture(&service, true).unwrap();
    install_dictionary(&other, &dictionary("目标"));
    assert!(first.check(&service, true).is_err());
    // 新词表已经正常发布，重新预检给出具体的原词引用原因，旧快照另由上方校验拒绝。
    let linked = service.preview_tag_deletion(choice.clone()).err().unwrap();
    assert_eq!(linked.code, wire::ErrorCode::Conflict);
    assert!(linked.detail.unwrap().contains("原词"));
    install_dictionary(&other, &table);
    assert!(second.check(&service, true).is_err());
    assert!(TagVocabulary::capture(&service, true)
        .unwrap()
        .check(&service, true)
        .is_ok());
    service.preview_tag_deletion(choice).unwrap();
    assert_eq!(service.db.read(backup::restore_revision).unwrap(), before);
    state.shutdown();
}

#[cfg(windows)]
#[test]
fn reloading_while_a_delete_waits_releases_the_read_handle_after_refusal() {
    let tmp = tempdir().unwrap();
    let (state, other) = pair(tmp.path());
    let service = state.service().unwrap();
    seed(&service);
    let desktop = state.desktop().unwrap();
    let context = desktop.context("main").unwrap().unwrap();
    let request = desktop.request("main", &context, true).unwrap();
    install_dictionary(&other, &dictionary("别处"));
    let path = service.catalog.data.join("ehtag").join("db.text.json");
    let plan = service
        .preview_tag_deletion(row(&service, &context).choice)
        .unwrap();
    let before = service.db.read(backup::restore_revision).unwrap();
    let dict = service.local_dictionary().unwrap().0;
    let references = Arc::strong_count(&dict);
    let (entered, waiting) = mpsc::channel();
    let (give_back, blocked) = mpsc::channel();
    thread::scope(|scope| {
        let blocker = scope.spawn(|| {
            service.db.write(move |_| {
                entered.send(()).unwrap();
                blocked.recv_timeout(WAIT).unwrap();
                Ok(())
            })
        });
        waiting.recv_timeout(WAIT).unwrap();
        let attempt =
            scope.spawn(move || request.run(|live| live.delete_unused_tag(context, plan)));
        let until = Instant::now() + WAIT;
        while Arc::strong_count(&dict) <= references {
            assert!(Instant::now() < until && !attempt.is_finished());
            thread::sleep(Duration::from_millis(5));
        }
        desktop.document_started("main").unwrap();
        give_back.send(()).unwrap();
        blocker.join().unwrap().unwrap();
        let failure = attempt.join().unwrap().unwrap_err();
        assert_eq!(failure.code, wire::ErrorCode::Conflict);
        assert!(failure.detail.unwrap().contains("资料库选择"));
    });
    assert!(fs::OpenOptions::new().write(true).open(&path).is_ok());
    assert_eq!(service.db.read(backup::restore_revision).unwrap(), before);
    state.shutdown();
}

#[test]
fn provisional_delete_rolls_back_on_reload_shutdown_or_republication_and_can_retry() {
    for case in [
        "switch_and_reload",
        "stop",
        "round_trip",
        "corrupt",
        "lost",
        "first_install",
    ] {
        let tmp = tempdir().unwrap();
        let (state, other) = pair(tmp.path());
        let service = state.service().unwrap();
        seed(&service);
        let desktop = state.desktop().unwrap();
        let context = desktop.context("main").unwrap().unwrap();
        let request = desktop.request("main", &context, true).unwrap();
        let original = dictionary("别处");
        if case != "first_install" {
            install_dictionary(&other, &original);
        }
        let plan = service
            .preview_tag_deletion(row(&service, &context).choice)
            .unwrap();
        let before = service.db.read(backup::restore_revision).unwrap();
        let old = service.local_dictionary().unwrap().0;
        let path = service.catalog.data.join("ehtag").join("db.text.json");
        let (entered, changed) = mpsc::channel();
        let (finish, resume) = mpsc::channel();
        let ctx = context.clone();
        let result = thread::scope(|scope| {
            let attempt = scope.spawn(move || {
                request.run(|live| {
                    live.write_tags(ctx, true, move |tx, dict| {
                        tags::deletion::delete(tx, dict, plan)?;
                        assert!(!tx.prepare("SELECT 1 FROM tags")?.exists([])?);
                        entered.send(()).unwrap();
                        resume.recv_timeout(WAIT).unwrap();
                        Ok(())
                    })
                })
            });
            changed.recv_timeout(WAIT).unwrap();
            match case {
                "switch_and_reload" => {
                    let id = desktop
                        .begin("main", Some(&context), &other.record.library_uid)
                        .unwrap();
                    desktop.finish("main", id, Ok(other.clone())).unwrap();
                    assert_eq!(
                        desktop.commit("main", id).unwrap_err().code,
                        wire::ErrorCode::Busy
                    );
                    assert_eq!(desktop.context("main").unwrap().unwrap(), context);
                    desktop.document_started("main").unwrap();
                    assert_ne!(desktop.context("main").unwrap().unwrap(), context);
                }
                "stop" => service.begin_stop(),
                "round_trip" => {
                    install_dictionary(&other, &dictionary("目标"));
                    install_dictionary(&other, &original);
                    let current = service.local_dictionary().unwrap().0;
                    assert!(old.same_contents(&current));
                    assert!(!Arc::ptr_eq(&old, &current));
                }
                "corrupt" => fs::write(&path, b"{").unwrap(),
                "lost" => fs::remove_file(&path).unwrap(),
                "first_install" => install_dictionary(&other, &dictionary("目标")),
                _ => unreachable!(),
            }
            assert_eq!(before, service.db.read(backup::restore_revision).unwrap());
            finish.send(()).unwrap();
            attempt.join().unwrap()
        });
        if matches!(case, "switch_and_reload" | "stop") {
            let failure = result.unwrap_err();
            assert_eq!(failure.code, wire::ErrorCode::Conflict);
            assert!(failure.detail.unwrap().contains("资料库选择"));
        } else {
            conflict(result);
        }
        assert_eq!(before, service.db.read(backup::restore_revision).unwrap());
        if case != "stop" {
            install_dictionary(&other, &original);
            let current = desktop.context("main").unwrap().unwrap();
            let retry = service
                .preview_tag_deletion(row(&service, &current).choice)
                .unwrap();
            desktop
                .request("main", &current, true)
                .unwrap()
                .run(|live| live.delete_unused_tag(current, retry))
                .unwrap();
            assert!(!service
                .db
                .read(|c| Ok(c.prepare("SELECT 1 FROM tags")?.exists([])?))
                .unwrap());
        }
        state.shutdown();
    }
}

// 词表完整解析只在删除预检和入队前发生，另测入队到提交返回的时间上界。
#[test]
#[ignore = "单独运行的热缓存合成词表测量"]
fn installed_vocabulary_cost() {
    measure_dictionary(10_000, false);
}

#[test]
#[ignore = "单独运行的热缓存小词表测量"]
fn small_vocabulary_cost() {
    measure_dictionary(1, false);
}

#[test]
#[ignore = "单独运行的热缓存词表边界测量"]
fn maximum_file_cost() {
    measure_dictionary(10_000, true);
}

fn measure_dictionary(count: usize, at_limit: bool) {
    let tmp = tempdir().unwrap();
    let (state, other) = pair(tmp.path());
    let service = state.service().unwrap();
    seed(&service);
    let context = state.desktop().unwrap().context("main").unwrap().unwrap();
    let mut terms = serde_json::Map::new();
    for i in 0..count {
        terms.insert(
            format!("term{i}"),
            serde_json::json!({"name":format!("样例{i}")}),
        );
    }
    let mut bytes = serde_json::to_vec(&serde_json::json!({
        "version": 6, "data": [{"namespace": "other", "data":terms}]
    }))
    .unwrap();
    if at_limit {
        bytes.resize(MAX_DICTIONARY_BYTES as usize, b' ');
    }
    install_dictionary(&other, &bytes);
    println!(
        "DATASET {}",
        serde_json::json!({"cache":"warm", "profile":"debug", "synthetic":true,
        "terms":count,"spacePaddingToLimit":at_limit,"bytes":bytes.len(),"works":2,"tags":1,"previews":1,"deletions":1})
    );
    let mut previews = vec![];
    let mut confirmations = vec![];
    let mut transactions = vec![];
    for sample in 0..8 {
        let choice = row(&service, &context).choice;
        let start = Instant::now();
        let plan = service.preview_tag_deletion(choice).unwrap();
        let check = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        let snapshot = TagVocabulary::capture(&service, true).unwrap();
        let lock_start = Instant::now();
        service
            .write_checked_tags(context.clone(), snapshot, move |tx, dict| {
                tags::deletion::delete(tx, dict, plan)
            })
            .unwrap();
        let transaction = lock_start.elapsed().as_secs_f64() * 1000.0;
        service.events.tag_deleted(&context);
        let confirmation = start.elapsed().as_secs_f64() * 1000.0;
        if sample != 0 {
            previews.push(check);
            confirmations.push(confirmation);
            transactions.push(transaction);
        }
        service
            .db
            .write(|tx| {
                assert!(!tx.prepare("SELECT 1 FROM tags")?.exists([])?);
                tags::get_or_create(tx, tags::TagNamespace::Content, "目标", 2)
            })
            .unwrap();
    }
    for (metric, runs) in [
        ("preview", previews),
        ("confirm", confirmations),
        ("queueToCommit", transactions),
    ] {
        let mut sorted = runs.clone();
        sorted.sort_unstable_by(f64::total_cmp);
        println!(
            "PERF {}",
            serde_json::json!({"metric":metric,"unit":"ms","runs":runs,
            "p50":sorted[3],"p95":sorted[6],"max":sorted[6]})
        );
    }
    state.shutdown();
}
