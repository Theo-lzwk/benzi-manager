//! 全局登记只包含身份和受控布局。所有修改共用宿主数据锁与进程内写锁。
use crate::{
    error::{database, error, io},
    paths::{self, RegisteredRoot},
};
use benzi_core::{
    db::{registration, LibraryDb},
    error::ErrorCode,
    volumes::VolumeProbe,
};
use benzi_ipc::IpcError;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

mod manage;
mod ownership;
mod publication;
pub(crate) use ownership::checked_roots;
mod runtime;
pub(crate) use runtime::CatalogGuard;
use runtime::CatalogState;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, IpcError>;
const REGISTRY: &str = "registry.json";
const CREATE: &str = "create-library.json";
const MANAGED: &str = "libraries";

pub(crate) fn recovery(reason: &str) -> IpcError {
    error(ErrorCode::Database).with_detail(format!("请恢复资料库登记：{reason}"))
}

pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    paths::check_file_destination(path)?;
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| recovery("清单格式无效")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

pub(crate) fn write<T: Serialize + DeserializeOwned + Eq>(path: &Path, value: &T) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| error(ErrorCode::PathNotAllowed))?;
    paths::check_directory(parent)?;
    paths::check_file_destination(path)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(io)?;
    let mut bytes = serde_json::to_vec_pretty(value).map_err(|_| recovery("清单序列化失败"))?;
    bytes.push(b'\n');
    temp.write_all(&bytes).map_err(io)?;
    temp.as_file().sync_all().map_err(io)?;
    if load::<T>(temp.path())?.as_ref() != Some(value) {
        return Err(recovery("清单落盘校验失败"));
    }
    temp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}

/// 库预设只用于展示和初始化，不参与寻址。
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Preset {
    /// 本子。
    Doujin,
    /// 漫画。
    Manga,
    /// 电子书。
    Ebook,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Layout {
    Legacy,
    Managed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Record {
    pub(crate) library_uid: String,
    pub(crate) data_generation: u64,
    pub(crate) layout: Layout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation_folder: Option<String>,
    display_name: String,
    preset: Preset,
    icon: String,
    order: usize,
    theme: Option<String>,
}

impl Record {
    /// 运行对象只由持久身份、数据代次和布局决定，展示元数据允许在线变更。
    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        self.library_uid == other.library_uid
            && self.data_generation == other.data_generation
            && self.layout == other.layout
            && self.generation_folder == other.generation_folder
    }

    pub(crate) fn legacy(uid: String, generation: u64) -> Self {
        Self {
            library_uid: uid,
            data_generation: generation,
            layout: Layout::Legacy,
            generation_folder: None,
            display_name: "我的资料库".into(),
            preset: Preset::Doujin,
            icon: "book".into(),
            order: 0,
            theme: None,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.library_uid.len() != 32
            || !self
                .library_uid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || self
                .generation_folder
                .as_deref()
                .is_some_and(|s| !crate::partition::valid_id(s))
            || self.data_generation == 0
            || self.display_name.trim().is_empty()
            || self.icon.trim().is_empty()
        {
            return Err(recovery("身份、代次或展示字段无效"));
        }
        Ok(())
    }

    pub(crate) fn is_original_layout(&self) -> bool {
        self.layout == Layout::Legacy && self.generation_folder.is_none()
    }

    pub(crate) fn directory(&self, data: &Path) -> Result<PathBuf> {
        self.validate()?;
        let dir = if let Some(id) = &self.generation_folder {
            data.join("generations").join(id)
        } else {
            match self.layout {
                Layout::Legacy => data.to_path_buf(),
                Layout::Managed => data.join(MANAGED).join(&self.library_uid),
            }
        };
        paths::check_directory(&dir)?;
        Ok(dir)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum Startup {
    Last,
    Fixed(String),
    Choose,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Detached {
    record: Record,
    roots: Vec<RegisteredRoot>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Registry {
    format_version: u32,
    pub(crate) revision: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<publication::Archive>,
    // 备份恢复和代次切换均保留此值。独立授权库丢失时不可从业务库再接管。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remote_instance: Option<String>,
    startup: Startup,
    last_uid: Option<String>,
    libraries: Vec<Record>,
    detached: Vec<Detached>,
}

impl Registry {
    pub(crate) fn initial(first: Option<Record>) -> Self {
        Self {
            format_version: 1,
            revision: 1,
            history: vec![],
            remote_instance: None,
            startup: Startup::Last,
            last_uid: first.as_ref().map(|r| r.library_uid.clone()),
            libraries: first.into_iter().collect(),
            detached: vec![],
        }
    }

    fn validate(&self) -> Result<()> {
        let mut known = HashSet::new();
        let mut legacy = false;
        for r in self
            .libraries
            .iter()
            .chain(self.detached.iter().map(|d| &d.record))
        {
            r.validate()?;
            if !known.insert(&r.library_uid) || (r.layout == Layout::Legacy && legacy) {
                return Err(recovery("重复身份或布局"));
            }
            legacy |= r.layout == Layout::Legacy;
        }
        if self.format_version != 1
            || self.revision == 0
            || self
                .last_uid
                .as_ref()
                .is_some_and(|uid| self.find(uid).is_none())
        {
            return Err(recovery("版本或选择无效"));
        }
        self.validate_history()?;
        self.selected()?;
        Ok(())
    }

    pub(crate) fn load(data: &Path) -> Result<Option<Self>> {
        let value: Option<Self> = load(&data.join(REGISTRY))?;
        if let Some(index) = &value {
            index.validate()?;
        }
        Ok(value)
    }

    pub(crate) fn save(&self, data: &Path) -> Result<()> {
        self.validate()?;
        write(&data.join(REGISTRY), self)
    }

    pub(crate) fn registered(&self) -> &[Record] {
        &self.libraries
    }

    pub(crate) fn find(&self, uid: &str) -> Option<&Record> {
        self.libraries.iter().find(|r| r.library_uid == uid)
    }

    /// 旧共享和无前缀偏好仅归属仍在登记中的原库。
    pub(crate) fn legacy(&self) -> Option<&Record> {
        self.libraries.iter().find(|r| r.layout == Layout::Legacy)
    }

    fn check_selected_pending(&self, data: &Path) -> Result<()> {
        if let Some(record) = self.selected()? {
            record.check_pending(data)?;
        }
        Ok(())
    }

    pub(crate) fn selected(&self) -> Result<Option<&Record>> {
        let target = match &self.startup {
            Startup::Choose => return Ok(None),
            Startup::Last => self.last_uid.as_ref(),
            Startup::Fixed(uid) => Some(uid),
        };
        target
            .map(|uid| self.find(uid).ok_or_else(|| recovery("启动资料库无效")))
            .transpose()
    }

    fn advance(&mut self) -> Result<()> {
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| recovery("修订号溢出"))?;
        Ok(())
    }

    pub(crate) fn restored(&mut self, uid: &str, generation: u64, data: &Path) -> Result<()> {
        let r = self
            .libraries
            .iter_mut()
            .find(|r| r.library_uid == uid)
            .ok_or_else(|| recovery("恢复目标无效"))?;
        r.data_generation = generation;
        self.advance()?;
        self.save(data)
    }

    fn publish_create(&mut self, data: &Path, op: &Creation) -> Result<()> {
        if self.revision != op.revision || op.record.layout != Layout::Managed {
            return Err(recovery("创建记录已过期"));
        }
        let mut next = self.clone();
        if next.libraries.is_empty() {
            next.startup = Startup::Last;
            next.last_uid = Some(op.record.library_uid.clone());
        }
        next.libraries.push(op.record.clone());
        next.advance()?;
        next.save(data)?;
        *self = next;
        Ok(())
    }

    // 目录先完整发布，登记最后切换。只接受宿主已验证的空库。
    pub(crate) fn resume_create(&mut self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        let path = data.join(CREATE);
        let Some(op) = load::<Creation>(&path)? else {
            return Ok(());
        };
        let dir = op.record.directory(data)?;
        if op.record.layout != Layout::Managed
            || op.record.data_generation != 1
            || op.record.generation_folder.is_some()
        {
            return Err(recovery("创建日志无效"));
        }
        if dir.try_exists().map_err(io)? {
            if self.find(&op.record.library_uid) == Some(&op.record)
                && op.revision.checked_add(1) == Some(self.revision)
            {
                // 已发布，仅剩清理日志。
            } else {
                if !matches!(load(&dir.join("roots.json"))?,Some(paths::RootPaths::Registered(roots)|paths::RootPaths::Versioned{format_version:1,roots:Some(roots)}) if roots.is_empty())
                    || !op.record.read_roots(data, probe)?.is_empty()
                    || dir.join(crate::backup::PENDING).try_exists().map_err(io)?
                    || dir
                        .join(crate::libraries::JOURNAL)
                        .try_exists()
                        .map_err(io)?
                {
                    return Err(recovery("新库初始化未完成"));
                }
                self.publish_create(data, &op)?;
            }
        } else if self.revision != op.revision || self.find(&op.record.library_uid).is_some() {
            return Err(recovery("新库路径丢失"));
        }
        fs::remove_file(path).map_err(io)
    }
}

#[derive(Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Creation {
    revision: u64,
    record: Record,
}

/// 已取得数据目录锁的宿主。每个运行对象均保留此锁的引用。
pub struct Catalog {
    pub(crate) data: PathBuf,
    state: Mutex<CatalogState>,
    pub(crate) probe: Arc<dyn VolumeProbe>,
    _lock: File,
    pub(crate) default_root: Option<PathBuf>,
}

impl Catalog {
    pub(crate) fn new(
        data: PathBuf,
        index: Registry,
        probe: Arc<dyn VolumeProbe>,
        lock: File,
        default_root: Option<PathBuf>,
    ) -> Self {
        Self {
            data,
            state: Mutex::new(CatalogState::new(index)),
            probe,
            _lock: lock,
            default_root,
        }
    }

    /// 返回本次管理操作使用的登记修订号。
    pub fn revision(&self) -> Result<u64> {
        Ok(self.guard()?.revision)
    }

    /// 新库始终为空，UID 由数据库生成，显示名只保存在登记中。
    pub fn create(
        &self,
        revision: u64,
        display_name: String,
        preset: Preset,
        icon: String,
        theme: Option<String>,
    ) -> Result<String> {
        let mut index = self.guard()?;
        if index.revision != revision {
            return Err(error(ErrorCode::Conflict));
        }
        index.check_bindings()?;
        index.check_selected_pending(&self.data)?;
        if display_name.trim().is_empty() || icon.trim().is_empty() {
            return Err(error(ErrorCode::InvalidArgument));
        }
        let parent = self.data.join(MANAGED);
        paths::check_directory(&parent)?;
        fs::create_dir_all(&parent).map_err(io)?;
        paths::check_directory(&parent)?;
        let stage = tempfile::TempDir::new_in(&self.data).map_err(io)?;
        let db = LibraryDb::open(stage.path()).map_err(database)?;
        let uid = db.read(registration::identity).map_err(database)?;
        crate::libraries::set_generation(&db, 1)?;
        drop(db);
        paths::write_roots_file(stage.path(), &[])?;
        let record = Record {
            library_uid: uid.clone(),
            data_generation: 1,
            display_name,
            preset,
            icon,
            theme,
            order: index.libraries.len(),
            layout: Layout::Managed,
            generation_folder: None,
        };
        let target = record.directory(&self.data)?;
        if target.try_exists().map_err(io)?
            || index.find(&uid).is_some()
            || index.detached.iter().any(|d| d.record.library_uid == uid)
        {
            return Err(error(ErrorCode::AlreadyExists));
        }
        let op = Creation { revision, record };
        let path = self.data.join(CREATE);
        write(&path, &op)?;
        fs::rename(stage.path(), &target).map_err(io)?;
        index.publish_create(&self.data, &op)?;
        index.advance_bindings();
        fs::remove_file(path).map_err(io)?;
        Ok(uid)
    }

    /// 只允许已关闭的库解除登记。保留数据、布局及最后一次验证的根归属。
    pub fn detach(&self, revision: u64, uid: &str, confirmed: bool) -> Result<()> {
        let mut index = self.guard()?;
        if !confirmed {
            return Err(error(ErrorCode::InvalidArgument));
        }
        if revision != index.revision {
            return Err(error(ErrorCode::Conflict));
        }
        index.check_bindings()?;
        index.check_selected_pending(&self.data)?;
        if index.holds(uid) {
            return Err(error(ErrorCode::Busy));
        }
        let mut next = index.clone();
        let pos = next
            .libraries
            .iter()
            .position(|r| r.library_uid == uid)
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        let record = next.libraries.remove(pos);
        for (order, item) in next.libraries.iter_mut().enumerate() {
            item.order = order;
        }
        record.check_pending(&self.data)?;
        let roots = record.read_roots(&self.data, self.probe.as_ref())?;
        next.detached.push(Detached { record, roots });
        if next.last_uid.as_deref() == Some(uid) {
            next.last_uid = None;
        }
        if matches!(&next.startup, Startup::Fixed(fixed) if fixed == uid) {
            next.startup = Startup::Choose;
        }
        next.advance()?;
        next.save(&self.data)?;
        *index = next;
        index.advance_bindings();
        Ok(())
    }
}
