//! 备份恢复与另存。预览只读原库，确认固定包字节，重启时从受控副本重新核实。
use super::{valid_id, Result};
use crate::{
    backup::{self as host, PREFS},
    error::{database, error, io, platform},
    paths::{self, RegisteredRoot},
    registry::{self, Catalog, CatalogGuard, Record, Registry},
    state::Service,
};
use benzi_core::{
    db::{
        backup,
        partition::{self, Binding, Candidate, CopyPreview, Impact},
    },
    error::ErrorCode,
    volumes::VolumeProbe,
};
use benzi_ipc::{BackupSettings, IpcError, UiPreferences};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

fn invalid() -> IpcError {
    error(ErrorCode::InvalidArgument).with_detail("备份包或其来源不符合要求")
}
fn stale() -> IpcError {
    error(ErrorCode::Conflict).with_detail("备份或目标资料库已有变化，请重新预览")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Input {
    path: PathBuf,
    roots: Vec<RegisteredRoot>,
    prefs: Option<Vec<(String, String)>>,
    required_bytes: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Restore {
    pub(crate) operation_id: String,
    pub(crate) source: Option<Binding>,
    pub(crate) name: String,
    revision: Option<String>,
    package: String,
    expected: CopyPreview,
    preferences: bool,
    thumbnails: bool,
    #[serde(skip)]
    input: Option<Input>,
}

impl Restore {
    pub(crate) fn has_preferences(&self) -> bool {
        self.preferences
    }
    pub(crate) fn has_thumbnails(&self) -> bool {
        self.thumbnails
    }
    pub(super) fn future_roots(&self) -> Result<&[RegisteredRoot]> {
        Ok(&self.input.as_ref().ok_or_else(stale)?.roots)
    }
    pub(crate) fn forget_input(&mut self) {
        self.input = None;
    }
    pub(crate) fn set_preferences(&mut self, entries: Vec<(String, String)>) {
        if let Some(input) = &mut self.input {
            input.prefs = Some(entries)
        }
    }
    pub(crate) fn check_package(&self, path: &Path) -> Result<()> {
        if revision(path)? != self.package {
            return Err(invalid().with_detail("备份包在预览后已变化，请重新预览"));
        }
        Ok(())
    }
    fn fixed(&self, data: &Path) -> Result<PathBuf> {
        if !valid_id(&self.operation_id) {
            return Err(invalid());
        }
        paths::check_directory(data)?;
        let path = data.join(format!("confirmed-{}.bzbak", self.operation_id));
        paths::check_file_destination(&path)?;
        Ok(path)
    }
}

pub(crate) struct RestoreSummary {
    pub(crate) original_version: i32,
    pub(crate) original_uid: Option<String>,
    pub(crate) required_bytes: u64,
    pub(crate) roots: Vec<String>,
    pub(crate) works: u64,
    pub(crate) editions: u64,
    pub(crate) impacts: Vec<Impact>,
    pub(crate) created_at: String,
    pub(crate) version: String,
}

pub(crate) fn revision(path: &Path) -> Result<String> {
    if !path.is_absolute() || !path.is_file() {
        return Err(invalid());
    }
    paths::check_directory(path.parent().ok_or_else(invalid)?)?;
    paths::check_file_destination(path)?;
    backup::package_revision(path).map_err(database)
}

fn source_revision(db: &Connection, binding: &Binding, require_idle: bool) -> Result<String> {
    let tx = db.unchecked_transaction().map_err(|e| database(e.into()))?;
    let generation: String = tx
        .query_row(
            "SELECT value FROM meta WHERE key='data_generation'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| database(e.into()))?;
    if generation != binding.generation.to_string()
        || benzi_core::db::registration::identity(&tx).map_err(database)? != binding.uid
    {
        return Err(stale());
    }
    let pending = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE state IN ('queued','running')
      UNION ALL SELECT 1 FROM scan_runs WHERE status='running'
      UNION ALL SELECT 1 FROM local_batches WHERE state IN ('queued','running','paused')
      UNION ALL SELECT 1 FROM settings WHERE key GLOB 'index.pending.*')",
            [],
            |r| r.get::<_, bool>(0),
        )
        .map_err(|e| database(e.into()))?;
    if pending && require_idle {
        return Err(
            error(ErrorCode::Busy).with_detail("请等待扫描、备份和补标任务结束，再恢复当前库")
        );
    }
    backup::restore_revision(&tx).map_err(database)
}

fn running(service: &Service, binding: &Binding, require_idle: bool) -> Result<String> {
    if service.is_stopping() {
        return Err(error(ErrorCode::Cancelled));
    }
    service
        .db
        .read(|db| Ok(source_revision(db, binding, require_idle)))
        .map_err(database)?
}

pub(crate) struct Prepared {
    pub(crate) dir: TempDir,
    pub(crate) manifest: backup::Manifest,
    pub(crate) roots: Vec<RegisteredRoot>,
    preferences: Option<UiPreferences>,
    pub(crate) preview: CopyPreview,
    revision: String,
}

pub(crate) fn extract(
    path: &Path,
    parent: &Path,
    data: &Path,
    probe: &dyn VolumeProbe,
    target: Option<&Record>,
) -> Result<Prepared> {
    paths::check_directory(parent)?;
    let dir = TempDir::new_in(parent).map_err(io)?;
    let stage = dir.path();
    let manifest =
        backup::prepare(path, stage).map_err(|e| invalid().with_detail(e.to_string()))?;
    if target.is_some_and(|record| {
        manifest
            .library_uid
            .as_ref()
            .is_some_and(|uid| uid != &record.library_uid)
    }) {
        return Err(error(ErrorCode::Conflict).with_detail("备份身份与目标资料库不符，无法覆盖"));
    }
    let raw: UiPreferences = host::read_json(&stage.join(PREFS))?;
    let preferences = host::package_preferences(
        &raw,
        target,
        manifest.library_uid.as_deref(),
        manifest.library_version,
    )?;
    // 包必须有真实根清单，不能用活动库重建标志替代。
    let roots: paths::RootPaths = host::read_json(&stage.join("roots.json"))?;
    if matches!(roots, paths::RootPaths::Versioned { roots: None, .. }) {
        return Err(invalid());
    }
    let (roots, preview, revision) = paths::inspect_source(stage, |db| {
        let roots = registry::checked_roots(db, stage, data, probe)?;
        let preview = partition::preview_copy(db, &manifest).map_err(database)?;
        let revision = backup::restore_revision(db).map_err(database)?;
        Ok((roots, preview, revision))
    })?;
    if !roots.is_empty() {
        let mounts = probe.mounted_volumes().map_err(platform)?;
        for root in &roots {
            let mut volumes = mounts
                .volumes
                .iter()
                .filter(|v| v.serial == root.volume_serial);
            let volume = volumes
                .next()
                .ok_or_else(|| error(ErrorCode::RootOffline))?;
            if volumes.next().is_some() {
                return Err(error(ErrorCode::RootOffline));
            }
            let current =
                benzi_platform::volume_path(&volume.mount, &root.rel_path).map_err(platform)?;
            paths::check_directory(&current)?;
            paths::listable(&current).map_err(io)?;
            if root.path.is_dir()
                && paths::identity(&current).map_err(io)?
                    != paths::identity(&root.path).map_err(io)?
            {
                return Err(error(ErrorCode::PathNotAllowed));
            }
        }
    }
    Ok(Prepared {
        dir,
        manifest,
        roots,
        preferences,
        preview,
        revision,
    })
}

pub(crate) fn preview(
    catalog: &Catalog,
    index: &Registry,
    service: Option<&Service>,
    path: &Path,
    name: Option<&str>,
) -> Result<(Restore, RestoreSummary)> {
    if service.is_some() == name.is_some()
        || !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("bzbak"))
    {
        return Err(invalid());
    }
    if let Some(name) = name {
        super::check_name(name)?;
    }
    let data = &catalog.data;
    let package = revision(path)?;
    let prepared = extract(
        path,
        data,
        data,
        catalog.probe.as_ref(),
        service.map(|s| &s.record),
    )?;
    if package != revision(path)? {
        return Err(stale());
    }
    let source = service
        .map(|s| index.binding(&s.record.library_uid))
        .transpose()?;
    let revision = service
        .zip(source.as_ref())
        .map(|(s, b)| running(s, b, false))
        .transpose()?;
    let required_bytes = space(
        path,
        prepared.dir.path(),
        service.map(|s| s.data_dir.as_path()),
    )?;
    let info = &prepared.preview;
    let summary = RestoreSummary {
        original_version: info.original_version,
        original_uid: info.original_uid.clone(),
        required_bytes,
        roots: prepared
            .roots
            .iter()
            .map(|r| paths::display_path(&r.path))
            .collect(),
        works: info.before.get("works").copied().ok_or_else(invalid)?,
        editions: info.before.get("editions").copied().ok_or_else(invalid)?,
        impacts: if source.is_none() {
            info.impacts.clone()
        } else {
            vec![]
        },
        created_at: prepared.manifest.created_at,
        version: prepared.manifest.version,
    };
    let plan = Restore {
        operation_id: backup::operation_id().map_err(database)?,
        preferences: prepared.preferences.is_some(),
        thumbnails: service.is_some()
            && prepared.manifest.contents.iter().any(|f| f == "thumbs.db"),
        source,
        name: name.unwrap_or_default().into(),
        revision,
        package,
        expected: prepared.preview,
        input: Some(Input {
            path: path.into(),
            roots: prepared.roots,
            prefs: None,
            required_bytes,
        }),
    };
    verify_roots(&plan, &catalog.guard()?)?;
    if let Some(s) = service {
        s.check_backup_location(plan.future_roots()?)?;
    }
    Ok((plan, summary))
}

pub(crate) fn verify_roots(plan: &Restore, guard: &CatalogGuard<'_>) -> Result<()> {
    let roots = plan.future_roots()?;
    if let Some(binding) = &plan.source {
        if *binding != guard.binding(&binding.uid)? {
            return Err(stale());
        }
        guard.verify_assignment(guard.find(&binding.uid).ok_or_else(stale)?, roots)
    } else {
        guard.verify_new_roots(roots)
    }
}

// 用已校验过的真实解包文件估算索引、迁移、候选和事务空间，不能按 ZIP 声明值扩展磁盘。
fn space(path: &Path, prepared: &Path, source: Option<&Path>) -> Result<u64> {
    let mut bytes = 8u64 * 1024 * 1024;
    let mut add = |p: &Path, factor: u64| -> Result<()> {
        let len = fs::metadata(p).map_err(io)?.len();
        bytes = bytes
            .checked_add(len.checked_mul(factor).ok_or_else(invalid)?)
            .ok_or_else(invalid)?;
        Ok(())
    };
    add(path, 1)?;
    for dir in std::iter::once(prepared).chain(source) {
        for file in [
            "library.db",
            "library.db-wal",
            "thumbs.db",
            "thumbs.db-wal",
            "roots.json",
            PREFS,
        ] {
            let file = dir.join(file);
            if file.try_exists().map_err(io)? {
                paths::check_file_destination(&file)?;
                add(
                    &file,
                    if file.ends_with("library.db") || file.ends_with("library.db-wal") {
                        5
                    } else {
                        2
                    },
                )?;
            }
        }
    }
    Ok(bytes)
}

fn check_space(
    dir: &Path,
    bytes: u64,
    reserve: impl FnOnce(&File, u64) -> std::io::Result<()>,
) -> Result<()> {
    paths::check_directory(dir)?;
    let file = NamedTempFile::new_in(dir).map_err(io)?;
    reserve(file.as_file(), bytes).map_err(|e| {
        io(e).with_detail("无法预留恢复所需的备份和暂存空间，请检查数据目录的可用空间")
    })?;
    Ok(())
}

pub(crate) fn confirm(data: &Path, plan: &Restore, service: Option<&Service>) -> Result<()> {
    confirm_with(data, plan, service, backup::reserve_space)
}

#[cfg(test)]
pub(crate) fn insufficient_space(data: &Path, plan: &Restore, service: &Service) -> Result<()> {
    confirm_with(data, plan, Some(service), |file, bytes| {
        assert_eq!(file.metadata()?.len(), 0);
        assert!(bytes > fs::metadata(&plan.input.as_ref().unwrap().path)?.len());
        Err(std::io::ErrorKind::StorageFull.into())
    })
}

fn confirm_with(
    data: &Path,
    plan: &Restore,
    service: Option<&Service>,
    reserve: impl FnOnce(&File, u64) -> std::io::Result<()>,
) -> Result<()> {
    let input = plan.input.as_ref().ok_or_else(stale)?;
    plan.check_package(&input.path)?;
    let fixed = plan.fixed(data)?;
    check_space(data, input.required_bytes, reserve)?;
    let mut file = NamedTempFile::new_in(data).map_err(io)?;
    std::io::copy(&mut File::open(&input.path).map_err(io)?, &mut file).map_err(io)?;
    file.as_file().sync_all().map_err(io)?;
    plan.check_package(file.path())?;
    match (&plan.source, service) {
        (Some(binding), Some(s)) => {
            let check = || {
                if running(s, binding, true)?.as_str()
                    != plan.revision.as_deref().ok_or_else(stale)?
                {
                    return Err(stale());
                }
                Ok(())
            };
            check()?;
            s.save_before_restore(input.prefs.as_deref(), &input.roots)?;
            check()?;
        }
        (None, None) => {}
        _ => return Err(stale()),
    }
    plan.check_package(&input.path)?;
    file.persist_noclobber(fixed).map_err(|e| io(e.error))?;
    Ok(())
}

/// 历史未决包已在升级前完成身份核对。保留当时的字节凭据，禁止自动认领无身份包。
pub(crate) fn legacy(
    data: &Path,
    probe: &dyn VolumeProbe,
    index: &Registry,
    record: &Record,
    digest: &str,
) -> Result<Restore> {
    let dir = record.directory(data)?;
    let marker = dir.join(host::PENDING);
    if revision(&marker)? != digest {
        return Err(stale());
    }
    let binding = index.binding(&record.library_uid)?;
    let source = paths::inspect_source(&dir, |db| source_revision(db, &binding, true))
        .map_err(host::legacy_error)?;
    let prepared = extract(&marker, data, data, probe, Some(record))?;
    check_space(
        data,
        space(&marker, prepared.dir.path(), Some(&dir))?,
        backup::reserve_space,
    )?;
    if prepared.manifest.library_uid.as_ref() != Some(&record.library_uid) {
        return Err(stale());
    }
    let plan = Restore {
        operation_id: backup::operation_id().map_err(database)?,
        preferences: prepared.preferences.is_some(),
        thumbnails: prepared.manifest.contents.iter().any(|f| f == "thumbs.db"),
        source: Some(binding),
        name: String::new(),
        revision: Some(source),
        package: digest.into(),
        expected: prepared.preview,
        input: None,
    };
    let mut file = NamedTempFile::new_in(data).map_err(io)?;
    std::io::copy(&mut File::open(&marker).map_err(io)?, &mut file).map_err(io)?;
    file.as_file().sync_all().map_err(io)?;
    plan.check_package(file.path())?;
    plan.check_package(&marker)?;
    file.persist_noclobber(plan.fixed(data)?)
        .map_err(|e| io(e.error))?;
    Ok(plan)
}

pub(crate) fn discard(data: &Path, plan: &Restore) {
    if let Ok(path) = plan.fixed(data) {
        if plan.check_package(&path).is_ok() {
            let _ = fs::remove_file(path);
        }
    }
}

pub(crate) fn stage(
    plan: &Restore,
    data: &Path,
    source: Option<&Path>,
    work: &Path,
    probe: &dyn VolumeProbe,
) -> Result<Candidate> {
    let index = Registry::load(data)?.ok_or_else(stale)?;
    let target = match (&plan.source, source) {
        (Some(binding), Some(dir)) => {
            let record = index.find(&binding.uid).ok_or_else(stale)?;
            if record.directory(data)? != dir
                || *binding != index.binding(&binding.uid)?
                || Some(paths::inspect_source(dir, |db| {
                    source_revision(db, binding, true)
                })?) != plan.revision
            {
                return Err(stale());
            }
            Some(record)
        }
        (None, None) if plan.revision.is_none() => None,
        _ => return Err(stale()),
    };
    let path = plan.fixed(data)?;
    plan.check_package(&path)?;
    let prepared = extract(&path, work, data, probe, target)?;
    plan.check_package(&path)?;
    if prepared.preview != plan.expected
        || prepared.preferences.is_some() != plan.has_preferences()
        || (target.is_some()
            && prepared
                .dir
                .path()
                .join("thumbs.db")
                .try_exists()
                .map_err(io)?)
            != plan.has_thumbnails()
    {
        return Err(stale());
    }
    index.verify_roots(
        target.map_or("", |r| &r.library_uid),
        &prepared.roots,
        data,
        probe,
        true,
    )?;
    let result = work.join("result");
    let dir = prepared.dir.path();
    check_space(work, space(&path, dir, None)?, backup::reserve_space)?;
    let Some(record) = target else {
        return paths::inspect_source(dir, |db| {
            partition::prepare_confirmed_copy(db, &prepared.manifest, &plan.expected, &result)
                .map_err(database)
        });
    };
    fs::create_dir(&result).map_err(io)?;
    paths::check_directory(&result)?;
    let thumbs = dir.join("thumbs.db");
    let thumbnails = thumbs.try_exists().map_err(io)?;
    let config = serde_json::to_string(&BackupSettings {
        directory: String::new(),
        thumbnails,
        interval_days: 0,
        keep: 7,
    })
    .map_err(|_| invalid())?;
    let generation = record.data_generation.checked_add(1).ok_or_else(stale)?;
    let candidate = backup::finish_restore(
        dir,
        &prepared.manifest,
        &prepared.revision,
        &record.library_uid,
        generation,
        &config,
    )
    .map_err(database)?;
    fs::rename(dir.join("library.db"), result.join("library.db")).map_err(io)?;
    if thumbnails {
        File::options()
            .write(true)
            .open(&thumbs)
            .and_then(|f| f.sync_all())
            .map_err(io)?;
        fs::rename(thumbs, result.join("thumbs.db")).map_err(io)?;
    }
    if let Some(value) = prepared.preferences {
        let mut prefs = File::create_new(result.join(PREFS)).map_err(io)?;
        prefs
            .write_all(&serde_json::to_vec(&value).map_err(|_| invalid())?)
            .map_err(io)?;
        prefs.sync_all().map_err(io)?;
    }
    partition::verify_candidate(&result, &candidate).map_err(database)?;
    Ok(candidate)
}
