use crate::incremental::copy_book;
use crate::walk::{is_image, Directory};
use anyhow::{Context, Result};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

type Reception = (Instant, notify::Result<Event>);

#[derive(Serialize)]
pub struct Run {
    pub template_pages: usize,
    pub first_event_minus_copy_completion_ms: Option<f64>,
    pub burst_books: usize,
    pub burst_observed: usize,
    pub burst_missing: usize,
    pub watcher_errors: usize,
    pub observation_limit_ms: u64,
}

/// 测量整本复制与监控通知的时间差，以及连续创建的事件覆盖率。
pub fn measure(dirs: &[Directory], root: &Path) -> Result<Run> {
    let template = dirs
        .iter()
        .filter(|dir| {
            !dir.entries.is_empty()
                && dir
                    .entries
                    .iter()
                    .all(|entry| !entry.directory && is_image(&entry.name))
        })
        .min_by_key(|dir| (dir.entries.len(), &dir.path))
        .context("找不到可复制的合成图片目录")?;
    std::fs::create_dir(root)?;
    let (send, receive) = mpsc::channel();
    let mut watcher: RecommendedWatcher = notify::recommended_watcher(move |event| {
        let _ = send.send((Instant::now(), event));
    })?;
    watcher.watch(root, RecursiveMode::NonRecursive)?;
    let single = OsString::from("監視－単体");
    copy_book(template, &root.join(&single))?;
    let completed = Instant::now();
    let mut errors = 0;
    let first = collect(
        &receive,
        root,
        &HashSet::from([single.clone()]),
        &mut errors,
    )?;
    let latency = first.get(&single).map(|event| {
        if *event >= completed {
            crate::ms(*event - completed)
        } else {
            -crate::ms(completed - *event)
        }
    });

    let mut expected = HashSet::new();
    for index in 0..100 {
        let book = OsString::from(format!("監視－連続－{index:03}"));
        copy_book(template, &root.join(&book))?;
        expected.insert(book);
    }
    let seen = collect(&receive, root, &expected, &mut errors)?;
    drop(watcher);
    Ok(Run {
        template_pages: template.entries.len(),
        first_event_minus_copy_completion_ms: latency,
        burst_books: expected.len(),
        burst_observed: seen.len(),
        burst_missing: expected.len() - seen.len(),
        watcher_errors: errors,
        observation_limit_ms: 5000,
    })
}

fn collect(
    receive: &Receiver<Reception>,
    root: &Path,
    expected: &HashSet<OsString>,
    errors: &mut usize,
) -> Result<HashMap<OsString, Instant>> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = HashMap::new();
    while seen.len() < expected.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receive.recv_timeout(remaining) {
            Ok((_, Err(_))) => *errors += 1,
            Ok((time, Ok(event))) => {
                if matches!(
                    event.kind,
                    EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
                ) {
                    for path in event.paths {
                        if path.parent() == Some(root) {
                            if let Some(name) =
                                path.file_name().filter(|name| expected.contains(*name))
                            {
                                seen.entry(name.to_owned()).or_insert(time);
                            }
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => anyhow::bail!("监控事件接收通道提前关闭"),
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    Ok(seen)
}
