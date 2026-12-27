//! 备份与恢复只在数据目录锁及根目录登记保护下发布。
use crate::{
    error::{database, error, io, with_cause},
    paths::{self, RegisteredRoot},
    state::{now_ms, Service},
};
use benzi_core::{
    db::{
        backup,
        repo::{jobs, roots},
        LibraryDb,
    },
    error::ErrorCode,
    jobs::JobKind,
    volumes::VolumeProbe,
};
use benzi_ipc::{
    BackupFile, BackupPath, BackupPreview, BackupSettings, BackupStartup, IpcError,
    RestoreBackupArgs, UiPreferences,
};
use rusqlite::{params, OptionalExtension};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tempfile::{NamedTempFile, TempDir};

const PENDING: &str = "pending-restore.bzbak";
const PREFS: &str = "ui-prefs.json";
const CONFIG: &str = "backup.config";
const LAST: &str = "backup.last";
type Result<T> = std::result::Result<T, IpcError>;

#[derive(Default)]
pub(crate) struct Backups {
    active: Mutex<()>,
    preview: Mutex<Option<(String, NamedTempFile)>>,
    prefs: Mutex<Option<UiPreferences>>,
    pub(crate) failed: AtomicBool,
}

fn invalid() -> IpcError {
    error(ErrorCode::InvalidArgument)
}
fn busy() -> IpcError {
    error(ErrorCode::Busy)
}
fn json<T: serde::Serialize>(value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| invalid())
}
fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    paths::check_file_destination(path)?;
    serde_json::from_slice(&fs::read(path).map_err(io)?).map_err(|_| invalid())
}
fn validate_prefs(value: &UiPreferences) -> Result<()> {
    if value
        .entries
        .iter()
        .any(|(k, _)| !k.starts_with("benzi.ui."))
    {
        return Err(invalid());
    }
    Ok(())
}

fn destination(dir: &Path, roots: impl Iterator<Item = PathBuf>) -> Result<PathBuf> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(invalid());
    }
    let resolved = paths::resolve(dir).map_err(io)?;
    for root in roots {
        if paths::within(dir, &root)
            || paths::within(&resolved, &root)
            || match paths::resolve(&root) {
                Ok(path) => paths::within(&resolved, &path),
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(21) =>
                {
                    false
                }
                Err(e) => return Err(io(e)),
            }
        {
            return Err(
                error(ErrorCode::PathNotAllowed).with_detail("备份位置不能在资料库根目录内")
            );
        }
    }
    if resolved.try_exists().map_err(io)? && !resolved.is_dir() {
        return Err(invalid());
    }
    Ok(resolved)
}

impl Service {
    fn get_backup_value(&self, key: &str) -> Result<Option<String>> {
        self.db
            .read(|c| {
                Ok(
                    c.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                        r.get(0)
                    })
                    .optional()?,
                )
            })
            .map_err(database)
    }
    fn set_backup_value(&self, key: &'static str, value: String) -> Result<()> {
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
                    params![key, value, now_ms()],
                )?;
                Ok(())
            })
            .map_err(database)
    }
    fn default_directory(&self) -> String {
        paths::display_path(&self.data_dir.join("backups").join("manual"))
    }
    pub(crate) fn backup_settings(&self) -> Result<BackupSettings> {
        let mut settings = match self.get_backup_value(CONFIG)? {
            Some(s) => serde_json::from_str(&s).map_err(|_| invalid())?,
            None => BackupSettings {
                directory: String::new(),
                thumbnails: false,
                interval_days: 0,
                keep: 7,
            },
        };
        if settings.directory.is_empty() {
            settings.directory = self.default_directory();
        }
        Ok(settings)
    }
    fn checked_directory(
        &self,
        gate: &paths::RootsManifest,
        s: &BackupSettings,
    ) -> Result<PathBuf> {
        if !matches!(s.interval_days, 0 | 1 | 7) || s.keep == 0 {
            return Err(invalid());
        }
        let roots = gate.copy_roots(&self.db, self.probe.as_ref())?;
        destination(
            Path::new(&s.directory),
            roots.into_iter().chain(self.library_dir.clone()),
        )
    }
    pub(crate) fn backup_configure(&self, mut s: BackupSettings) -> Result<BackupSettings> {
        let gate = self.roots_gate.lock().map_err(|_| busy())?;
        s.directory = paths::display_path(&self.checked_directory(&gate, &s)?);
        // 默认位置随数据目录移动，不把源设备的绝对路径带进恢复后的设置。
        let mut stored = s.clone();
        if stored.directory == self.default_directory() {
            stored.directory.clear();
        }
        self.set_backup_value(
            CONFIG,
            serde_json::to_string(&stored).map_err(|_| invalid())?,
        )?;
        Ok(s)
    }
    pub(crate) fn backup_startup(&self) -> Result<BackupStartup> {
        let path = self.data_dir.join(PREFS);
        let failed = self.backups.failed.load(Ordering::Acquire);
        let preferences = if !failed && path.try_exists().map_err(io)? {
            Some(read_json(&path)?)
        } else {
            None
        };
        Ok(BackupStartup {
            preferences,
            failed,
        })
    }
    pub(crate) fn backup_preferences(&self, prefs: UiPreferences) -> Result<()> {
        validate_prefs(&prefs)?;
        let mut saved = self.backups.prefs.lock().map_err(|_| busy())?;
        let first = saved.is_none();
        if first && !self.backups.failed.load(Ordering::Acquire) {
            let path = self.data_dir.join(PREFS);
            if path.try_exists().map_err(io)? {
                if read_json::<UiPreferences>(&path)? != prefs {
                    return Err(invalid());
                }
                fs::remove_file(path).map_err(io)?;
            }
        }
        *saved = Some(prefs);
        drop(saved);
        if first {
            self.schedule_backup()?;
        }
        Ok(())
    }
    fn due(&self) -> Result<bool> {
        let days = self.backup_settings()?.interval_days;
        if days == 0 {
            return Ok(false);
        }
        let last = self
            .get_backup_value(LAST)?
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        Ok(now_ms().saturating_sub(last) >= i64::from(days) * 86_400_000)
    }
    pub(crate) fn schedule_backup(&self) -> Result<()> {
        if self.backups.prefs.lock().map_err(|_| busy())?.is_none() || !self.due()? {
            return Ok(());
        }
        self.db
            .write(|tx| {
                let spec = benzi_core::jobs::JobSpec {
                    kind: JobKind::Backup,
                    dedupe_key: Some("backup:auto".into()),
                    ..crate::jobs::gc_job()
                };
                jobs::enqueue(tx, &spec, now_ms())?;
                Ok(())
            })
            .map_err(database)?;
        self.wake();
        Ok(())
    }
    pub(crate) fn auto_backup(&self) -> Result<()> {
        let _active = self.backups.active.lock().map_err(|_| busy())?;
        let Some(prefs) = self.backups.prefs.lock().map_err(|_| busy())?.clone() else {
            return Ok(());
        };
        if self.due()? {
            self.publish("auto", &prefs)?;
            self.set_backup_value(LAST, now_ms().to_string())?;
        }
        Ok(())
    }
    pub(crate) fn backup_create(&self, prefs: UiPreferences) -> Result<BackupFile> {
        let _active = self.backups.active.try_lock().map_err(|_| busy())?;
        self.publish("manual", &prefs)
    }
    fn publish(&self, kind: &str, prefs: &UiPreferences) -> Result<BackupFile> {
        validate_prefs(prefs)?;
        let settings = self.backup_settings()?;
        let mut gate = self.roots_gate.lock().map_err(|_| busy())?;
        gate.try_sync(&self.db, &self.data_dir, self.probe.as_ref())?;
        let dir = self.checked_directory(&gate, &settings)?;
        fs::create_dir_all(&dir).map_err(io)?;
        if self.checked_directory(&gate, &settings)? != dir {
            return Err(error(ErrorCode::PathNotAllowed));
        }
        let stage = TempDir::new_in(&self.data_dir).map_err(io)?;
        let mut file = NamedTempFile::new_in(&dir).map_err(io)?;
        let roots = gate.backup_roots(&self.data_dir)?;
        backup::create(
            &self.db,
            settings.thumbnails.then_some(&self.thumbs),
            &roots,
            &json(prefs)?,
            stage.path(),
            file.as_file_mut(),
        )
        .map_err(|e| with_cause(ErrorCode::Io, &e))?;
        let bytes = file.as_file().metadata().map_err(io)?.len();
        let mut offset = 0;
        let path = loop {
            let candidate = dir.join(backup::filename(kind, offset));
            if !candidate.try_exists().map_err(io)? {
                break candidate;
            }
            offset += 1;
        };
        file.persist_noclobber(&path).map_err(|e| io(e.error))?;
        if kind == "auto" {
            retain(&self.data_dir, &path, settings.keep as usize)?;
        }
        Ok(BackupFile {
            path: paths::display_path(&path),
            bytes,
        })
    }

    pub(crate) fn backup_preview(&self, args: BackupPath) -> Result<BackupPreview> {
        let path = Path::new(&args.path);
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bzbak"))
            || !path.is_file()
        {
            return Err(invalid());
        }
        // 固定预览对应的内容，确认后不再读取用户选择的路径。
        let mut copy = NamedTempFile::new_in(&self.data_dir).map_err(io)?;
        std::io::copy(&mut File::open(path).map_err(io)?, &mut copy).map_err(io)?;
        copy.as_file().sync_all().map_err(io)?;
        let token = copy
            .path()
            .file_name()
            .ok_or_else(invalid)?
            .to_string_lossy()
            .into_owned();
        let (_, _, mut preview) = prepare(copy.path(), &self.data_dir, self.probe.as_ref())?;
        preview.token = token.clone();
        *self.backups.preview.lock().map_err(|_| busy())? = Some((token, copy));
        Ok(preview)
    }
    pub(crate) fn backup_restore(&self, args: RestoreBackupArgs) -> Result<()> {
        let _active = self.backups.active.try_lock().map_err(|_| busy())?;
        let mut preview = self.backups.preview.lock().map_err(|_| busy())?;
        if !preview
            .as_ref()
            .is_some_and(|(token, _)| *token == args.token)
        {
            return Err(invalid());
        }
        self.publish("before-restore", &args.preferences)?;
        let (_, file) = preview.take().ok_or_else(invalid)?;
        file.persist_noclobber(self.data_dir.join(PENDING))
            .map_err(|e| io(e.error))?;
        Ok(())
    }
}

// 清理依据保存在本机数据目录，既不跟随数据库恢复，也不枚举备份目录猜测归属。
#[derive(serde::Serialize, serde::Deserialize)]
struct AutoFile {
    path: PathBuf,
    size: u64,
    modified: std::time::SystemTime,
}
impl AutoFile {
    fn record(path: &Path) -> Result<Self> {
        let meta = fs::symlink_metadata(path).map_err(io)?;
        Ok(Self {
            path: path.into(),
            size: meta.len(),
            modified: meta.modified().map_err(io)?,
        })
    }
    fn unchanged(&self) -> bool {
        self.path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("benzi-") && n.ends_with("-auto.bzbak"))
            && fs::symlink_metadata(&self.path).is_ok_and(|m| {
                m.is_file()
                    && !paths::is_link(&m)
                    && m.len() == self.size
                    && m.modified().ok() == Some(self.modified)
            })
    }
}
fn retain(data: &Path, path: &Path, keep: usize) -> Result<()> {
    let index = data.join("auto-backups.json");
    let mut list: Vec<AutoFile> = if index.try_exists().map_err(io)? {
        read_json(&index)?
    } else {
        vec![]
    };
    list.retain(|item| item.path.parent() != path.parent() || item.unchanged());
    list.push(AutoFile::record(path)?);
    let mut count = list
        .iter()
        .filter(|e| e.path.parent() == path.parent())
        .count();
    list.retain(|item| {
        if count > keep
            && item.path.parent() == path.parent()
            && item.unchanged()
            && fs::remove_file(&item.path).is_ok()
        {
            count -= 1;
            return false;
        }
        true
    });
    let mut temp = NamedTempFile::new_in(data).map_err(io)?;
    temp.write_all(&json(&list)?).map_err(io)?;
    temp.persist(index).map_err(|e| io(e.error))?;
    Ok(())
}

fn prepare(
    path: &Path,
    data: &Path,
    probe: &dyn VolumeProbe,
) -> Result<(TempDir, Vec<RegisteredRoot>, BackupPreview)> {
    let stage = TempDir::new_in(data).map_err(io)?;
    let dir = stage.path();
    let manifest = backup::prepare(path, dir).map_err(|e| invalid().with_detail(e.to_string()))?;
    let known: Vec<RegisteredRoot> = read_json(&dir.join("roots.json"))?;
    validate_prefs(&read_json(&dir.join(PREFS))?)?;
    paths::check_registered_roots(data, &known, probe)?;
    let db = LibraryDb::open(dir).map_err(database)?;
    let entries = db
        .read(|c| Ok(paths::registered_roots(c, probe, &known)))
        .map_err(database)??;
    paths::check_registered_roots(data, &entries, probe)?;
    paths::write_roots_file(dir, &entries)?;
    let works = db
        .write(|tx| {
            for (root, volume, _) in roots::list_locations(tx)? {
                let spec =
                    crate::jobs::scan_job(root, volume, benzi_ipc::ScanMode::Incremental, None);
                jobs::enqueue(tx, &spec, now_ms())?;
            }
            Ok(tx.query_row("SELECT count(*) FROM works", [], |r| r.get(0))?)
        })
        .map_err(database)?;
    drop(db);
    Ok((
        stage,
        entries,
        BackupPreview {
            created_at: manifest.created_at,
            version: manifest.version,
            works,
            token: String::new(),
        },
    ))
}

/// 替换失败的两种结果：已经回退到原样，或者文件检查或回退失败、数据目录不再可信。
enum ReplaceError {
    RolledBack(IpcError),
    Broken(IpcError),
}

/// 启动时处理待恢复包的结果。
pub(crate) enum Restore {
    Nothing,
    Done(Vec<RegisteredRoot>),
    /// 恢复没有进行，原数据完好，可以照常启动。
    Failed(IpcError),
    /// 数据目录状态不确定，或者待恢复包无法清除：不得打开主库写入。
    Fatal(IpcError),
}

/// 首先移走旧库和所有 WAL 伴随文件。所有改名都在同一个卷内，失败逆序回退。
fn replace(data: &Path, stage: &Path) -> std::result::Result<(), ReplaceError> {
    // 解包、迁移可能耗时，首次移走旧文件前复核两端。身份不明时保留待恢复包并停写。
    paths::check_databases(data)
        .and_then(|()| paths::check_databases(stage))
        .map_err(ReplaceError::Broken)?;
    let original = TempDir::new_in(data).map_err(|e| ReplaceError::RolledBack(io(e)))?;
    let mut moves = Vec::new();
    let mut move_one = |from: PathBuf, to: PathBuf| -> Result<()> {
        fs::rename(&from, &to).map_err(io)?;
        moves.push((from, to));
        Ok(())
    };
    let result = (|| {
        let mut names = vec!["library.db", "roots.json", PREFS];
        if stage.join("thumbs.db").is_file() {
            names.push("thumbs.db")
        }
        for name in names {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                if !suffix.is_empty() && !name.ends_with(".db") {
                    continue;
                }
                let file = format!("{name}{suffix}");
                let old = data.join(&file);
                paths::check_file_destination(&old)?;
                if old.try_exists().map_err(io)? {
                    move_one(old, original.path().join(file))?
                }
            }
            move_one(stage.join(name), data.join(name))?;
        }
        move_one(data.join(PENDING), original.path().join(PENDING))
    })();
    let Err(e) = result else { return Ok(()) };
    let mut failed = false;
    for (from, to) in moves.into_iter().rev() {
        if fs::rename(to, from).is_err() {
            failed = true
        }
    }
    if failed {
        let kept = original.keep();
        return Err(ReplaceError::Broken(error(ErrorCode::Database).with_detail(format!(
            "恢复备份失败且无法还原原有文件。原有文件保存在 {}，请关闭程序后把其中的文件移回数据目录",
            kept.display()
        ))));
    }
    Err(ReplaceError::RolledBack(e))
}

pub(crate) fn apply_pending(data: &Path, probe: &dyn VolumeProbe) -> Restore {
    let marker = data.join(PENDING);
    let exists =
        paths::check_file_destination(&marker).and_then(|()| marker.try_exists().map_err(io));
    match exists {
        Ok(false) => return Restore::Nothing,
        Ok(true) => {}
        Err(e) => return Restore::Fatal(e),
    }
    if let Err(e) = paths::check_databases(data) {
        return Restore::Fatal(e);
    }
    let failure = match prepare(&marker, data, probe) {
        Err(e) => e,
        Ok((stage, entries, _)) => match replace(data, stage.path()) {
            Ok(()) => return Restore::Done(entries),
            Err(ReplaceError::RolledBack(e)) => e,
            Err(ReplaceError::Broken(e)) => return Restore::Fatal(e),
        },
    };
    // 不在下次启动时反复尝试覆盖用户随后产生的数据。删不掉就不能继续写库。
    match fs::remove_file(&marker) {
        Ok(()) => Restore::Failed(failure),
        Err(_) => Restore::Fatal(error(ErrorCode::Database).with_detail(format!(
            "恢复备份失败，且无法删除待恢复的备份包 {}。为避免下次启动覆盖新数据，程序暂不打开资料库。请关闭程序，删除这个文件后再启动",
            marker.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use benzi_core::config::AppInfo;

    fn open(data: &Path) -> AppState {
        AppState::open(
            AppInfo {
                install_mode: benzi_core::config::InstallMode::Portable,
                data_dir: data.into(),
                library: Some(data.parent().unwrap().join("synthetic-root")),
                library_readable: true,
                version: "test",
            },
            |_| {},
        )
        .unwrap()
    }
    fn prefs() -> UiPreferences {
        UiPreferences {
            entries: vec![("benzi.ui.theme".into(), "dark".into())],
        }
    }
    fn queue_restore(service: &Service) {
        let file = service.backup_create(prefs()).unwrap();
        assert!(file.bytes > 0 && file.path.ends_with("-manual.bzbak"));
        let preview = service
            .backup_preview(BackupPath {
                path: file.path.clone(),
            })
            .unwrap();
        assert_eq!(preview.works, 0);
        fs::remove_file(file.path).unwrap();
        service.set_backup_value("synthetic", "new".into()).unwrap();
        service
            .backup_restore(RestoreBackupArgs {
                token: preview.token,
                preferences: prefs(),
            })
            .unwrap();
        assert!(service.data_dir.join(PENDING).exists());
        assert!(fs::read_dir(service.backup_settings().unwrap().directory)
            .unwrap()
            .any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with("-before-restore.bzbak")));
    }

    #[test]
    fn pending_restore_refuses_hardlinks_before_moving_any_files() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("source");
        {
            let state = open(&source);
            let s = state.service().unwrap();
            let mut config = s.backup_settings().unwrap();
            config.thumbnails = true;
            s.backup_configure(config).unwrap();
            queue_restore(&s);
        }
        let pending = fs::read(source.join(PENDING)).unwrap();
        for name in ["library.db", "thumbs.db"] {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let dir = TempDir::new_in(tmp.path()).unwrap();
                let data = dir.path().join("data");
                let root = dir.path().join("synthetic-root");
                fs::create_dir(&data).unwrap();
                fs::create_dir(&root).unwrap();
                fs::write(data.join(PENDING), &pending).unwrap();
                let protected = root.join("protected");
                fs::write(&protected, b"synthetic").unwrap();
                let file = format!("{name}{suffix}");
                fs::hard_link(&protected, data.join(&file)).unwrap();
                let result = apply_pending(&data, &benzi_core::volumes::PlatformVolumeProbe);
                assert!(
                    matches!(result, Restore::Fatal(e) if e.code == benzi_ipc::ErrorCode::PathNotAllowed),
                    "{file}"
                );
                assert!(pending == fs::read(data.join(PENDING)).unwrap());
                assert_eq!(fs::read(&protected).unwrap(), b"synthetic");
                assert_eq!(fs::read(data.join(&file)).unwrap(), b"synthetic");
                assert_eq!(fs::read_dir(&data).unwrap().count(), 2);
                assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
            }
        }
    }

    #[test]
    fn before_restore_and_startup_preferences() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        {
            let state = open(&data);
            let s = state.service().unwrap();
            let mut config = s.backup_settings().unwrap();
            config.thumbnails = true;
            s.backup_configure(config).unwrap();
            queue_restore(&s);
        }
        let other = tmp.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::copy(data.join(PENDING), other.join(PENDING)).unwrap();
        {
            let state = open(&other);
            let s = state.service().unwrap();
            let config = s.backup_settings().unwrap();
            assert!(config.thumbnails);
            // CI 的临时目录可能是 8.3 短名（RUNNER~1），程序给出的是长名；只比较目录尾部。
            assert!(PathBuf::from(config.directory)
                .ends_with(Path::new("other").join("backups").join("manual")));
        }
        let state = open(&data);
        let s = state.service().unwrap();
        assert_eq!(s.get_backup_value("synthetic").unwrap(), None);
        let startup = s.backup_startup().unwrap();
        assert!(!startup.failed);
        assert_eq!(startup.preferences, Some(prefs()));
        s.backup_preferences(prefs()).unwrap();
        assert!(!data.join(PENDING).exists());
        assert!(s.backup_startup().unwrap().preferences.is_none());
    }

    #[test]
    fn failed_replacement_rolls_back_library_and_reports_failure() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        {
            let state = open(&data);
            queue_restore(&state.service().unwrap());
        }
        // 先替换主库和清单，再在偏好文件处注入错误。
        fs::create_dir(data.join(PREFS)).unwrap();
        let state = open(&data);
        let s = state.service().unwrap();
        assert_eq!(
            s.get_backup_value("synthetic").unwrap().as_deref(),
            Some("new")
        );
        assert!(!data.join(PENDING).exists());
        assert!(s.backup_startup().unwrap().failed);
    }

    /// 待恢复包被占用、无法改名也无法删除：不能打开主库，否则解锁后下次启动会覆盖期间的新数据。
    #[cfg(windows)]
    #[test]
    fn undeletable_pending_package_stops_startup() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        {
            let state = open(&data);
            queue_restore(&state.service().unwrap());
        }
        // 只允许其他进程读取：能预检，但不能改名或删除。
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(data.join(PENDING))
            .unwrap();
        {
            let state = open(&data);
            assert!(state.service().is_err());
        }
        assert!(data.join(PENDING).exists());
        drop(held);
        // 期间没有写入，解锁后照常完成恢复。
        let state = open(&data);
        let s = state.service().unwrap();
        assert_eq!(s.get_backup_value("synthetic").unwrap(), None);
        assert!(!data.join(PENDING).exists());
    }

    #[test]
    fn root_refused_and_publish_failure_removes_temp() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let state = open(&data);
        let s = state.service().unwrap();
        let mut settings = s.backup_settings().unwrap();
        let dir = PathBuf::from(&settings.directory);
        let root = tmp.path().join("synthetic-root");
        let registered = tmp.path().join("registered");
        assert!(destination(&registered.join("nest"), [registered.clone()].into_iter()).is_err());
        assert!(destination(&registered, [registered.clone()].into_iter()).is_err());
        settings.directory = root.join("inside").to_string_lossy().into_owned();
        assert_eq!(
            s.backup_configure(settings).unwrap_err().code,
            benzi_ipc::ErrorCode::PathNotAllowed
        );
        assert!(!root.exists());
        fs::write(data.join("roots.json"), b"{").unwrap();
        assert!(s.backup_create(prefs()).is_err());
        fs::remove_file(data.join("roots.json")).unwrap();
        assert!(s.backup_create(prefs()).is_err());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
    }

    #[test]
    fn round_trip_long_unicode_backup_path() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("数据");
        let state = open(&data);
        let s = state.service().unwrap();
        let mut settings = s.backup_settings().unwrap();
        let mut dir = tmp.path().join("手動バックアップ");
        for _ in 0..10 {
            dir.push("備份－全角".repeat(6));
        }
        settings.directory = dir.to_string_lossy().into_owned();
        s.backup_configure(settings).unwrap();
        queue_restore(&s);
    }

    #[test]
    fn due_and_retention_only_delete_own_auto_files() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let state = open(&data);
        let s = state.service().unwrap();
        assert!(!s.due().unwrap());
        let mut settings = s.backup_settings().unwrap();
        let dir = PathBuf::from(&settings.directory);
        settings.keep = 1;
        settings.interval_days = 1;
        s.backup_configure(settings).unwrap();
        s.backup_preferences(prefs()).unwrap();
        assert!(s.due().unwrap());
        s.schedule_backup().unwrap();
        let queued=s.db.read(|c|Ok(c.query_row("SELECT count(*) FROM jobs WHERE kind='backup' AND state='queued' AND priority=3",[],|r|r.get::<_,u32>(0))?)).unwrap();
        assert_eq!(queued, 1);
        s.auto_backup().unwrap();
        assert!(!s.due().unwrap());
        let first = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let other = dir.join("benzi-0.1.0-20240101-120000-auto.bzbak");
        fs::write(&other, b"unmanaged").unwrap();
        let manual = s.backup_create(prefs()).unwrap();
        s.set_backup_value(LAST, "0".into()).unwrap();
        s.auto_backup().unwrap();
        assert!(!first.exists());
        assert!(other.exists() && Path::new(&manual.path).exists());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 3);
    }
}
