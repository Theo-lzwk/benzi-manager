#![forbid(unsafe_code)]

mod dataset;
mod memory;
mod options;
mod report;
mod transport;

use anyhow::{ensure, Context, Result};
use dataset::{prepare, scan};
use memory::Monitor;
use options::Options;
use report::{Arm, Measurements, Run};
use serde_json::{json, Value};
use std::{
    env, fs,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use transport::Service;

struct Bench {
    service: Arc<Service>,
    port: u16,
    options: Options,
    library: PathBuf,
    output: PathBuf,
    profiles: PathBuf,
    stamp: String,
    arms: Vec<Arm>,
    runs: Mutex<Vec<Run>>,
    monitor: Mutex<Option<Monitor>>,
    heartbeat: Mutex<Instant>,
}

// 每一层先解析已存在的目录（包括联接点），只在确认过的父目录下创建下一层。
fn writable_dir(path: &Path, library: &Path) -> Result<PathBuf> {
    if let Ok(resolved) = path.canonicalize() {
        ensure!(
            resolved.is_dir() && !resolved.starts_with(library),
            "数据目录落入只读资料库或不是目录"
        );
        return Ok(resolved);
    }
    let parent = writable_dir(path.parent().context("找不到数据目录的父目录")?, library)?;
    let child = parent.join(path.file_name().context("数据目录名称无效")?);
    fs::create_dir(&child)?;
    Ok(child.canonicalize()?)
}

fn profile(bench: &Bench, index: usize) -> PathBuf {
    bench.profiles.join(format!("{}-{index}", bench.stamp))
}

fn open_arm(app: &AppHandle, index: usize) -> Result<()> {
    let bench = app.state::<Bench>();
    let dir = profile(&bench, index);
    fs::create_dir(&dir)?;
    // 全新的 WebView2 用户目录使本轮从空磁盘缓存和空内存缓存开始。
    WebviewWindowBuilder::new(
        app,
        format!("arm-{index}"),
        WebviewUrl::App("index.html".into()),
    )
    .on_page_load(|_, payload| println!("验证页面导航 {:?}", payload.event()))
    .title("图片传输性能验证")
    .inner_size(1000., 750.)
    .data_directory(dunce::simplified(&dir).to_owned())
    .build()?;
    Ok(())
}

fn index(window: &WebviewWindow) -> usize {
    window
        .label()
        .strip_prefix("arm-")
        .unwrap()
        .parse()
        .unwrap()
}

#[tauri::command]
fn settings(window: WebviewWindow, bench: State<'_, Bench>) -> Value {
    let i = index(&window);
    println!("WebView2 已进入场景 {}", i + 1);
    let s = &bench.service;
    json!({ "arm": bench.arms[i], "index": i, "arms": bench.arms.len(),
        "offset": i * s.data.samples.len(), "port": bench.port, "token": s.token,
        "options": bench.options, "pages": &s.data.pages[..bench.options.turns],
        "large": s.data.large, "covers": s.data.covers })
}

#[tauri::command]
fn start_memory(window: WebviewWindow, bench: State<'_, Bench>) -> Result<(), String> {
    let monitor = Monitor::start(&profile(&bench, index(&window))).map_err(|e| e.to_string())?;
    *bench.monitor.lock().unwrap() = Some(monitor);
    Ok(())
}

#[tauri::command]
async fn drain_reads(window: WebviewWindow, bench: State<'_, Bench>) -> Result<(), String> {
    let log = bench.service.reads[index(&window)]
        .as_ref()
        .ok_or("场景缺少读取计数器")?;
    let begin = Instant::now();
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        if log.lock().unwrap().drained() {
            return Ok(());
        }
        if begin.elapsed() > Duration::from_secs(120) {
            return Err("取消后读取仍未静止".into());
        }
    }
}

#[tauri::command]
async fn complete_arm(
    app: AppHandle,
    window: WebviewWindow,
    bench: State<'_, Bench>,
    mut raw: Measurements,
) -> Result<Option<String>, String> {
    let work = || -> Result<Option<String>> {
        let i = index(&window);
        let arm = bench.arms[i];
        if arm.scenario == "S4" {
            raw.renderer_peak_bytes = Some(
                bench
                    .monitor
                    .lock()
                    .unwrap()
                    .take()
                    .context("内存采样未启动")?
                    .finish()?,
            );
        }
        raw.validate(arm, &bench.service, &bench.options)?;
        {
            let mut runs = bench.runs.lock().unwrap();
            ensure!(runs.len() == i, "结果轮序错误");
            runs.push(Run {
                arm,
                raw,
                metrics: Default::default(),
            });
        }
        println!(
            "完成 {}/{}  第 {} 轮 {} {}",
            i + 1,
            bench.arms.len(),
            arm.round,
            arm.scenario,
            arm.transport
        );
        *bench.heartbeat.lock().unwrap() = Instant::now();
        if i + 1 < bench.arms.len() {
            open_arm(&app, i + 1)?;
            window.destroy()?;
            Ok(None)
        } else {
            let after = scan(&bench.library, |_| {})?;
            Ok(Some(report::save(
                &bench.output,
                &bench.stamp,
                &bench.options,
                &bench.service,
                after,
                &mut bench.runs.lock().unwrap(),
                None,
            )?))
        }
    };
    work().map_err(|e| e.to_string())
}

#[tauri::command]
fn finish(app: AppHandle, success: bool) {
    app.exit(if success { 0 } else { 1 });
}

fn save_failure(bench: &Bench, reason: &str) {
    let saved = scan(&bench.library, |_| {}).and_then(|after| {
        report::save(
            &bench.output,
            &bench.stamp,
            &bench.options,
            &bench.service,
            after,
            &mut bench.runs.lock().unwrap(),
            Some(reason),
        )
    });
    if saved.is_err() {
        eprintln!("未能保存中断记录");
    }
}

fn main() -> Result<()> {
    let options = Options::parse()?;
    let library = PathBuf::from(env::var_os("BENZI_LIBRARY").context("缺少 BENZI_LIBRARY")?)
        .canonicalize()
        .context("资料库不可访问")?;
    let data = PathBuf::from(env::var_os("BENZI_DATA_DIR").context("缺少 BENZI_DATA_DIR")?);
    ensure!(
        env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none(),
        "请移除覆盖 WebView2 用户目录的环境变量"
    );
    let output = writable_dir(&std::path::absolute(data)?.join("bench/T-P0-003"), &library)?;
    let profiles = writable_dir(&output.join("webview2"), &library)?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_micros()
        .to_string();
    let thumbs = writable_dir(&output.join("thumbs"), &library)?.join(&stamp);
    fs::create_dir(&thumbs)?;
    println!("正在读取资料库快照并准备分层样本");
    let dataset = prepare(&library, &thumbs, &options)?;
    println!(
        "样本准备完毕：{} 张页面、{} 张封面",
        dataset.pages.len(),
        dataset.covers.len()
    );
    let arms = report::schedule(options.rounds);
    let service = Arc::new(Service {
        data: dataset,
        token: format!("{:032x}", rand::random::<u128>()),
        reads: arms
            .iter()
            .map(|arm| (arm.scenario == "S5").then(Mutex::default))
            .collect(),
    });
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    let http = transport::router(service.clone());
    let protocol = service.clone();
    let auto = options.auto;
    let timeout = Duration::from_secs(if options.quick { 120 } else { 900 });
    let state = Bench {
        service,
        port,
        options,
        library,
        output,
        profiles,
        stamp,
        arms,
        runs: Mutex::default(),
        monitor: Mutex::default(),
        heartbeat: Mutex::new(Instant::now()),
    };
    tauri::Builder::default()
        .manage(state)
        .register_asynchronous_uri_scheme_protocol("benzi", move |_context, req, responder| {
            let service = protocol.clone();
            tauri::async_runtime::spawn(async move {
                responder.respond(service.serve(req.method(), req.uri(), false).await);
            });
        })
        .invoke_handler(tauri::generate_handler![
            settings,
            start_memory,
            drain_reads,
            complete_arm,
            finish,
            failed
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                if axum::serve(listener, http).await.is_err() {
                    handle.exit(1);
                }
            });
            if auto {
                let handle = app.handle().clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(Duration::from_secs(5));
                    if handle.state::<Bench>().heartbeat.lock().unwrap().elapsed() > timeout {
                        eprintln!("WebView2 场景超时");
                        save_failure(&handle.state::<Bench>(), "WebView2 场景超时");
                        std::process::exit(1);
                    }
                });
            }
            open_arm(app.handle(), 0)?;
            Ok(())
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

#[tauri::command]
fn failed(app: AppHandle, window: WebviewWindow, phase: u32) {
    let bench = app.state::<Bench>();
    let arm = bench.arms[index(&window)];
    eprintln!(
        "试验失败：第 {} 轮 {} {}，步骤 {}",
        arm.round, arm.scenario, arm.transport, phase
    );
    save_failure(
        &bench,
        &format!(
            "第 {} 轮 {} {} 步骤 {} 失败",
            arm.round, arm.scenario, arm.transport, phase
        ),
    );
    if bench.options.auto {
        app.exit(1);
    }
}
