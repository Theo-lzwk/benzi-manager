//! 按卷序列号解析已入库的根目录，并为任务调度器提供卷状态。
//!
//! 回调只应做入队等短操作。停止或释放会丢弃待投递事件，已经开始的回调可以完成。

use crate::{
    db::{
        repo::{
            roots::{self, BusType, VolumeInfo},
            settings, RootId, VolumeId,
        },
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    jobs::{default_io_limit, VolumeState},
    watch::callback::CallbackState,
};
use benzi_platform::{volume_path, MountedVolumes, PlatformError};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex, RwLock},
    thread,
    time::Duration,
};
use thiserror::Error;

/// 卷状态的默认轮询间隔。
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(3);

/// 可注入的卷查询。挂载列表查询无需打开卷设备。
pub trait VolumeProbe: Send + Sync {
    /// 返回当前挂载点和序列号。
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError>;
    /// 查询某个新挂载点的完整卷信息。
    fn volume_of(&self, path: &Path) -> Result<benzi_platform::VolumeInfo, PlatformError>;
}

/// 使用系统平台层的卷查询。
pub struct PlatformVolumeProbe;

impl VolumeProbe for PlatformVolumeProbe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        benzi_platform::mounted_volumes()
    }

    fn volume_of(&self, path: &Path) -> Result<benzi_platform::VolumeInfo, PlatformError> {
        benzi_platform::volume_of(path)
    }
}

/// 根目录可达性或绝对路径发生变化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootChange {
    pub root_id: RootId,
    /// 当前可列出的目录，离线或已删除时为空。
    pub path: Option<PathBuf>,
}

/// 卷挂载点或所属根目录的可达性发生变化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeEvent {
    pub volume_id: VolumeId,
    pub serial: u32,
    /// 当前挂载点。为空表示卷离线。
    pub mount: Option<PathBuf>,
    pub roots: Vec<RootChange>,
}

/// 初始化或刷新卷状态失败。
#[derive(Debug, Error)]
pub enum VolumeMonitorError {
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error("无法启动卷轮询线程")]
    Thread(#[from] std::io::Error),
    #[error("卷轮询间隔必须大于零")]
    InvalidInterval,
}

impl VolumeMonitorError {
    /// 返回可记录的稳定错误码，不包含设备或路径。
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(error) => error.code().as_str(),
            Self::Platform(error) => error.code(),
            Self::Thread(_) => ErrorCode::Internal.as_str(),
            Self::InvalidInterval => ErrorCode::InvalidArgument.as_str(),
        }
    }
}

#[derive(Clone, Default)]
struct Snapshot {
    volumes: BTreeMap<VolumeId, Observation>,
    roots: BTreeMap<RootId, (VolumeId, Option<PathBuf>)>,
    scan_threads: Option<usize>,
}

#[derive(Clone)]
struct Observation {
    mount: Option<PathBuf>,
    generation: u64,
    last_seen: i64,
    seek_penalty: Option<bool>,
}

struct Monitor {
    db: Arc<LibraryDb>,
    platform: Arc<dyn VolumeProbe>,
    changes: mpsc::Sender<Delivery>,
    poll_lock: Mutex<()>,
    snapshot: RwLock<Snapshot>,
}

enum Delivery {
    Changed(VolumeEvent),
    Stop,
}

/// 定期刷新卷和根目录状态。释放时通知轮询线程退出。
pub struct VolumeMonitor {
    monitor: Arc<Monitor>,
    stop: Mutex<Option<mpsc::Sender<()>>>,
    callbacks: Arc<CallbackState>,
}

impl VolumeMonitor {
    /// 立即轮询一次并启动后台轮询。回调在独立线程上按轮询完成的顺序运行。
    pub fn start(
        db: Arc<LibraryDb>,
        platform: Arc<dyn VolumeProbe>,
        interval: Duration,
        on_change: Box<dyn Fn(VolumeEvent) + Send + Sync>,
    ) -> Result<Self, VolumeMonitorError> {
        if interval.is_zero() {
            return Err(VolumeMonitorError::InvalidInterval);
        }
        let (changes, changed) = mpsc::channel();
        let monitor = Arc::new(Monitor {
            db,
            platform,
            changes,
            poll_lock: Mutex::new(()),
            snapshot: RwLock::default(),
        });
        monitor.check_now()?;
        let (stop, rx) = mpsc::channel();
        let worker = Arc::clone(&monitor);
        thread::Builder::new()
            .name("benzi-volumes".into())
            .spawn(move || {
                while rx.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
                    if let Err(error) = worker.check_now() {
                        log::warn!("卷状态刷新失败 code={}", error.code());
                    }
                }
            })?;
        let callbacks = Arc::new(CallbackState::default());
        let event_callbacks = Arc::clone(&callbacks);
        thread::Builder::new()
            .name("benzi-volume-events".into())
            .spawn(move || {
                for delivery in changed {
                    let Delivery::Changed(event) = delivery else {
                        break;
                    };
                    if event_callbacks.is_stopped() {
                        break;
                    }
                    event_callbacks.run(|| on_change(event));
                }
            })?;
        Ok(Self {
            monitor,
            stop: Mutex::new(Some(stop)),
            callbacks,
        })
    }

    /// 返回最近一次轮询确认在线的根目录。扫描或打开前先调用 `check_now`。
    pub fn resolve_root_path(&self, root_id: RootId) -> Option<PathBuf> {
        self.monitor
            .snapshot
            .read()
            .ok()?
            .roots
            .get(&root_id)?
            .1
            .clone()
    }

    /// 由同一份快照区分根目录在线、卷离线和根目录不可用。
    pub fn root_availability(&self, root: RootId, volume: VolumeId) -> Result<PathBuf, ErrorCode> {
        let snapshot = self
            .monitor
            .snapshot
            .read()
            .map_err(|_| ErrorCode::Internal)?;
        if !snapshot
            .volumes
            .get(&volume)
            .is_some_and(|entry| entry.mount.is_some())
        {
            return Err(ErrorCode::LibraryOffline);
        }
        snapshot
            .roots
            .get(&root)
            .and_then(|(_, path)| path.clone())
            .ok_or(ErrorCode::RootMissing)
    }

    /// 返回最近一次轮询确认在线的卷挂载点。
    pub fn mount(&self, id: VolumeId) -> Option<PathBuf> {
        self.monitor
            .snapshot
            .read()
            .ok()?
            .volumes
            .get(&id)?
            .mount
            .clone()
    }

    /// 立即刷新卷和根目录状态，成功后可读取更新后的路径。
    pub fn check_now(&self) -> Result<(), VolumeMonitorError> {
        self.monitor.check_now()
    }

    /// 停止后台轮询和新回调。仍可用 `check_now` 手动刷新快照。
    pub fn stop(&mut self) {
        self.stop_shared();
    }

    /// 通过共享句柄停止轮询和回调。
    pub fn stop_shared(&self) {
        let stop = self.stop.lock().ok().and_then(|mut stop| stop.take());
        if let Some(stop) = stop {
            self.callbacks.stop();
            let _ = stop.send(());
            let _ = self.monitor.changes.send(Delivery::Stop);
        }
    }
}

impl Drop for VolumeMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

impl VolumeState for VolumeMonitor {
    fn is_online(&self, volume_id: VolumeId) -> bool {
        self.monitor.snapshot.read().is_ok_and(|state| {
            state
                .volumes
                .get(&volume_id)
                .is_some_and(|v| v.mount.is_some())
        })
    }

    fn generation(&self, volume_id: VolumeId) -> u64 {
        self.monitor.snapshot.read().map_or(0, |state| {
            state.volumes.get(&volume_id).map_or(0, |v| v.generation)
        })
    }

    fn io_limit(&self, volume_id: VolumeId) -> usize {
        self.monitor.snapshot.read().map_or(0, |state| {
            state.scan_threads.unwrap_or_else(|| {
                default_io_limit(state.volumes.get(&volume_id).and_then(|v| v.seek_penalty))
            })
        })
    }
}

impl Monitor {
    fn check_now(&self) -> Result<(), VolumeMonitorError> {
        let _poll = self.poll_lock.lock().map_err(|_| DbError::Closed)?;
        for event in self.refresh()? {
            let _ = self.changes.send(Delivery::Changed(event));
        }
        Ok(())
    }

    fn refresh(&self) -> Result<Vec<VolumeEvent>, VolumeMonitorError> {
        let (volumes, locations, threads) = self.db.read(|conn| {
            let view = conn.unchecked_transaction()?;
            let volumes = roots::list_volumes(&view)?;
            let locations = roots::list_locations(&view)?;
            let threads = settings::get(&view)?.scan_threads;
            view.commit()?;
            Ok((volumes, locations, threads))
        })?;
        let mounted = self.platform.mounted_volumes()?;
        let mounts: BTreeMap<_, _> = mounted
            .volumes
            .into_iter()
            .map(|v| (v.serial, v.mount))
            .collect();
        let previous = self.snapshot.read().map_err(|_| DbError::Closed)?.clone();
        let seen_at = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
        let mut next = Snapshot {
            scan_threads: threads.map(|count| count as usize),
            ..Snapshot::default()
        };
        let mut updates = Vec::new();
        for volume in &volumes {
            let id = volume.id;
            let info = &volume.info;
            let old = previous.volumes.get(&id);
            let old_mount = old.and_then(|v| v.mount.as_ref());
            let mut mount = mounts.get(&info.serial);
            let details = if let Some(path) = mount.filter(|p| Some(*p) != old_mount) {
                match self.platform.volume_of(path) {
                    Ok(details) if details.serial == info.serial => {
                        Some(volume_details(details, seen_at))
                    }
                    Ok(_) => {
                        // 轻量轮询和属性查询之间可能换盘。
                        mount = None;
                        None
                    }
                    Err(error) => {
                        log::debug!("卷属性查询失败 volume={} code={}", id.0, error.code());
                        None
                    }
                }
            } else {
                None
            };
            let last_seen = if mount.is_some() {
                seen_at
            } else {
                old.map_or(info.last_seen_at, |v| v.last_seen)
            };
            let seek_penalty = details
                .as_ref()
                .map_or(info.seek_penalty, |d| d.seek_penalty);
            if old_mount != mount {
                updates.push((id, mount.cloned(), last_seen, details));
            }
            next.volumes.insert(
                id,
                Observation {
                    mount: mount.cloned(),
                    generation: old.map_or(0, |v| v.generation)
                        + u64::from(old_mount.is_some() != mount.is_some()),
                    last_seen,
                    seek_penalty,
                },
            );
        }
        for (root_id, volume_id, rel_path) in locations {
            let path = next
                .volumes
                .get(&volume_id)
                .and_then(|v| v.mount.as_ref())
                .and_then(|mount| volume_path(mount, &rel_path).ok())
                .filter(|path| {
                    fs::read_dir(path)
                        .and_then(|mut iter| iter.next().transpose())
                        .is_ok()
                });
            next.roots.insert(root_id, (volume_id, path));
        }
        if !updates.is_empty() {
            self.db.write(move |tx| {
                for (id, path, seen, details) in updates {
                    roots::record_mount(
                        tx,
                        id,
                        path.as_deref().and_then(Path::to_str),
                        seen,
                        details.as_ref(),
                    )?;
                }
                Ok(())
            })?;
        }
        let mut changed_roots = BTreeMap::<VolumeId, Vec<RootChange>>::new();
        for (&root_id, (volume, path)) in &next.roots {
            if path.as_ref() != previous.roots.get(&root_id).and_then(|(_, p)| p.as_ref()) {
                changed_roots.entry(*volume).or_default().push(RootChange {
                    root_id,
                    path: path.clone(),
                });
            }
        }
        for (&root_id, (volume, path)) in &previous.roots {
            if path.is_some() && !next.roots.contains_key(&root_id) {
                changed_roots.entry(*volume).or_default().push(RootChange {
                    root_id,
                    path: None,
                });
            }
        }
        let events = volumes
            .into_iter()
            .filter_map(|volume| {
                let id = volume.id;
                let mount = next.volumes.get(&id)?.mount.clone();
                let roots = changed_roots.remove(&id).unwrap_or_default();
                let old_mount = previous.volumes.get(&id).and_then(|v| v.mount.as_ref());
                let changed = mount.as_ref() != old_mount;
                if changed {
                    let transition = match (old_mount.is_some(), mount.is_some()) {
                        (true, true) => "盘符变化",
                        (_, true) => "上线",
                        (_, false) => "离线",
                    };
                    log::info!(
                        "卷{transition} volume={} serial={:08x}",
                        id.0,
                        volume.info.serial
                    );
                }
                (changed || !roots.is_empty()).then_some(VolumeEvent {
                    volume_id: id,
                    serial: volume.info.serial,
                    mount,
                    roots,
                })
            })
            .collect();
        *self.snapshot.write().map_err(|_| DbError::Closed)? = next;
        Ok(events)
    }
}

fn volume_details(info: benzi_platform::VolumeInfo, seen_at: i64) -> VolumeInfo {
    let bus_type = match info.bus_type {
        benzi_platform::BusType::Usb => BusType::Usb,
        benzi_platform::BusType::Sata => BusType::Sata,
        benzi_platform::BusType::Nvme => BusType::Nvme,
        benzi_platform::BusType::Sas => BusType::Sas,
        benzi_platform::BusType::Scsi => BusType::Scsi,
        benzi_platform::BusType::Virtual => BusType::Virtual,
        benzi_platform::BusType::Unknown => BusType::Unknown,
    };
    VolumeInfo {
        serial: info.serial,
        guid_path: info.guid_path,
        label: info.label,
        fs_name: info.fs_name,
        bus_type,
        seek_penalty: info.seek_penalty,
        last_mount: info.mount.into_os_string().into_string().ok(),
        last_seen_at: seen_at,
    }
}
