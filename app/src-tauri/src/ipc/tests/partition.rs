//! 使用实际管理路由、主窗口、独占目录和持久操作。模拟运行时只省略退出进程。
use super::*;
use tauri::webview::PageLoadEvent::Started;

// MockRuntime 会保留窗口状态引用。像实际桌面一样跨进程释放目录独占锁，
// 不能通过主动解锁绕开 WAL 与数据库连接的生命周期。
fn stage(stages: &[&str]) -> Option<(PathBuf, String)> {
    const STEP: &str = "BENZI_TEST_PARTITION_IPC_STEP";
    if let Ok(step) = std::env::var(STEP) {
        let dir = std::env::current_dir().unwrap();
        assert!(dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("benzi-partition-ipc-"));
        assert!(stages.contains(&step.as_str()));
        return Some((dir, step));
    }
    let dir = tempfile::Builder::new()
        .prefix("benzi-partition-ipc-")
        .tempdir()
        .unwrap();
    for step in stages {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .current_dir(dir.path())
            .env_remove("BENZI_LIBRARY")
            .env_remove("BENZI_DATA_DIR")
            .env(STEP, step)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{step} {stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    None
}

fn confirm(preview: &PartitionPreview) -> Value {
    json!({"args":{"token":preview.token,"confirmed":true,"targetUid":preview.target_uid,
        "claimLegacy":preview.original_uid.is_none(),"decisions":preview.conflicts.iter().map(|c|json!({"key":c.key,"choice":c.allowed[0]})).collect::<Vec<_>>()}})
}

fn package(source: &Path) -> String {
    let state = AppState::open(app_config(source), |_| {}).unwrap();
    let path = state
        .service()
        .unwrap()
        .backup_create(UiPreferences { entries: vec![] })
        .unwrap()
        .path;
    state.shutdown();
    path
}

#[test]
fn old_restore_and_explicit_restore_share_the_same_restart_and_preserve_newer_writes() {
    let Some((temp, step)) = stage(&["explicit", "explicit-verify", "legacy", "legacy-verify"])
    else {
        return;
    };
    let legacy = step.starts_with("legacy");
    let data = temp.join(if legacy { "legacy" } else { "explicit" });
    if !step.ends_with("verify") {
        let path = package(&data);
        let (app, window) = mock_app(AppState::open(app_config(&data), |_| {}).unwrap());
        let service = app.state::<AppState>().service().unwrap();
        let before = service.record.clone();
        if !legacy {
            call::<()>(
                &window,
                "backup_preferences",
                json!({"args":{"entries":[]}}),
            );
        }
        let start = || {
            if legacy {
                let p: BackupPreview =
                    call(&window, "backup_preview", json!({"args":{"path":path}}));
                (
                    "backup_restore",
                    json!({"args":{"token":p.token,"preferences":{"entries":[]}}}),
                )
            } else {
                let p: PartitionPreview = call(
                    &window,
                    "partition_preview",
                    json!({"args":{"mode":"restore","path":path,"name":null,"roots":[]}}),
                );
                assert_eq!(p.target_uid.as_ref(), Some(&before.library_uid));
                let ticket: PartitionTicket = call(&window, "partition_confirm", confirm(&p));
                ("partition_restart", json!({"args":ticket}))
            }
        };
        let (command, expired) = start();
        service.db.write(|db|{
                db.execute("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES('scan.threads','3',42)",[])?;
                Ok(())
            }).unwrap();
        assert_eq!(fail(&window, command, expired.clone()), ErrorCode::Conflict);
        assert_eq!(fail(&window, command, expired), ErrorCode::Conflict);
        assert!(!data.join(crate::partition::JOURNAL).exists());
        assert!(service
            .db
            .read(|db| Ok(db
                .prepare("SELECT 1 FROM settings WHERE key='scan.threads' AND updated_at=42")?
                .exists([])?))
            .unwrap());
        let (command, fresh) = start();
        call::<()>(&window, command, fresh);
        assert!(!data.join(crate::backup::PENDING).exists());
        return;
    }
    let before = crate::registry::Registry::load(&data)
        .unwrap()
        .unwrap()
        .selected()
        .unwrap()
        .unwrap()
        .clone();
    let state = AppState::open(app_config(&data), |_| {}).unwrap();
    let status = crate::partition::status(&data).unwrap().unwrap();
    assert_eq!(status.phase, "completed", "{}", status.message);
    let service = state.service().unwrap();
    assert_eq!(service.record.library_uid, before.library_uid);
    assert_eq!(service.record.data_generation, before.data_generation + 1);
    state.shutdown();
}

#[test]
fn first_copy_requires_live_document_explicit_destination_and_restart() {
    let Some((temp, step)) = stage(&["submit", "verify"]) else {
        return;
    };
    let data = temp.join("empty");
    if step == "submit" {
        let path = package(&temp.join("source"));
        let request = json!({"args":{"mode":"copy","name":"第一库","path":path,"roots":[]}});
        let (app, window) = switching::open_desktop(&data);
        let host = app.state::<AppState>();
        let preview = || call::<PartitionPreview>(&window, "partition_preview", request.clone());
        let initial = call::<DesktopBootstrap>(&window, "window_bootstrap", json!({}));
        assert!(initial.context.is_none());
        let old = preview();
        assert!(old.target_uid.is_none() && old.retained.is_none() && old.original_uid.is_some());
        host.page_load("main", Started);
        assert_eq!(
            fail(&window, "partition_confirm", confirm(&old)),
            ErrorCode::Conflict
        );
        let current = preview();
        let mut wrong = confirm(&current);
        wrong["args"]["targetUid"] = json!(current.original_uid);
        assert_eq!(
            fail(&window, "partition_confirm", wrong),
            ErrorCode::Conflict
        );
        assert_eq!(
            fail(&window, "partition_confirm", confirm(&current)),
            ErrorCode::Conflict
        );
        let ticket = || call::<PartitionTicket>(&window, "partition_confirm", confirm(&preview()));
        let issued = ticket();
        assert!(!data.join(crate::partition::JOURNAL).exists());
        host.page_load("main", Started);
        assert_eq!(
            fail(&window, "partition_restart", json!({"args":issued})),
            ErrorCode::Conflict
        );
        let issued = ticket();
        call::<()>(&window, "partition_restart", json!({"args":issued}));
        assert_eq!(
            crate::partition::status(&data).unwrap().unwrap().phase,
            "pending"
        );
        return;
    }
    let (app, window) = switching::open_desktop(&data);
    let status = call::<Option<PartitionStatus>>(&window, "partition_status", json!({})).unwrap();
    assert_eq!(status.phase, "completed", "{}", status.message);
    let libraries: DesktopLibraries = call(&window, "libraries_list", json!({}));
    assert_eq!(libraries.libraries.len(), 1);
    assert_eq!(
        Some(&libraries.libraries[0].library_uid),
        status.new_uid.as_ref()
    );
    app.state::<AppState>().shutdown();
}

#[cfg(windows)]
fn wait_idle(s: &Service) {
    wait_for(|| {
        s.scheduler().is_ok()
            && s.db
                .read(|db| {
                    Ok(!db
                        .prepare("SELECT 1 FROM jobs WHERE state IN ('queued','running')")?
                        .exists([])?)
                })
                .unwrap()
    });
}

#[cfg(windows)]
#[test]
fn scan_recovery_precedes_restart_and_never_mutates_during_preview() {
    let Some((temp, step)) = stage(&["interrupt", "submit", "verify"]) else {
        return;
    };
    let data = temp.join("data");
    let request = json!({"args":{"mode":"split","name":"第二库","path":null,"roots":["2"]}});
    if step == "interrupt" {
        let (app, window) = open_app(&data);
        let host = app.state::<AppState>();
        let service = host.service().unwrap();
        wait_idle(&service);
        for name in ["甲", "乙"] {
            let root = temp.join(name);
            fs::create_dir(&root).unwrap();
            call::<RootDto>(&window, "roots_add", json!({"args":{"path":root}}));
        }
        wait_for(|| {
            call::<Vec<RootDto>>(&window, "roots_list", json!({}))
                .iter()
                .all(|r| r.last_full_scan_at.is_some())
        });
        wait_idle(&service);
        let id=service.db.write(|tx|{
            tx.execute("INSERT INTO scan_runs(root_id,mode,status,threads,started_at) VALUES(1,'full','running',1,1)",[])?;
            Ok(tx.last_insert_rowid())
        }).unwrap();
        assert_eq!(
            fail(&window, "partition_preview", request.clone()),
            ErrorCode::Conflict
        );
        assert!(service
            .db
            .read(|db| Ok(db
                .prepare("SELECT 1 FROM scan_runs WHERE id=? AND status='running'")?
                .exists([id])?))
            .unwrap());
        host.shutdown();
        fs::write(temp.join("scan-id"), id.to_string()).unwrap();
        return;
    }
    if step == "submit" {
        let old_scan = fs::read_to_string(temp.join("scan-id"))
            .unwrap()
            .parse::<i64>()
            .unwrap();
        let state = AppState::open(app_config(&data), |_| {}).unwrap();
        let service = state.service().unwrap();
        assert!(service.db.read(|db|Ok(db.prepare("SELECT 1 FROM scan_runs WHERE id=? AND status='cancelled' AND finished_at IS NOT NULL")?.exists([old_scan])?)).unwrap());
        let (app, window) = mock_app(state);
        let host = app.state::<AppState>();
        host.start();
        wait_for(|| {
            service
                .db
                .read(|db| {
                    Ok(db
                        .prepare("SELECT 1 FROM scan_runs WHERE id>? AND status='ok'")?
                        .exists([old_scan])?)
                })
                .unwrap()
        });
        wait_idle(&service);
        service.db.write(|tx|{
            tx.execute_batch("
             INSERT INTO works(id,title,title_norm,notes,created_at,updated_at) VALUES(1,'合成同作','shared','合成笔记',1,1);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,fp,status,added_at,updated_at,seen_scan_id) VALUES
             (1,1,1,'left','left','folder',10,1,8,zeroblob(16),'ok',1,1,(SELECT max(id) FROM scan_runs WHERE root_id=1 AND status='ok')),
             (2,1,2,'right','right','folder',20,1,9,zeroblob(16),'ok',1,1,(SELECT max(id) FROM scan_runs WHERE root_id=2 AND status='ok'));
             INSERT INTO duplicate_ignores(kind,key,members,created_at) VALUES('versions','1','[1,2]',10);
             INSERT INTO progress VALUES(1,5,8,11),(2,2,9,12);")?;
            Ok(())
        }).unwrap();
        let preview = || call::<PartitionPreview>(&window, "partition_preview", request.clone());
        let before = preview();
        assert_eq!(before.moved.as_ref().unwrap().roots, ["乙"]);
        assert_eq!(
            before.moved.as_ref().unwrap().progress.as_deref(),
            Some("1")
        );
        assert!(before
            .conflicts
            .iter()
            .any(|c| c.key == "work:1:notes" && c.subject == "合成同作"));
        assert!(before
            .conflicts
            .iter()
            .any(|c| c.key == "duplicates:versions:1"
                && c.subject.contains("合成同作")
                && c.allowed == [PartitionChoice::AcknowledgeLoss]));
        let mut partial = confirm(&before);
        partial["args"]["decisions"].as_array_mut().unwrap().pop();
        assert_eq!(
            fail(&window, "partition_confirm", partial),
            ErrorCode::InvalidArgument
        );
        let before = preview();
        let selection = host.desktop().unwrap();
        let context = selection.context("main").unwrap().unwrap();
        let writing = selection.request("main", &context, true).unwrap();
        assert_eq!(
            fail(&window, "partition_confirm", confirm(&before)),
            ErrorCode::Busy
        );
        drop(writing);
        let ticket: PartitionTicket = call(&window, "partition_confirm", confirm(&before));
        assert_eq!(
            fail(&window, "partition_confirm", confirm(&before)),
            ErrorCode::Conflict
        );
        let backup = service.backups.active.lock().unwrap();
        assert_eq!(
            fail(&window, "partition_restart", json!({"args":ticket})),
            ErrorCode::Busy
        );
        drop(backup);
        assert!(!data.join(crate::partition::JOURNAL).exists());
        assert_eq!(
            fail(&window, "partition_restart", json!({"args":ticket})),
            ErrorCode::Conflict
        );
        let ticket: PartitionTicket = call(&window, "partition_confirm", confirm(&preview()));
        call::<()>(&window, "partition_restart", json!({"args":ticket}));
        let record = fs::read_to_string(data.join(crate::partition::JOURNAL)).unwrap();
        assert!(!record.contains("合成同作") && !record.contains("合成笔记"));
        return;
    }
    let (app, window) = switching::open_desktop(&data);
    let status = call::<Option<PartitionStatus>>(&window, "partition_status", json!({})).unwrap();
    assert_eq!(status.phase, "completed", "{}", status.message);
    assert_eq!(
        call::<DesktopLibraries>(&window, "libraries_list", json!({}))
            .libraries
            .len(),
        2
    );
    app.state::<AppState>().shutdown();
}
