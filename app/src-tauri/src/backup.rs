//! 备份与恢复只在数据目录锁及根目录登记保护下发布。
use crate::{
    error::{database, error, io, with_cause},
    paths::{self, RegisteredRoot},
    state::{now_ms, Service},
};
use benzi_core::{
    db::{backup, repo::jobs},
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
    collections::HashSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use tempfile::{NamedTempFile, TempDir};

pub(crate) const PENDING: &str = "pending-restore.bzbak";
pub(crate) const PREFS: &str = "ui-prefs.json";
const CONFIG: &str = "backup.config";
const LAST: &str = "backup.last";
type Result<T> = std::result::Result<T, IpcError>;

#[derive(Default)]
pub(crate) struct Backups {
    pub(crate) active: Mutex<()>,
    preview: Mutex<Option<(String, NamedTempFile, crate::partition::restore::Restore)>>,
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
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    paths::check_file_destination(path)?;
    serde_json::from_slice(&fs::read(path).map_err(io)?).map_err(|_| invalid())
}
fn validate_prefs(value: &UiPreferences) -> Result<()> {
    let mut seen = HashSet::new();
    if value
        .entries
        .iter()
        .any(|(k, _)| !k.starts_with("benzi.ui.") || !seen.insert(k))
    {
        return Err(invalid());
    }
    Ok(())
}

// 旧版 WebView 会上传全部 benzi.ui.*，只保留本库的已知键。全局更新、确认与其他库键不入包。
fn scoped_preferences(value: &UiPreferences, uid: &str, legacy: bool) -> Result<UiPreferences> {
    validate_prefs(value)?;
    let prefix = format!("benzi.ui.library.{uid}.");
    let rules = format!("benzi.ui.ruleConfirm.{uid}.");
    let mut result = value.clone();
    result.entries.retain(|(key, _)| {
        if let Some(name) = key.strip_prefix(&rules) {
            return matches!(
                name,
                "block.屏蔽" | "clear.取消屏蔽" | "map.记住对照" | "map.修改分类"
            );
        }
        let name = key
            .strip_prefix(&prefix)
            .or_else(|| key.strip_prefix("benzi.ui.").filter(|_| legacy));
        matches!(
            name,
            Some(
                "theme"
                    | "accent"
                    | "coverFit"
                    | "duplicates.size"
                    | "display.titleOnly"
                    | "display.fullTitles"
                    | "search.expandIp"
                    | "gridDensity"
                    | "hideMissing"
                    | "filterBarOpen"
                    | "reader.direction"
                    | "reader.fit"
                    | "reader.spread"
                    | "reader.coverAlone"
                    | "reader.animation"
                    | "reader.sideButtons"
                    | "reader.showAds"
                    | "reader.pinned"
                    | "listColumns"
                    | "libraryView"
                    | "libraryQuery"
                    | "libraryTagLabels"
            )
        )
    });
    // 导出和恢复使用相同规则，避免生成应用自身无法恢复的本库备份。
    if legacy {
        let mut names = HashSet::new();
        for (key, _) in &result.entries {
            let name = key
                .strip_prefix(&prefix)
                .or_else(|| key.strip_prefix("benzi.ui."));
            if !names.insert(name) {
                return Err(invalid().with_detail("同一偏好同时包含旧键与当前资料库键"));
            }
        }
    }
    Ok(result)
}

// 旧前端导出允许混合输入。若过滤后为空，只接受明确的空输入或
// Managed 库从本机收到的纯旧白名单键，不能把错库输入制成清空当前库的包。
fn export_preferences(
    value: &UiPreferences,
    record: &crate::registry::Record,
) -> Result<UiPreferences> {
    let scoped = scoped_preferences(value, &record.library_uid, record.is_original_layout())?;
    if scoped.entries.is_empty()
        && !value.entries.is_empty()
        && scoped_preferences(value, &record.library_uid, true)? != *value
    {
        return Err(invalid());
    }
    Ok(scoped)
}

// 导出可以从整份本机设置中挑选本库字段；恢复时不能把错误归属或无可用项的包
// 解释成用户明确提交的空包。旧版混合包中的全局键只跳过，不更改本机对应值。
pub(crate) fn restore_preferences(
    value: &UiPreferences,
    record: &crate::registry::Record,
) -> Result<UiPreferences> {
    let scoped = scoped_preferences(value, &record.library_uid, record.is_original_layout())?;
    if scoped.entries.is_empty() && !value.entries.is_empty() {
        return Err(invalid().with_detail("非空备份没有可用于本资料库的偏好"));
    }
    let accepted: HashSet<_> = scoped.entries.iter().map(|(k, _)| k).collect();
    if value.entries.iter().any(|(key, _)| {
        (key.starts_with("benzi.ui.library.") || key.starts_with("benzi.ui.ruleConfirm."))
            && !accepted.contains(key)
    }) {
        return Err(invalid().with_detail("备份含有不属于本资料库或无法识别的偏好键"));
    }
    Ok(scoped)
}

// 旧客户端把所有 benzi.ui.* 一并导出。只识别实际发布过的键，不信任任意前缀。
fn legacy_device_key(key: &str) -> bool {
    matches!(
        key.strip_prefix("benzi.ui."),
        Some(
            "app.autoCheckUpdate"
                | "settings.treeStyle"
                | "settings.expanded"
                | "diag.perfEnabled"
                | "sharpCorners"
                | "surfaceStyle"
                | "sidebar.collapsed"
                | "sidebar.groups"
                | "edition.confirmDelete"
                | "ads.confirmDelete"
                | "duplicates.confirmDelete"
                | "display.katakanaGloss"
                | "closeAction"
                | "reader.copyDir"
                | "detail.preloadSeconds"
        )
    )
}

// None 表示不改本机现场。Some(空) 才是明确导出的空偏好，需要前端精确回执。
pub(crate) fn package_preferences(
    value: &UiPreferences,
    record: Option<&crate::registry::Record>,
    uid: Option<&str>,
    version: i32,
) -> Result<Option<UiPreferences>> {
    validate_prefs(value)?;
    let mut library = value.clone();
    if version <= 22 {
        library.entries.retain(|(k, _)| !legacy_device_key(k));
        if library.entries.is_empty() && !value.entries.is_empty() {
            return Ok(None);
        }
    }
    if uid.is_none()
        && value.entries.iter().any(|(k, _)| {
            k.starts_with("benzi.ui.library.") || k.starts_with("benzi.ui.ruleConfirm.")
        })
    {
        return Err(invalid().with_detail("无身份旧包包含带库身份的偏好"));
    }
    let original = crate::registry::Record::legacy(uid.unwrap_or_default().into(), 1);
    let mut prefs = restore_preferences(&library, &original)?;
    if prefs != library {
        return Err(invalid().with_detail("备份包含无法识别的偏好键"));
    }
    if let Some(target) = record {
        if target.layout != crate::registry::Layout::Legacy && uid.is_some() {
            return restore_preferences(&library, target).map(Some);
        }
        // 所有恢复结果均进入新代目录，前端不再认领原位旧键。只转换本次核实的内容。
        for (key, _) in &mut prefs.entries {
            if !key.starts_with("benzi.ui.library.") && !key.starts_with("benzi.ui.ruleConfirm.") {
                *key = format!(
                    "benzi.ui.library.{}.{}",
                    target.library_uid,
                    key.strip_prefix("benzi.ui.").ok_or_else(invalid)?
                );
            }
        }
    } else {
        return Ok(None);
    }
    Ok(Some(prefs))
}

fn destination(dir: &Path, roots: impl Iterator<Item = PathBuf>) -> Result<PathBuf> {
    if !dir.is_absolute()
        || dir
            .components()
            .any(|c| c == std::path::Component::ParentDir)
    {
        return Err(invalid());
    }
    paths::check_directory(dir)?;
    let resolved = paths::resolve(dir).map_err(io)?;
    for root in roots {
        if paths::overlaps(dir, &root)
            || paths::overlaps(&resolved, &root)
            || match paths::resolve(&root) {
                Ok(path) => paths::physical_overlap(&resolved, &path)?,
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(21) =>
                {
                    false
                }
                Err(e) => return Err(io(e)),
            }
        {
            return Err(error(ErrorCode::PathNotAllowed)
                .with_detail("备份位置与当前或待恢复的内容根重叠，请先更换备份目录"));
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
        current: &[PathBuf],
        registry: &crate::registry::CatalogGuard<'_>,
        s: &BackupSettings,
        future: &[RegisteredRoot],
    ) -> Result<PathBuf> {
        if !matches!(s.interval_days, 0 | 1 | 7) || s.keep == 0 {
            return Err(invalid());
        }
        let mut roots = registry.protected_roots(&self.record)?;
        roots.extend_from_slice(current);
        // 预览和安全备份也直接校验原清单和当前挂载，不只依赖安装期间的宿主预留。
        if !future.is_empty() {
            let mounted = self
                .probe
                .mounted_volumes()
                .map_err(crate::error::platform)?;
            for root in future {
                roots.push(root.path.clone());
                let mut matching = mounted
                    .volumes
                    .iter()
                    .filter(|v| v.serial == root.volume_serial);
                let volume = matching
                    .next()
                    .ok_or_else(|| error(ErrorCode::RootOffline))?;
                if matching.next().is_some() {
                    return Err(error(ErrorCode::RootOffline));
                }
                let path = benzi_platform::volume_path(&volume.mount, &root.rel_path)
                    .map_err(crate::error::platform)?;
                paths::check_directory(&path)?;
                if !path.is_dir() {
                    return Err(error(ErrorCode::RootOffline));
                }
                roots.push(path);
            }
        }
        let dest = destination(Path::new(&s.directory), roots.into_iter())?;
        if paths::overlaps(&dest, &self.catalog.data)
            && !paths::within(&dest, &self.data_dir.join("backups"))
        {
            return Err(error(ErrorCode::PathNotAllowed));
        }
        Ok(dest)
    }
    pub(crate) fn check_backup_location(&self, future: &[RegisteredRoot]) -> Result<()> {
        let s = self.backup_settings()?;
        let gate = self.roots_gate.lock().map_err(|_| busy())?;
        let current = gate.copy_roots(&self.db, self.probe.as_ref())?;
        self.checked_directory(&current, &self.catalog.guard()?, &s, future)
            .map(drop)
    }
    pub(crate) fn backup_configure(&self, mut s: BackupSettings) -> Result<BackupSettings> {
        let gate = self.roots_gate.lock().map_err(|_| busy())?;
        let current = gate.copy_roots(&self.db, self.probe.as_ref())?;
        let registry = self.catalog.guard()?;
        s.directory = paths::display_path(&self.checked_directory(&current, &registry, &s, &[])?);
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
            Some(restore_preferences(&read_json(&path)?, &self.record)?)
        } else {
            None
        };
        Ok(BackupStartup {
            preferences,
            failed,
        })
    }
    pub(crate) fn backup_preferences(&self, prefs: UiPreferences) -> Result<()> {
        let mut saved = self.backups.prefs.lock().map_err(|_| busy())?;
        let path = self.data_dir.join(PREFS);
        let pending =
            !self.backups.failed.load(Ordering::Acquire) && path.try_exists().map_err(io)?;
        let prefs = if pending {
            // 确认回执必须逐项等于已交付的偏好，不能先过滤回执再接受。
            if saved.is_some() || restore_preferences(&read_json(&path)?, &self.record)? != prefs {
                return Err(invalid());
            }
            prefs
        } else {
            export_preferences(&prefs, &self.record)?
        };
        if saved.is_some() {
            *saved = Some(prefs);
            return Ok(());
        }
        // 前端已写入本地存储，若本次确认失败则会回滚。持有偏好锁直至调度成功，
        // 防止工作线程抢先使用尚未确认的内容，且失败时仍可从原清单重试。
        self.schedule_if_due()?;
        if pending {
            fs::remove_file(path).map_err(io)?;
        }
        *saved = Some(prefs);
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
        if self.backups.prefs.lock().map_err(|_| busy())?.is_none() {
            return Ok(());
        }
        self.schedule_if_due()
    }
    fn schedule_if_due(&self) -> Result<()> {
        if !self.due()? {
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
            self.publish("auto", &prefs, &[])?;
            self.set_backup_value(LAST, now_ms().to_string())?;
        }
        Ok(())
    }
    pub(crate) fn backup_create(&self, prefs: UiPreferences) -> Result<BackupFile> {
        let _active = self.backups.active.try_lock().map_err(|_| busy())?;
        self.publish("manual", &prefs, &[])
    }
    fn publish(
        &self,
        kind: &str,
        prefs: &UiPreferences,
        future: &[RegisteredRoot],
    ) -> Result<BackupFile> {
        let prefs = export_preferences(prefs, &self.record)?;
        let settings = self.backup_settings()?;
        let mut gate = self.roots_gate.lock().map_err(|_| busy())?;
        let current = gate.copy_roots(&self.db, self.probe.as_ref())?;
        let registry = self.catalog.guard()?;
        let check = || self.checked_directory(&current, &registry, &settings, future);
        let dir = check()?;
        gate.try_sync(&self.db, &self.data_dir, self.probe.as_ref())?;
        let recheck = || {
            if check()? != dir {
                return Err(error(ErrorCode::PathNotAllowed));
            }
            Ok(())
        };
        recheck()?;
        fs::create_dir_all(&dir).map_err(io)?;
        recheck()?;
        let stage = TempDir::new_in(&self.data_dir).map_err(io)?;
        let mut file = NamedTempFile::new_in(&dir).map_err(io)?;
        let roots = gate.backup_roots(&self.data_dir)?;
        backup::create(
            &self.db,
            settings.thumbnails.then_some(&self.thumbs),
            &roots,
            &json(&prefs)?,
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
        recheck()?;
        file.persist_noclobber(&path).map_err(|e| io(e.error))?;
        if kind == "auto" {
            recheck()?;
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
        // 旧命令只支持同库。与管理命令使用同一预览和确认，禁止沿用无身份旧包。
        let index = self.catalog.guard()?.clone();
        let (plan, summary) =
            crate::partition::restore::preview(&self.catalog, &index, Some(self), path, None)?;
        if summary.original_uid.is_none() {
            return Err(error(ErrorCode::Conflict)
                .with_detail("旧包没有身份，请在资料库管理中指定恢复目标"));
        }
        let mut copy = NamedTempFile::new_in(&self.data_dir).map_err(io)?;
        std::io::copy(&mut File::open(path).map_err(io)?, &mut copy).map_err(io)?;
        copy.as_file().sync_all().map_err(io)?;
        let token = backup::operation_id().map_err(database)?;
        plan.check_package(copy.path())?;
        let preview = BackupPreview {
            token: token.clone(),
            created_at: summary.created_at,
            version: summary.version,
            works: summary.works,
        };
        *self.backups.preview.lock().map_err(|_| busy())? = Some((token, copy, plan));
        Ok(preview)
    }
    #[cfg(test)]
    fn inspect_restore(&self, path: &Path) -> Result<(BackupPreview, Vec<RegisteredRoot>)> {
        let (_, roots, preview) = prepare(path, &self.data_dir, self.probe.as_ref(), &self.record)?;
        self.catalog
            .guard()?
            .verify_assignment(&self.record, &roots)?;
        Ok((preview, roots))
    }
    pub(crate) fn backup_plan(
        &self,
        args: RestoreBackupArgs,
    ) -> Result<crate::partition::restore::Restore> {
        let mut preview = self.backups.preview.lock().map_err(|_| busy())?;
        let (_, copy, plan) = preview
            .as_ref()
            .filter(|(token, _, _)| *token == args.token)
            .ok_or_else(invalid)?;
        if self.is_stopping() {
            return Err(error(ErrorCode::Cancelled));
        }
        if scoped_preferences(&args.preferences, &self.record.library_uid, true)?
            != args.preferences
        {
            return Err(invalid());
        }
        if !self
            .catalog
            .guard()?
            .selected()?
            .is_some_and(|r| r.same_binding(&self.record))
        {
            return Err(
                error(ErrorCode::Conflict).with_detail("请在资料库管理中为非启动库指定恢复目标")
            );
        }
        plan.check_package(copy.path())?;
        let mut plan = plan.clone();
        plan.set_preferences(export_preferences(&args.preferences, &self.record)?.entries);
        preview.take();
        Ok(plan)
    }

    pub(crate) fn save_before_restore(
        &self,
        entries: Option<&[(String, String)]>,
        future: &[RegisteredRoot],
    ) -> Result<()> {
        let _active = self.backups.active.try_lock().map_err(|_| busy())?;
        let prefs = match entries {
            Some(entries) => UiPreferences {
                entries: entries.to_vec(),
            },
            None => self
                .backups
                .prefs
                .lock()
                .map_err(|_| busy())?
                .clone()
                .ok_or_else(|| busy().with_detail("请先同步当前资料库的界面偏好，再安排恢复"))?,
        };
        if self.data_dir.join(PREFS).try_exists().map_err(io)? {
            return Err(busy().with_detail("请先确认已恢复的界面偏好"));
        }
        let file = self.publish("before-restore", &prefs, future)?;
        let path = Path::new(&file.path);
        let (dir, _, _) = prepare(path, &self.catalog.data, self.probe.as_ref(), &self.record)?;
        let actual: UiPreferences = read_json(&dir.path().join(PREFS))?;
        if actual != prefs {
            return Err(invalid());
        }
        Ok(())
    }

    // 仅供升级测试模拟旧程序在退出前留下的未决包。正式命令从不创建旧版标记。
    #[cfg(test)]
    pub(crate) fn fixture_legacy_pending(&self, args: RestoreBackupArgs) -> Result<()> {
        let _active = self.backups.active.try_lock().map_err(|_| busy())?;
        let mut preview = self.backups.preview.lock().map_err(|_| busy())?;
        let (_, copy, _) = preview
            .as_ref()
            .filter(|(token, _, _)| *token == args.token)
            .ok_or_else(invalid)?;
        // 恢复前的本机备份兼容旧键，仍按布局过滤。待恢复文件另由 inspect_restore 严格核验。
        if scoped_preferences(&args.preferences, &self.record.library_uid, true)?
            != args.preferences
        {
            return Err(invalid());
        }
        // 只有启动库能消费恢复标记。在 055 增加逐库恢复协议之前，不能制造下次
        // 启动无法处理的非启动库标记。预览仍可独立校验，不落入待恢复状态。
        let check_target = |guard: &crate::registry::CatalogGuard<'_>| -> Result<()> {
            // 与解除登记持有同一登记锁，防止已受理的恢复在撤权开始后再写入待恢复包。
            if self.is_stopping() {
                return Err(error(ErrorCode::Cancelled));
            }
            if !guard
                .selected()?
                .is_some_and(|r| r.same_binding(&self.record))
            {
                return Err(error(ErrorCode::Conflict).with_detail("只能为启动资料库安排恢复"));
            }
            Ok(())
        };
        check_target(&self.catalog.guard()?)?;
        let (_, roots) = self.inspect_restore(copy.path())?;
        self.publish("before-restore", &args.preferences, &roots)?;
        // 创建安全备份期间另一库可能新登记了这些根。再次核对并持锁到标记落盘。
        let _gate = self.roots_gate.lock().map_err(|_| busy())?;
        let registry = self.catalog.guard()?;
        check_target(&registry)?;
        registry.verify_assignment(&self.record, &roots)?;
        let (_, file, _) = preview.take().ok_or_else(invalid)?;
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
    record: &crate::registry::Record,
) -> Result<(TempDir, Vec<RegisteredRoot>, BackupPreview)> {
    let package = crate::partition::restore::extract(path, data, data, probe, Some(record))?;
    if package.manifest.library_uid.as_deref() != Some(record.library_uid.as_str()) {
        return Err(error(ErrorCode::Conflict).with_detail("旧备份没有资料库身份，无法自动恢复"));
    }
    let preview = BackupPreview {
        created_at: package.manifest.created_at,
        version: package.manifest.version,
        works: package
            .preview
            .before
            .get("works")
            .copied()
            .ok_or_else(invalid)?,
        token: String::new(),
    };
    Ok((package.dir, package.roots, preview))
}

pub(crate) fn legacy_error(e: IpcError) -> IpcError {
    let detail = e.detail.as_deref().unwrap_or(&e.message);
    let hint = format!("{detail}。请关闭程序，将 pending-restore.bzbak 原样移出数据目录保存，再启动并从资料库管理中选择恢复目标或另存新库");
    e.with_detail(hint)
}

/// 历史待恢复包须在第一次升级或登记前通过。失败时原包必须保留，不能静默忽略。
pub(crate) fn check_legacy(
    data: &Path,
    probe: &dyn VolumeProbe,
    record: &crate::registry::Record,
    owners: &crate::registry::Registry,
    global: &Path,
) -> Result<Option<String>> {
    let marker = data.join(PENDING);
    paths::check_directory(data)?;
    paths::check_databases(data)?;
    paths::check_file_destination(&marker)?;
    let digest = backup::package_revision(&marker).map_err(database)?;
    let (_, roots, _) = prepare(&marker, global, probe, record).map_err(legacy_error)?;
    owners
        .verify_roots(&record.library_uid, &roots, global, probe, true)
        .map_err(legacy_error)?;
    if backup::package_revision(&marker).map_err(database)? != digest {
        return Err(error(ErrorCode::Conflict));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 事先确认能够归档，避免旧包仍被占用时开始升级。DELETE 为标准文件访问权。
        File::options()
            .access_mode(0x0001_0000)
            .open(&marker)
            .map_err(io)?;
    }
    let prefs = data.join(PREFS);
    if prefs.is_dir() {
        paths::check_directory(&prefs)?;
        let kept = data.join(format!(
            "failed-{}.bzbak",
            backup::operation_id().map_err(database)?
        ));
        if kept.try_exists().map_err(io)? {
            return Err(invalid());
        }
        fs::rename(marker, kept).map_err(io)?;
        return Ok(None);
    }
    paths::check_file_destination(&prefs)?;
    if prefs.try_exists().map_err(io)? {
        return Err(
            busy().with_detail("仍有未确认的本机偏好，请先保留并移出旧待恢复包，确认偏好后再恢复")
        );
    }
    Ok(Some(digest))
}

#[cfg(test)]
mod restore_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use benzi_core::config::AppInfo;

    pub(super) fn open(data: &Path) -> AppState {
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
    pub(super) fn prefs() -> UiPreferences {
        UiPreferences {
            entries: vec![("benzi.ui.theme".into(), "dark".into())],
        }
    }
    #[test]
    fn restore_rejects_duplicate_names_across_legacy_and_scoped_preferences() {
        let record = crate::registry::Record::legacy("a".repeat(32), 1);
        let mut values = prefs();
        assert_eq!(restore_preferences(&values, &record).unwrap(), values);
        values.entries.push((
            format!("benzi.ui.library.{}.theme", record.library_uid),
            "light".into(),
        ));
        assert!(restore_preferences(&values, &record).is_err());
        assert!(export_preferences(&values, &record).is_err());
    }

    #[test]
    fn already_admitted_restore_cannot_publish_after_revocation_begins() {
        let temp = TempDir::new().unwrap();
        let data = temp.path().join("data");
        let host = open(&data);
        let service = host.service().unwrap();
        let file = service.backup_create(prefs()).unwrap();
        let preview = service
            .backup_preview(BackupPath { path: file.path })
            .unwrap();
        {
            let _guard = service.catalog.guard().unwrap();
            crate::remote::begin_revocation(&data, &service.record).unwrap();
            service.begin_stop();
        }
        let result = service.backup_plan(RestoreBackupArgs {
            token: preview.token,
            preferences: prefs(),
        });
        assert_eq!(result.unwrap_err().code, benzi_ipc::ErrorCode::Cancelled);
        assert!(data.join(crate::remote::REVOKING).exists());
        assert!(!data.join(PENDING).exists());
        host.shutdown();
    }

    pub(super) fn queue_restore(service: &Service) {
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
            .fixture_legacy_pending(RestoreBackupArgs {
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
        let record = {
            let state = open(&source);
            let s = state.service().unwrap();
            let mut config = s.backup_settings().unwrap();
            config.thumbnails = true;
            s.backup_configure(config).unwrap();
            queue_restore(&s);
            s.record.clone()
        };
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
                let result = check_legacy(
                    &data,
                    &benzi_core::volumes::PlatformVolumeProbe,
                    &record,
                    &crate::registry::Registry::initial(Some(record.clone())),
                    &data,
                );
                assert!(
                    matches!(result, Err(e) if e.code == benzi_ipc::ErrorCode::PathNotAllowed),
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
    fn remote_restore_invalidates_both_login_defaults_and_paired_grants() {
        let dir = TempDir::new().unwrap();
        let data = dir.path().join("data");
        {
            let state = open(&data);
            let service = state.service().unwrap();
            {
                let guard = state.remote().gate().unwrap();
                let now = crate::state::now_ms();
                guard
                    .set_grants(
                        None,
                        &[benzi_core::remote_access::Grant {
                            library_uid: service.record.library_uid.clone(),
                            data_generation: 1,
                            role: "admin".into(),
                        }],
                        now,
                    )
                    .unwrap();
                guard
                    .create_role_session([4; 32], "合成", "", None, now, "admin")
                    .unwrap();
                assert_eq!(guard.list(now).unwrap()[0].grants.len(), 1);
            }
            queue_restore(&service);
            state.shutdown();
        }
        let state = open(&data);
        let service = state.service().unwrap();
        assert_eq!(service.record.data_generation, 2);
        let permissions = service.remote_permissions_get().unwrap();
        assert!(permissions.defaults.is_empty());
        assert!(permissions.sessions[0].grants.is_empty());
        state.shutdown();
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
            // 无目标库的残留恢复包不得静默新建或覆盖。
            assert!(state.service().is_err());
            assert!(other.join(PENDING).exists());
            assert!(!other.join("library.db").exists());
        }
        let state = open(&data);
        let s = state.service().unwrap();
        assert_eq!(s.get_backup_value("synthetic").unwrap(), None);
        assert_eq!(s.record.data_generation, 2);
        assert!(s.backup_settings().unwrap().thumbnails);
        assert_eq!(
            s.backup_settings().unwrap().directory,
            paths::display_path(&s.data_dir.join("backups").join("manual"))
        );
        let startup = s.backup_startup().unwrap();
        assert!(!startup.failed);
        let scoped = UiPreferences {
            entries: vec![(
                format!("benzi.ui.library.{}.theme", s.record.library_uid),
                "dark".into(),
            )],
        };
        assert_eq!(startup.preferences, Some(scoped.clone()));
        assert!(s.backup_preferences(prefs()).is_err());
        s.backup_preferences(scoped).unwrap();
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
        // 原地覆盖已取消。在预检偏好文件时报告失败、保留原库和可重新选择的旧包。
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
    fn preview_and_pending_reject_foreign_preferences_before_writing_live_files() {
        reject_legacy_package(|_| UiPreferences {
            entries: vec![
                ("benzi.ui.theme".into(), "light".into()),
                (
                    "benzi.ui.ruleConfirm.ffffffffffffffffffffffffffffffff.block.屏蔽".into(),
                    "true".into(),
                ),
            ],
        });
    }

    #[test]
    fn same_uid_package_with_duplicate_legacy_and_scoped_keys_never_changes_generation() {
        reject_legacy_package(|uid| UiPreferences {
            entries: vec![
                (format!("benzi.ui.library.{uid}.theme"), "dark".into()),
                ("benzi.ui.theme".into(), "light".into()),
            ],
        });
    }

    fn reject_legacy_package(input: impl FnOnce(&str) -> UiPreferences) {
        let temp = TempDir::new().unwrap();
        let data = temp.path().join("data");
        let state = open(&data);
        let service = state.service().unwrap();
        let record = service.record.clone();
        let malformed = input(&record.library_uid);
        // 绕过宿主的正常导出筛选，构造数据库 UID 正确但偏好有冲突的旧格式包。
        let package = temp.path().join("mixed.bzbak");
        let stage = TempDir::new_in(temp.path()).unwrap();
        backup::create(
            &service.db,
            None,
            b"[]",
            &json(&malformed).unwrap(),
            stage.path(),
            &mut File::create_new(&package).unwrap(),
        )
        .unwrap();
        let original = fs::read(&package).unwrap();
        assert_eq!(
            service
                .backup_preview(BackupPath {
                    path: paths::display_path(&package)
                })
                .unwrap_err()
                .code,
            benzi_ipc::ErrorCode::InvalidArgument
        );
        assert_eq!(fs::read(&package).unwrap(), original);
        let valid = service.backup_create(prefs()).unwrap();
        let token = service
            .backup_preview(BackupPath { path: valid.path })
            .unwrap()
            .token;
        let confirm = |preferences| RestoreBackupArgs {
            token: token.clone(),
            preferences,
        };
        assert_eq!(
            service.backup_plan(confirm(malformed)).unwrap_err().code,
            benzi_ipc::ErrorCode::InvalidArgument
        );
        let copy = service
            .backups
            .preview
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .1
            .path()
            .to_path_buf();
        fs::write(&copy, &original).unwrap();
        assert_eq!(
            service.backup_plan(confirm(prefs())).unwrap_err().code,
            benzi_ipc::ErrorCode::InvalidArgument
        );
        assert_eq!(fs::read(&copy).unwrap(), original);
        assert!(!data.join(PENDING).exists());
        assert!(!data.join(PREFS).exists());
        service
            .db
            .read(|db| Ok(crate::libraries::verify_binding(db, &record)))
            .unwrap()
            .unwrap();
        drop(service);
        drop(state);
        let index = fs::read(data.join("registry.json")).unwrap();
        let db = fs::read(data.join("library.db")).unwrap();
        fs::write(data.join(PREFS), json(&prefs()).unwrap()).unwrap();
        fs::write(data.join(PENDING), &original).unwrap();
        let state = open(&data);
        assert_eq!(
            {
                let e = state.service().err().unwrap();
                assert_eq!(e.detail.as_deref().unwrap().matches(PENDING).count(), 1);
                e.code
            },
            benzi_ipc::ErrorCode::InvalidArgument
        );
        assert_eq!(fs::read(data.join("library.db")).unwrap(), db);
        assert_eq!(fs::read(data.join("registry.json")).unwrap(), index);
        assert_eq!(fs::read(data.join(PREFS)).unwrap(), json(&prefs()).unwrap());
        assert_eq!(fs::read(data.join(PENDING)).unwrap(), original);
        let live = paths::read_existing_db(&data.join("library.db")).unwrap();
        crate::libraries::verify_binding(&live, &record).unwrap();
    }

    #[test]
    fn category_change_confirmation_round_trips_only_with_its_own_library() {
        let temp = TempDir::new().unwrap();
        let (host, b) = crate::state::selection_tests::pair(temp.path());
        let a = host.service().unwrap();
        let rule =
            |s: &Service| format!("benzi.ui.ruleConfirm.{}.map.修改分类", s.record.library_uid);
        let mixed = UiPreferences {
            entries: vec![
                (rule(&a), "true".into()),
                (rule(&b), "false".into()),
                ("benzi.ui.ruleConfirm.map.修改分类".into(), "true".into()),
                (format!("{}扩展", rule(&b)), "true".into()),
            ],
        };
        for (service, other, value) in [(&a, &b, "true"), (&b, &a, "false")] {
            let expected = UiPreferences {
                entries: vec![(rule(service), value.into())],
            };
            let file = service.backup_create(mixed.clone()).unwrap();
            let stage = TempDir::new_in(temp.path()).unwrap();
            backup::prepare(Path::new(&file.path), stage.path()).unwrap();
            let prefs: UiPreferences = read_json(&stage.path().join(PREFS)).unwrap();
            assert_eq!(prefs, expected);
            assert_eq!(
                restore_preferences(&prefs, &service.record).unwrap(),
                expected
            );
            assert!(restore_preferences(&prefs, &other.record).is_err());
            assert!(restore_preferences(&mixed, &service.record).is_err());
            service
                .backup_preview(BackupPath { path: file.path })
                .unwrap();
        }
        host.shutdown();
    }

    #[test]
    fn legacy_preferences_keep_known_keys_ignore_global_and_require_exact_ack() {
        let tmp = TempDir::new().unwrap();
        let data = tmp.path().join("data");
        let state = open(&data);
        let s = state.service().unwrap();
        let mut expected = prefs();
        expected.entries.push((
            format!("benzi.ui.library.{}.accent", s.record.library_uid),
            "blue".into(),
        ));
        let mut mixed = expected.clone();
        mixed
            .entries
            .push(("benzi.ui.app.autoCheckUpdate".into(), "false".into()));
        let path = s.data_dir.join(PREFS);
        fs::write(&path, json(&mixed).unwrap()).unwrap();
        assert_eq!(
            s.backup_startup().unwrap().preferences,
            Some(expected.clone())
        );
        assert!(s.backup_preferences(mixed).is_err());
        let mut reordered = expected.clone();
        reordered.entries.reverse();
        assert!(s.backup_preferences(reordered).is_err());
        let mut renamed = expected.clone();
        renamed.entries[0].0 = format!("benzi.ui.library.{}.theme", s.record.library_uid);
        assert!(s.backup_preferences(renamed).is_err());
        let mut changed = expected.clone();
        changed.entries[0].1 = "light".into();
        assert!(s.backup_preferences(changed).is_err());
        assert!(path.exists());
        s.backup_preferences(expected).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn startup_preferences_keep_pending_until_enqueue_and_confirmation_succeed() {
        let temp = TempDir::new().unwrap();
        let data = temp.path().join("data");
        let state = open(&data);
        let s = state.service().unwrap();
        let pending = s.data_dir.join(PREFS);
        let bytes = json(&prefs()).unwrap();
        fs::write(&pending, &bytes).unwrap();
        let mut config = s.backup_settings().unwrap();
        config.interval_days = 1;
        s.backup_configure(config).unwrap();
        s.db.write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER stop_backup BEFORE INSERT ON jobs WHEN NEW.kind='backup'
                BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(s.backup_preferences(prefs()).is_err());
        assert_eq!(fs::read(&pending).unwrap(), bytes);
        assert!(s.backups.prefs.lock().unwrap().is_none());
        drop(s);
        drop(state);
        let state = open(&data);
        let s = state.service().unwrap();
        assert_eq!(s.backup_startup().unwrap().preferences, Some(prefs()));
        s.db.write(|tx| {
            tx.execute_batch("DROP TRIGGER stop_backup")?;
            Ok(())
        })
        .unwrap();
        assert!(s
            .backup_preferences(UiPreferences { entries: vec![] })
            .is_err());
        assert_eq!(fs::read(&pending).unwrap(), bytes);
        s.backup_preferences(prefs()).unwrap();
        assert_eq!(s.backups.prefs.lock().unwrap().as_ref(), Some(&prefs()));
        assert!(!pending.exists());
        let jobs: i64 =
            s.db.read(|c| {
                Ok(
                    c.query_row("SELECT count(*) FROM jobs WHERE kind='backup'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(jobs, 1);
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
