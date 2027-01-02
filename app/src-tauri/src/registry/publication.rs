//! 原 UID 仍拥有原库逻辑角色，但切代后只打开新目录。历史布局永远不参加选库。
use super::*;
use benzi_core::db::{
    partition::{Binding, Candidate},
    registration::Inspection,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Archive {
    operation_id: String,
    retired: Option<Record>,
    snapshot: Option<Inspection>,
    snapshot_revision: Option<String>,
    added: Option<String>,
    revision: u64,
}

impl Registry {
    pub(crate) fn binding(&self, uid: &str) -> Result<Binding> {
        let record = self.find(uid).ok_or_else(|| recovery("资料库已解除登记"))?;
        Ok(Binding {
            uid: uid.into(),
            generation: record.data_generation,
            registry_revision: self.revision,
        })
    }

    fn records(&self) -> impl Iterator<Item = &Record> {
        self.libraries
            .iter()
            .chain(self.detached.iter().map(|item| &item.record))
    }

    pub(super) fn validate_history(&self) -> Result<()> {
        let mut prior = 0;
        let mut ids = HashSet::new();
        let mut generations = HashMap::new();
        let invalid = || recovery("退役记录与当前登记不一致");
        for item in &self.history {
            if !crate::partition::valid_id(&item.operation_id)
                || !ids.insert(&item.operation_id)
                || item.revision <= prior
                || item.revision > self.revision
                || (item.added.is_none() && item.retired.is_none())
                || item.retired.is_some() != item.snapshot.is_some()
                || item.snapshot.is_some() != item.snapshot_revision.is_some()
                || item
                    .snapshot_revision
                    .as_deref()
                    .is_some_and(|revision| !crate::partition::valid_id(revision))
            {
                return Err(invalid());
            }
            prior = item.revision;
            if let Some(uid) = &item.added {
                if !self
                    .records()
                    .any(|r| r.library_uid == *uid && r.layout == Layout::Managed)
                    || generations.contains_key(uid)
                {
                    return Err(invalid());
                }
                generations.insert(uid, None);
            }
            if let Some(record) = &item.retired {
                record.validate()?;
                let active = self
                    .records()
                    .find(|r| r.library_uid == record.library_uid && r.layout == record.layout)
                    .ok_or_else(invalid)?;
                if active.data_generation <= record.data_generation
                    || item.snapshot.as_ref().and_then(|s| s.uid.as_ref())
                        != Some(&record.library_uid)
                    || generations
                        .insert(
                            &record.library_uid,
                            Some((&item.operation_id, record.data_generation)),
                        )
                        .flatten()
                        .map(|(id, _)| id)
                        != record.generation_folder.as_ref()
                {
                    return Err(invalid());
                }
            }
        }
        for r in self.records() {
            if generations
                .get(&r.library_uid)
                .copied()
                .flatten()
                .map(|(id, _)| id)
                != r.generation_folder.as_ref()
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// 未登记的目录可能来自丢失登记或外部重定向。只承认当前、历史和已核验的安装阶段。
    pub(crate) fn check_generations(&self, data: &Path, pending: Option<&str>) -> Result<()> {
        let root = data.join("generations");
        paths::check_directory(&root)?;
        if !root.try_exists().map_err(io)? {
            return Ok(());
        }
        let mut known: HashSet<_> = self
            .history
            .iter()
            .filter(|item| item.retired.is_some())
            .map(|item| item.operation_id.as_str())
            .collect();
        known.extend(pending);
        for entry in fs::read_dir(root).map_err(io)? {
            let entry = entry.map_err(io)?;
            if !entry
                .file_name()
                .to_str()
                .is_some_and(|id| known.contains(id))
            {
                return Err(recovery("发现未登记的代次目录"));
            }
            paths::check_directory(&entry.path())?;
        }
        Ok(())
    }

    pub(crate) fn check_archives(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        for entry in &self.history {
            let dir = data
                .join(crate::partition::OPERATIONS)
                .join(&entry.operation_id);
            paths::check_directory(&dir)?;
            if !dir.is_dir() {
                return Err(recovery("内部操作目录已丢失"));
            }
            if let (Some(record), Some(snapshot)) = (&entry.retired, &entry.snapshot) {
                record.check_pending(data)?;
                record.read_roots(data, probe)?;
                // 签发时已核对完整内容与结构。正常启动只流式比较原始字节，不重复遍历各业务表。
                if crate::partition::snapshot_revision(&dir, snapshot)?
                    != entry
                        .snapshot_revision
                        .as_deref()
                        .ok_or_else(|| recovery("归档缺少快照摘要"))?
                {
                    return Err(recovery("归档回滚快照已变化"));
                }
            }
        }
        Ok(())
    }

    // 在独占锁下升级以前保存的清单，并重建根事务中断后的标记。
    pub(crate) fn protect_layouts(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        if !self.records().any(|r| r.layout == Layout::Legacy) {
            paths::write_roots_file(data, &[])?;
        }
        for r in self
            .records()
            .chain(self.history.iter().filter_map(|h| h.retired.as_ref()))
        {
            let dir = r.directory(data)?;
            if !dir.join("library.db").is_file() || dir.join(crate::libraries::JOURNAL).is_file() {
                continue;
            }
            if matches!(
                load(&dir.join("roots.json"))?,
                Some(paths::RootPaths::Versioned {
                    format_version: 1,
                    roots: Some(_)
                })
            ) {
                continue;
            }
            paths::write_roots_file(&dir, &r.read_roots(data, probe)?)?;
        }
        Ok(())
    }

    pub(crate) fn successor(
        &self,
        id: &str,
        source: Option<(&Candidate, &Inspection, &str)>,
        added: Option<(&Candidate, &str)>,
    ) -> Result<Self> {
        let mut next = self.clone();
        next.advance()?;
        let mut archive = Archive {
            operation_id: id.to_owned(),
            revision: next.revision,
            retired: None,
            snapshot: None,
            snapshot_revision: None,
            added: None,
        };
        if let Some((candidate, snapshot, revision)) = source {
            archive.snapshot_revision = Some(revision.to_owned());
            let record = next
                .libraries
                .iter_mut()
                .find(|r| r.library_uid == candidate.uid)
                .ok_or_else(|| recovery("替换目标未登记"))?;
            if record.data_generation.checked_add(1) != Some(candidate.generation) {
                return Err(recovery("替换代次无效"));
            }
            archive.retired = Some(record.clone());
            archive.snapshot = Some(snapshot.clone());
            record.data_generation = candidate.generation;
            record.generation_folder = Some(id.to_owned());
        }
        if let Some((candidate, name)) = added {
            if candidate.generation != 1 {
                return Err(recovery("新库代次无效"));
            }
            let uid = candidate.uid.clone();
            if next.libraries.is_empty() {
                next.startup = Startup::Last;
                next.last_uid = Some(uid.clone());
            }
            archive.added = Some(uid.clone());
            next.libraries.push(Record {
                layout: Layout::Managed,
                generation_folder: None,
                library_uid: uid,
                data_generation: 1,
                display_name: name.to_owned(),
                preset: Preset::Doujin,
                icon: "book".into(),
                theme: None,
                order: next.libraries.len(),
            });
        }
        next.history.push(archive);
        next.validate()?;
        Ok(next)
    }

    pub(crate) fn require_idle(&self, data: &Path) -> Result<()> {
        for path in [
            CREATE,
            crate::remote::REVOKING,
            crate::libraries::JOURNAL,
            crate::backup::PENDING,
        ] {
            paths::check_file_destination(&data.join(path))?;
            if data.join(path).try_exists().map_err(io)? {
                return Err(recovery("请先完成原有恢复或撤销共享"));
            }
        }
        for record in self.records() {
            record.check_pending(data)?;
        }
        Ok(())
    }

    pub(crate) fn require_online(
        &self,
        record: &Record,
        data: &Path,
        probe: &dyn VolumeProbe,
    ) -> Result<()> {
        let entries = record.read_roots(data, probe)?;
        self.verify_roots(&record.library_uid, &entries, data, probe, true)?;
        let mounted = probe.mounted_volumes().map_err(crate::error::platform)?;
        for entry in entries {
            let path = ownership::current(&entry, &mounted, true)?
                .ok_or_else(|| error(ErrorCode::RootOffline))?;
            paths::check_directory(&path)?;
            paths::listable(&path).map_err(io)?;
        }
        Ok(())
    }
}
