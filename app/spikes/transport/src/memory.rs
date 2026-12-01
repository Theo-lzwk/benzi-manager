use anyhow::{ensure, Result};
use std::{path::Path, sync::mpsc, thread, time::Duration};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

pub(crate) struct Monitor {
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<u64>,
}

impl Monitor {
    pub(crate) fn start(profile: &Path) -> Result<Self> {
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::Always)
                .with_memory(),
        );
        let key = profile.file_name().unwrap();
        // 每个窗口有唯一的 profile 名；其浏览器进程及渲染子进程与其他窗口隔离。
        let browsers: Vec<Pid> = system
            .processes()
            .iter()
            .filter(|(_, p)| {
                p.parent() == Some(Pid::from_u32(std::process::id()))
                    && p.cmd().iter().any(|arg| {
                        let arg = arg.to_string_lossy();
                        arg.strip_prefix("--user-data-dir=").is_some_and(|dir| {
                            Path::new(dir.trim_matches('"'))
                                .ancestors()
                                .take(2)
                                .any(|p| p.file_name() == Some(key))
                        })
                    })
            })
            .map(|(&pid, _)| pid)
            .collect();
        let renderers: Vec<Pid> = system
            .processes()
            .iter()
            .filter(|(_, p)| {
                p.parent().is_some_and(|pid| browsers.contains(&pid))
                    && p.cmd().iter().any(|arg| arg == "--type=renderer")
            })
            .map(|(&pid, _)| pid)
            .collect();
        ensure!(
            !renderers.is_empty(),
            "未找到当前 WebView2 配置目录的渲染进程"
        );
        let (stop, rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            let mut peak = 0;
            loop {
                system.refresh_processes_specifics(
                    ProcessesToUpdate::Some(&renderers),
                    true,
                    ProcessRefreshKind::nothing().with_memory(),
                );
                let bytes = renderers
                    .iter()
                    .filter_map(|pid| system.process(*pid))
                    .map(|p| p.memory())
                    .sum();
                peak = peak.max(bytes);
                if rx.recv_timeout(Duration::from_millis(20))
                    != Err(mpsc::RecvTimeoutError::Timeout)
                {
                    break;
                }
            }
            peak
        });
        Ok(Self { stop, thread })
    }

    pub(crate) fn finish(self) -> Result<u64> {
        let _ = self.stop.send(());
        let peak = self
            .thread
            .join()
            .map_err(|_| anyhow::anyhow!("内存采样线程异常"))?;
        ensure!(peak > 0, "无法读取渲染进程工作集");
        Ok(peak)
    }
}
