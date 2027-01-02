use super::*;
use benzi_core::{
    config::{AppInfo, InstallMode},
    db::repo::{jobs as repo_jobs, roots},
    volumes::VolumeProbe,
};
use benzi_ipc::{AddRootArgs, ServicesState};
use benzi_platform::{BusType, MountedVolume, MountedVolumes, PlatformError, VolumeInfo};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

const TEST_TIMEOUT: Duration = Duration::from_secs(20);

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

fn write_synthetic_comic(dir: &Path, pages: usize) {
    fs::create_dir_all(dir).unwrap();
    for i in 1..=pages {
        fs::write(dir.join(format!("{i:03}.png")), TINY_PNG).unwrap();
    }
}

fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                let bytes = fs::read(&path).unwrap();
                let mtime = meta.modified().unwrap();
                out.insert(path, (bytes, mtime));
            }
        }
    }
    out
}

fn wait_until(mut cond: impl FnMut() -> bool, label: &str) {
    let deadline = Instant::now() + TEST_TIMEOUT;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("timeout waiting for {label}");
}

fn assert_no_host_path(body: &str, forbidden_markers: &[&str]) {
    for marker in forbidden_markers {
        assert!(
            !body.contains(marker),
            "response leaked forbidden host path marker {marker:?}: {body}"
        );
    }
    for generic in [
        "C:\\", "D:\\", "E:\\", "F:\\", "J:\\", "rel_path", "relPath", "rootPath",
    ] {
        assert!(
            !body.contains(generic),
            "response leaked path token {generic:?}: {body}"
        );
    }
}

fn start_test_http(
    service: &Arc<Service>,
) -> (
    RemoteServerHandle,
    Arc<AtomicBool>,
    String,
    reqwest::blocking::Client,
) {
    let active = Arc::new(AtomicBool::new(true));
    let cfg = Config {
        enabled: true,
        bind_mode: "loopback".into(),
        port: 0,
        password_hash: Some(benzi_server::hash_password("123456").unwrap()),
        guest_enabled: true,
        guest_password_hash: Some(benzi_server::hash_password("654321").unwrap()),
        server_name: "合成测试服务".into(),
        ..Default::default()
    };
    let handle = RemoteServerHandle::start(
        cfg,
        Arc::new(TauriServerBackend(service.clone(), active.clone(), None)),
    )
    .unwrap();
    let base = format!("http://{}", handle.local_addr());
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    (handle, active, base, client)
}

fn login_token(client: &reqwest::blocking::Client, base: &str, password: &str) -> (String, Value) {
    let resp = client
        .post(format!("{base}/api/v1/auth/login"))
        .json(&json!({ "password": password, "deviceName": "测试手机" }))
        .send()
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().unwrap();
    let token = body["token"].as_str().unwrap().to_owned();
    (token, body)
}

fn app_info(data_dir: &Path) -> AppInfo {
    AppInfo {
        install_mode: InstallMode::Portable,
        version: "0.4.3-test",
        data_dir: data_dir.to_owned(),
        library: None,
        library_readable: false,
    }
}

#[cfg(windows)]
#[test]
fn remote_refresh_real_queue_discovers_new_work_dedupes_and_preserves_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let lib_root = tmp.path().join("synthetic-library-alpha");
    write_synthetic_comic(&lib_root.join("initial-comic"), 2);

    let (ready_tx, ready_rx) = mpsc::channel();
    let state = crate::state::AppState::open(app_info(&data_dir), move |event| {
        if let Event::Services(status) = event {
            let _ = ready_tx.send(status);
        }
    })
    .unwrap();
    state.start();
    let services = ready_rx.recv_timeout(TEST_TIMEOUT).unwrap();
    assert_eq!(services.state, ServicesState::Ready);

    let service = state.service().unwrap();
    let added_root = service
        .roots_add(AddRootArgs {
            path: lib_root.to_string_lossy().into_owned(),
        })
        .unwrap();
    let root_id = RootId(added_root.id.0);

    // 等待初始全量扫描完成并入库 1 部合成作品
    wait_until(
        || {
            service
                .db
                .read(|c| {
                    let works: i64 = c.query_row("SELECT count(*) FROM works", [], |r| r.get(0))?;
                    let active_scans: i64 = c.query_row(
                        "SELECT count(*) FROM jobs WHERE kind IN ('scan_full','scan_incremental') AND state IN ('queued','running')",
                        [],
                        |r| r.get(0),
                    )?;
                    Ok(works == 1 && active_scans == 0)
                })
                .unwrap_or(false)
        },
        "initial full scan completion",
    );

    let (mut handle, _active, base, client) = start_test_http(&service);
    let host_header = handle.local_addr().to_string();
    let lib_root_str = lib_root.to_string_lossy();
    let forbidden = ["synthetic-library-alpha", lib_root_str.as_ref()];

    // 1) 能力声明与鉴权/角色/同源/入参校验
    let health: Value = client
        .get(format!("{base}/api/v1/health"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert!(health["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "libraryRefresh"));

    // 未认证返回 401
    let unauth = client
        .post(format!("{base}/api/v1/library/refresh"))
        .send()
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // 登录管理员和访客
    let (admin_token, admin_login) = login_token(&client, &base, "123456");
    assert!(admin_login["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "libraryRefresh"));
    let (guest_token, _) = login_token(&client, &base, "654321");

    // 访客调用 POST / GET 均被拒 403
    let guest_post = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&guest_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(guest_post.status().as_u16(), 403);
    let guest_get = client
        .get(format!("{base}/api/v1/library/refresh?jobs=1"))
        .bearer_auth(&guest_token)
        .send()
        .unwrap();
    assert_eq!(guest_get.status().as_u16(), 403);

    // 跨站 Origin 返回 403
    let bad_origin = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .header("Origin", "http://evil.invalid")
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(bad_origin.status().as_u16(), 403);

    // 携带非法路径参数返回 400
    let bad_payload = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .json(&json!({ "path": lib_root.to_string_lossy() }))
        .send()
        .unwrap();
    assert_eq!(bad_payload.status().as_u16(), 400);

    // 注销后的旧会话返回 401
    let (revoked_token, _) = login_token(&client, &base, "123456");
    let logout_res = client
        .post(format!("{base}/api/v1/auth/logout"))
        .bearer_auth(&revoked_token)
        .send()
        .unwrap();
    assert_eq!(logout_res.status().as_u16(), 204);
    let revoked_post = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&revoked_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(revoked_post.status().as_u16(), 401);

    // 2) 停用目录监视器，模拟外部下载完成写入新合规漫画，记录全部源文件内容与 mtime
    service.stop_watching(root_id).unwrap();
    write_synthetic_comic(&lib_root.join("downloaded-comic"), 3);
    let before_files = snapshot_tree(&lib_root);
    assert_eq!(before_files.len(), 5);

    // 刷新前：新作品查不到
    let before_works: Value = client
        .get(format!("{base}/api/v1/library/works?ratingVersion=2"))
        .bearer_auth(&admin_token)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(before_works["total"], 1);
    assert!(!before_works["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["title"]
            .as_str()
            .unwrap_or_default()
            .contains("downloaded")));

    // 3) 管理员连续点击两次，验证真实队列只入队 1 条增量扫描任务（deduped=true 返回同一 jobId）
    let scheduler = service.scheduler().unwrap();
    scheduler.set_paused(true);
    let inc_jobs_before: i64 = service
        .db
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM jobs WHERE kind='scan_incremental'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();

    let first_resp = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .header("Origin", format!("http://{host_header}"))
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(first_resp.status().as_u16(), 202);
    let first_text = first_resp.text().unwrap();
    assert_no_host_path(&first_text, &forbidden);
    let first_json: Value = serde_json::from_str(&first_text).unwrap();
    assert_eq!(first_json["state"], "queued");
    assert!(first_json.get("addedWorks").is_none());
    assert_eq!(first_json["deduped"], false);
    assert_eq!(first_json["rootsTotal"], 1);
    assert_eq!(first_json["rootsOnline"], 1);
    assert_eq!(first_json["rootsOffline"], 0);
    let job_id = first_json["jobIds"][0].as_i64().unwrap();

    let second_resp = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .header("Origin", format!("http://{host_header}"))
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(second_resp.status().as_u16(), 202);
    let second_json: Value = second_resp.json().unwrap();
    assert_eq!(second_json["deduped"], true);
    assert_eq!(second_json["jobIds"], json!([job_id]));

    let inc_jobs_after: i64 = service
        .db
        .read(|c| {
            Ok(c.query_row(
                "SELECT count(*) FROM jobs WHERE kind='scan_incremental'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(inc_jobs_after - inc_jobs_before, 1);

    // 4) 恢复调度器并轮询 GET /api/v1/library/refresh?jobs=... 至 done
    scheduler.set_paused(false);
    scheduler.wake();

    let mut final_status = Value::Null;
    wait_until(
        || {
            let res = client
                .get(format!("{base}/api/v1/library/refresh?jobs={job_id}"))
                .bearer_auth(&admin_token)
                .send()
                .unwrap();
            assert_eq!(res.status().as_u16(), 200);
            let text = res.text().unwrap();
            assert_no_host_path(&text, &forbidden);
            let parsed: Value = serde_json::from_str(&text).unwrap();
            if parsed["state"] == "done" {
                final_status = parsed;
                true
            } else {
                false
            }
        },
        "real incremental scan job to finish",
    );
    assert_eq!(final_status["completedJobs"], 1);
    assert_eq!(final_status["totalJobs"], 1);
    assert_eq!(final_status["failedJobs"], 0);
    assert_eq!(final_status["addedWorks"], 1);

    // 5) 刷新后能查到新作品，且页面列表可读
    let after_works: Value = client
        .get(format!("{base}/api/v1/library/works?ratingVersion=2"))
        .bearer_auth(&admin_token)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(after_works["total"], 2);
    let new_item = after_works["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| {
            w["title"]
                .as_str()
                .unwrap_or_default()
                .contains("downloaded")
        })
        .expect("new downloaded comic should be indexed");
    let new_edition_id = new_item["editionId"].as_i64().unwrap();
    let pages_res = client
        .get(format!(
            "{base}/api/v1/comic/editions/{new_edition_id}/pages"
        ))
        .bearer_auth(&admin_token)
        .send()
        .unwrap();
    assert_eq!(pages_res.status().as_u16(), 200);
    let pages_json: Value = pages_res.json().unwrap();
    assert_eq!(pages_json["pageCount"], 3);

    // 6) 再刷一次验证幂等、不重复入库
    let repeat_resp = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(repeat_resp.status().as_u16(), 202);
    let repeat_job_id = repeat_resp.json::<Value>().unwrap()["jobIds"][0]
        .as_i64()
        .unwrap();
    wait_until(
        || {
            let parsed: Value = client
                .get(format!(
                    "{base}/api/v1/library/refresh?jobs={repeat_job_id}"
                ))
                .bearer_auth(&admin_token)
                .send()
                .unwrap()
                .json()
                .unwrap();
            if parsed["state"] != "done" {
                return false;
            }
            assert_eq!(parsed["addedWorks"], 0);
            true
        },
        "second incremental scan to finish",
    );
    // 同根后续扫描出现问题，不能覆盖第一次的结果。重复 ID 也只能计一次。
    let poll = |jobs: &str| -> Value {
        client
            .get(format!("{base}/api/v1/library/refresh?jobs={jobs}"))
            .bearer_auth(&admin_token)
            .send()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .unwrap()
    };
    service
        .db
        .write(move |tx| {
            tx.execute(
                "UPDATE scan_runs SET status='partial' WHERE id=(
                SELECT json_extract(checkpoint,'$.scanId') FROM jobs WHERE id=?1)",
                [repeat_job_id],
            )?;
            Ok(())
        })
        .unwrap();
    let earlier = poll(&format!("{job_id},{job_id}"));
    assert_eq!(earlier["state"], "done");
    assert_eq!(earlier["totalJobs"], 1);
    assert_eq!(earlier["addedWorks"], 1);
    let partial = poll(&format!("{job_id},{repeat_job_id}"));
    assert_eq!(partial["state"], "partial_failure");
    assert!(partial.get("addedWorks").is_none());

    // 老任务没有最终断点，整批降级。
    service
        .db
        .write(move |tx| {
            tx.execute(
                "UPDATE jobs SET checkpoint=NULL WHERE id=?1",
                [repeat_job_id],
            )?;
            Ok(())
        })
        .unwrap();
    let legacy = poll(&format!("{job_id},{repeat_job_id}"));
    assert_eq!(legacy["state"], "done");
    assert!(legacy.get("addedWorks").is_none());

    let after_repeat: Value = client
        .get(format!("{base}/api/v1/library/works?ratingVersion=2"))
        .bearer_auth(&admin_token)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(after_repeat["total"], 2);

    // 7) 断言新旧全部源文件内容与修改时间（mtime）完全不变
    let after_files = snapshot_tree(&lib_root);
    assert_eq!(before_files, after_files);

    handle.shutdown();
    state.shutdown();
}

struct ToggleVolumeProbe {
    mount: PathBuf,
    serial_a: u32,
    serial_b: u32,
    online_a: AtomicBool,
    online_b: AtomicBool,
}

impl VolumeProbe for ToggleVolumeProbe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        let mut volumes = Vec::new();
        if self.online_a.load(Ordering::Acquire) {
            volumes.push(MountedVolume {
                mount: self.mount.clone(),
                serial: self.serial_a,
            });
        }
        if self.online_b.load(Ordering::Acquire) {
            volumes.push(MountedVolume {
                mount: self.mount.clone(),
                serial: self.serial_b,
            });
        }
        Ok(MountedVolumes {
            volumes,
            skipped: vec![],
        })
    }

    fn volume_of(&self, path: &Path) -> Result<VolumeInfo, PlatformError> {
        let serial = if path.to_string_lossy().contains("root-b") {
            self.serial_b
        } else {
            self.serial_a
        };
        Ok(VolumeInfo {
            mount: self.mount.clone(),
            serial,
            guid_path: None,
            label: Some("synthetic".into()),
            fs_name: Some("NTFS".into()),
            bus_type: BusType::Nvme,
            seek_penalty: Some(false),
        })
    }
}

#[cfg(windows)]
#[test]
fn remote_refresh_no_online_roots_partial_offline_failure_and_shutdown_guard() {
    let tmp = tempfile::tempdir().unwrap();
    let data_dir = tmp.path().join("data");
    let root_a = tmp.path().join("secret-root-a");
    let root_b = tmp.path().join("secret-root-b");
    write_synthetic_comic(&root_a.join("comic-a"), 1);
    write_synthetic_comic(&root_b.join("comic-b"), 1);

    let (mount, rel_a) =
        benzi_platform::split_volume_path(&root_a.canonicalize().unwrap()).unwrap();
    let (_, rel_b) = benzi_platform::split_volume_path(&root_b.canonicalize().unwrap()).unwrap();
    let serial_a = benzi_platform::volume_of(&root_a).unwrap().serial;
    let serial_b = serial_a.wrapping_add(1);
    let probe = Arc::new(ToggleVolumeProbe {
        mount,
        serial_a,
        serial_b,
        online_a: AtomicBool::new(false),
        online_b: AtomicBool::new(false),
    });

    let (ready_tx, ready_rx) = mpsc::channel();
    let state = crate::state::AppState::open_with_probe(
        app_info(&data_dir),
        move |event| {
            if let Event::Services(status) = event {
                let _ = ready_tx.send(status);
            }
        },
        probe.clone(),
    )
    .unwrap();
    state.start();
    assert_eq!(
        ready_rx.recv_timeout(TEST_TIMEOUT).unwrap().state,
        ServicesState::Ready
    );
    let service = state.service().unwrap();

    // 预先登记两个启用根目录（分属不同卷）
    service
        .db
        .write(move |tx| {
            let now = now_ms();
            let v1 = roots::upsert_volume(
                tx,
                &roots::VolumeInfo {
                    serial: serial_a,
                    guid_path: None,
                    label: None,
                    fs_name: None,
                    bus_type: roots::BusType::Nvme,
                    seek_penalty: Some(false),
                    last_mount: None,
                    last_seen_at: now,
                },
            )?;
            let v2 = roots::upsert_volume(
                tx,
                &roots::VolumeInfo {
                    serial: serial_b,
                    guid_path: None,
                    label: None,
                    fs_name: None,
                    bus_type: roots::BusType::Usb,
                    seek_penalty: Some(true),
                    last_mount: None,
                    last_seen_at: now,
                },
            )?;
            roots::insert(
                tx,
                &roots::NewRoot {
                    volume_id: v1,
                    rel_path: rel_a,
                    display_name: "A".into(),
                    enabled: true,
                    added_at: now,
                },
            )?;
            roots::insert(
                tx,
                &roots::NewRoot {
                    volume_id: v2,
                    rel_path: rel_b,
                    display_name: "B".into(),
                    enabled: true,
                    added_at: now,
                },
            )?;
            Ok(())
        })
        .unwrap();
    service.refresh_volume_status();

    let (mut handle, active, base, client) = start_test_http(&service);
    let (admin_token, _) = login_token(&client, &base, "123456");
    let forbidden = ["secret-root-a", "secret-root-b"];

    // 1) 无任何在线根 -> 409 no_online_roots 且零路径泄露
    let no_roots = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(no_roots.status().as_u16(), 409);
    let no_roots_text = no_roots.text().unwrap();
    assert_no_host_path(&no_roots_text, &forbidden);
    let no_roots_json: Value = serde_json::from_str(&no_roots_text).unwrap();
    assert_eq!(no_roots_json["error"]["code"], "no_online_roots");
    assert_eq!(
        no_roots_json["error"]["message"],
        "当前没有在线的资料库目录"
    );

    // 2) 部分在线（仅卷 A 在线，卷 B 离线）-> 202 入队 1 条，rootsOffline=1
    probe.online_a.store(true, Ordering::Release);
    service.refresh_volume_status();
    let partial_resp = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(partial_resp.status().as_u16(), 202);
    let partial_text = partial_resp.text().unwrap();
    assert_no_host_path(&partial_text, &forbidden);
    let partial_json: Value = serde_json::from_str(&partial_text).unwrap();
    assert_eq!(partial_json["rootsTotal"], 2);
    assert_eq!(partial_json["rootsOnline"], 1);
    assert_eq!(partial_json["rootsOffline"], 1);
    let ok_job_id = partial_json["jobIds"][0].as_i64().unwrap();

    wait_until(
        || {
            let parsed: Value = client
                .get(format!("{base}/api/v1/library/refresh?jobs={ok_job_id}"))
                .bearer_auth(&admin_token)
                .send()
                .unwrap()
                .json()
                .unwrap();
            parsed["state"] == "done" && parsed["rootsOffline"] == 1
        },
        "partial offline refresh job to finish",
    );

    // 3) 部分失败聚合、全失败聚合与非扫描任务拒查（404）
    let (failed_scan_id, gc_job_id) = service
        .db
        .write(|tx| {
            let now = now_ms();
            let failed_id: i64 = tx.query_row(
                "INSERT INTO jobs(kind,priority,state,resource,target_kind,target_id,max_attempts,last_error,created_at,updated_at,finished_at)
                 VALUES('scan_incremental',2,'failed','io:2','root',2,3,'io',?1,?1,?1) RETURNING id",
                [now],
                |r| r.get(0),
            )?;
            let gc_id = repo_jobs::enqueue(tx, &crate::jobs::gc_job(), now)?.0;
            Ok((failed_id, gc_id))
        })
        .unwrap();

    let partial_fail_res = client
        .get(format!(
            "{base}/api/v1/library/refresh?jobs={ok_job_id},{failed_scan_id}"
        ))
        .bearer_auth(&admin_token)
        .send()
        .unwrap();
    assert_eq!(partial_fail_res.status().as_u16(), 200);
    let pf_text = partial_fail_res.text().unwrap();
    assert_no_host_path(&pf_text, &forbidden);
    let pf_json: Value = serde_json::from_str(&pf_text).unwrap();
    assert_eq!(pf_json["state"], "partial_failure");
    assert!(pf_json.get("addedWorks").is_none());
    assert_eq!(pf_json["completedJobs"], 2);
    assert_eq!(pf_json["totalJobs"], 2);
    assert_eq!(pf_json["failedJobs"], 1);

    let all_fail: Value = client
        .get(format!(
            "{base}/api/v1/library/refresh?jobs={failed_scan_id}"
        ))
        .bearer_auth(&admin_token)
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(all_fail["state"], "failed");
    assert_eq!(all_fail["failedJobs"], 1);

    let non_scan = client
        .get(format!("{base}/api/v1/library/refresh?jobs={gc_job_id}"))
        .bearer_auth(&admin_token)
        .send()
        .unwrap();
    assert_eq!(non_scan.status().as_u16(), 404);

    // 4) 停服保护：active=false 时即使持有 Service::remote 锁也能立刻返 503，不死锁
    active.store(false, Ordering::Release);
    let _remote_guard = service.remote.manager.lock().unwrap();
    let shutting_down = client
        .post(format!("{base}/api/v1/library/refresh"))
        .bearer_auth(&admin_token)
        .json(&json!({}))
        .send()
        .unwrap();
    assert_eq!(shutting_down.status().as_u16(), 503);
    drop(_remote_guard);

    handle.shutdown();
    state.shutdown();
}
