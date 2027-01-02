//! 对照根清单、主库登记、当前卷与实物目录。没有明确归属就不接收新根。
use super::*;
use crate::error::platform;
use benzi_platform::MountedVolumes;
use rusqlite::Connection;

pub(crate) fn checked_roots(
    db: &Connection,
    dir: &Path,
    data: &Path,
    probe: &dyn VolumeProbe,
) -> Result<Vec<RegisteredRoot>> {
    let manifest = match load::<paths::RootPaths>(&dir.join("roots.json"))? {
        Some(paths::RootPaths::Versioned {
            format_version: 1,
            roots,
        }) => roots.map(paths::RootPaths::Registered),
        other => other,
    };
    let known = match &manifest {
        Some(paths::RootPaths::Registered(roots)) => roots.as_slice(),
        _ => &[],
    };
    let entries = paths::registered_roots(db, probe, known)?;
    let consistent = match manifest {
        None => true, // 根写入中断时允许从已提交的登记重建。
        Some(paths::RootPaths::Versioned { .. } | paths::RootPaths::Initializing { .. }) => false,
        Some(paths::RootPaths::Registered(roots)) => {
            roots.len() == entries.len() && entries.iter().all(|r| roots.contains(r))
        }
        Some(paths::RootPaths::Legacy(roots)) => {
            roots.len() == entries.len()
                && entries.iter().all(|r| roots.iter().any(|p| p == &r.path))
        }
    };
    if !consistent {
        return Err(recovery("roots.json 与索引登记不一致"));
    }
    for root in &entries {
        if !root.path.ends_with(Path::new(&root.rel_path)) {
            return Err(recovery("根路径与卷相对位置不一致"));
        }
    }
    paths::check_registered_roots(data, &entries, probe)?;
    Ok(entries)
}

impl Record {
    /// 未决恢复或登记日志只允许由启动恢复流程处理。
    pub(crate) fn check_pending(&self, data: &Path) -> Result<()> {
        let dir = self.directory(data)?;
        for name in [crate::backup::PENDING, crate::libraries::JOURNAL] {
            let path = dir.join(name);
            paths::check_file_destination(&path)?;
            if path.try_exists().map_err(io)? {
                return Err(error(ErrorCode::Busy).with_detail("资料库仍有待恢复操作"));
            }
        }
        Ok(())
    }

    pub(crate) fn read_roots(
        &self,
        data: &Path,
        probe: &dyn VolumeProbe,
    ) -> Result<Vec<RegisteredRoot>> {
        let dir = self.directory(data)?;
        match paths::check_data_dir(&dir, None, probe)? {
            paths::DataPreflight::DatabaseFault { error, .. } => return Err(error),
            paths::DataPreflight::Verified(_) => {}
        }
        paths::inspect_source(&dir, |db| {
            crate::libraries::verify_binding(db, self)?;
            checked_roots(db, &dir, data, probe)
        })
    }
}

pub(super) fn current(
    root: &RegisteredRoot,
    mounted: &MountedVolumes,
    strict: bool,
) -> Result<Option<PathBuf>> {
    let mut volumes = mounted
        .volumes
        .iter()
        .filter(|v| v.serial == root.volume_serial);
    let Some(volume) = volumes.next() else {
        if strict {
            return Err(error(ErrorCode::LibraryOffline));
        }
        return Ok(None);
    };
    if volumes.next().is_some() {
        return Err(recovery("卷身份不唯一"));
    }
    let path = benzi_platform::volume_path(&volume.mount, &root.rel_path).map_err(platform)?;
    if strict && !path.is_dir() {
        return Err(error(ErrorCode::RootOffline));
    }
    Ok(Some(paths::resolve(&path).map_err(io)?))
}

pub(super) fn compare(
    left: &RegisteredRoot,
    right: &RegisteredRoot,
    mounted: &MountedVolumes,
    strict: bool,
) -> Result<()> {
    if left.volume_serial == right.volume_serial
        && paths::overlaps(Path::new(&left.rel_path), Path::new(&right.rel_path))
    {
        return Err(error(ErrorCode::PathNotAllowed));
    }
    let a = current(left, mounted, strict)?;
    let b = current(right, mounted, strict)?;
    if let (Some(a), Some(b)) = (a, b) {
        if paths::physical_overlap(&a, &b)? {
            return Err(error(ErrorCode::PathNotAllowed));
        }
    }
    Ok(())
}

impl Registry {
    /// 只读预检也覆盖其他库、已解除库及其保留根。此处不启动监控或写连接。
    pub(crate) fn preflight(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        let pending_new = crate::partition::preflight(data, self, probe)?;
        self.check_archives(data, probe)?;
        let mut previous = Vec::new();
        let selected = self.selected()?;
        let mut legacy = false;
        let managed = data.join(MANAGED);
        if managed.try_exists().map_err(io)? {
            let pending = load::<Creation>(&data.join(CREATE))?;
            let ids: HashSet<_> = self
                .libraries
                .iter()
                .chain(self.detached.iter().map(|d| &d.record))
                .chain(pending.iter().map(|op| &op.record))
                .filter(|r| r.layout == Layout::Managed)
                .map(|r| r.library_uid.as_str())
                .chain(pending_new.as_deref())
                .collect();
            for entry in fs::read_dir(managed).map_err(io)? {
                let entry = entry.map_err(io)?;
                if !entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| ids.contains(name))
                {
                    return Err(recovery("发现未登记的库目录"));
                }
                paths::check_directory(&entry.path())?;
            }
            // 目录已发布、登记仍在日志中的新库也可能携带错误的 WAL 归属。
            if let Some(op) = pending {
                if self.find(&op.record.library_uid).is_none()
                    && op.record.directory(data)?.try_exists().map_err(io)?
                    && !op.record.read_roots(data, probe)?.is_empty()
                {
                    return Err(recovery("新库已有未确认的根目录"));
                }
            }
        }
        for record in &self.libraries {
            let dir = record.directory(data)?;
            legacy |= record.layout == Layout::Legacy;
            if !dir.join("library.db").is_file() {
                return Err(recovery("已登记的库文件缺失"));
            }
            let entries = match paths::check_data_dir(&dir, None, probe)? {
                paths::DataPreflight::DatabaseFault { error, .. } => return Err(error),
                paths::DataPreflight::Verified(entries) => entries,
            };
            paths::check_registered_roots(data, &entries, probe)?;
            if Some(record) != selected
                && (dir.join(crate::backup::PENDING).try_exists().map_err(io)?
                    || dir
                        .join(crate::libraries::JOURNAL)
                        .try_exists()
                        .map_err(io)?)
            {
                return Err(recovery("其他资料库仍有待恢复操作"));
            }
            if Some(record) != selected
                || !dir
                    .join(crate::libraries::JOURNAL)
                    .try_exists()
                    .map_err(io)?
            {
                previous.extend(record.read_roots(data, probe)?);
            } else {
                // 在写入宿主锁或日志前，选中库也必须参加跨库根冲突检查。
                previous.extend(entries);
            }
        }
        for item in &self.detached {
            legacy |= item.record.layout == Layout::Legacy;
            paths::check_registered_roots(data, &item.roots, probe)?;
            let dir = item.record.directory(data)?;
            if dir.join("library.db").try_exists().map_err(io)?
                && item.record.read_roots(data, probe)? != item.roots
            {
                return Err(recovery("保留的根归属与原库不一致"));
            }
            if dir.join(crate::backup::PENDING).try_exists().map_err(io)?
                || dir
                    .join(crate::libraries::JOURNAL)
                    .try_exists()
                    .map_err(io)?
            {
                return Err(recovery("已解除的库仍有未决操作"));
            }
            previous.extend(item.roots.iter().cloned());
        }
        if !legacy && crate::libraries::has_legacy_assets(data)? {
            return Err(recovery("存在未登记的旧库资产"));
        }
        check_pairs(&previous, probe)
    }

    pub(super) fn other_roots(
        &self,
        uid: &str,
        mut resolve: impl FnMut(&Record) -> Result<Vec<RegisteredRoot>>,
    ) -> Result<Vec<RegisteredRoot>> {
        let mut roots = Vec::new();
        for record in &self.libraries {
            if record.library_uid != uid {
                roots.extend(resolve(record)?);
            }
        }
        for item in &self.detached {
            roots.extend(item.roots.iter().cloned());
        }
        Ok(roots)
    }

    pub(crate) fn verify_roots(
        &self,
        uid: &str,
        entries: &[RegisteredRoot],
        data: &Path,
        probe: &dyn VolumeProbe,
        strict: bool,
    ) -> Result<()> {
        let previous = self.other_roots(uid, |record| record.read_roots(data, probe))?;
        verify_ownership(entries, &previous, data, probe, strict)
    }
}

pub(super) fn verify_ownership(
    entries: &[RegisteredRoot],
    previous: &[RegisteredRoot],
    data: &Path,
    probe: &dyn VolumeProbe,
    strict: bool,
) -> Result<()> {
    paths::check_registered_roots(data, entries, probe)?;
    check_pairs(entries, probe)?;
    if previous.is_empty() || entries.is_empty() {
        return Ok(());
    }
    let mounted = probe.mounted_volumes().map_err(platform)?;
    for entry in entries {
        for root in previous {
            compare(root, entry, &mounted, strict)?;
        }
    }
    Ok(())
}

pub(super) fn protected_destinations(
    roots: Vec<RegisteredRoot>,
    catalog: &Catalog,
) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<_> = catalog.default_root.iter().cloned().collect();
    if roots.is_empty() {
        return Ok(paths);
    }
    let mounted = catalog.probe.mounted_volumes().map_err(platform)?;
    for root in roots {
        if let Some(path) = current(&root, &mounted, true)? {
            paths.push(path);
        }
        paths.push(root.path);
    }
    Ok(paths)
}

fn check_pairs(roots: &[RegisteredRoot], probe: &dyn VolumeProbe) -> Result<()> {
    if roots.len() < 2 {
        return Ok(());
    }
    let mounted = probe.mounted_volumes().map_err(platform)?;
    for (i, entry) in roots.iter().enumerate() {
        for root in &roots[..i] {
            compare(root, entry, &mounted, false)?;
        }
    }
    Ok(())
}
