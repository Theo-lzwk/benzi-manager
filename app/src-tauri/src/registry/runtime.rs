//! 已打开库的 SQLite 写连接与拒写式预检互斥。根归属随登记一起保存在同一把锁内，
//! 不持有服务或连接，不回调运行池，也绝不从这里再取其他库的 roots_gate。
use super::*;
use std::ops::{Deref, DerefMut};

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Startup,
    Preparing,
    Open,
    Stopping,
}

struct Owner {
    record: Record,
    revision: u64,
    phase: Phase,
    roots: Vec<RegisteredRoot>,
}

pub(super) struct CatalogState {
    index: Registry,
    owners: HashMap<String, Owner>,
    backup_roots: Option<Vec<RegisteredRoot>>,
    #[cfg(test)]
    stats: (u64, u64),
}

impl CatalogState {
    pub(super) fn new(index: Registry) -> Self {
        let mut owners = HashMap::new();
        // 启动库已由 libraries::open 打开。只允许它跳过 reserve，发布前不能借用空的根列表。
        if let Ok(Some(record)) = index.selected() {
            owners.insert(
                record.library_uid.clone(),
                Owner {
                    record: record.clone(),
                    revision: index.revision,
                    phase: Phase::Startup,
                    roots: Vec::new(),
                },
            );
        }
        Self {
            index,
            owners,
            backup_roots: None,
            #[cfg(test)]
            stats: (0, 0),
        }
    }
}

/// 先取本库 roots_gate，再取此锁。内部只保存值，停止任务和启动/析构服务均在锁外。
pub(crate) struct CatalogGuard<'a> {
    catalog: &'a Catalog,
    state: MutexGuard<'a, CatalogState>,
}

impl Deref for CatalogGuard<'_> {
    type Target = Registry;

    fn deref(&self) -> &Registry {
        &self.state.index
    }
}

impl DerefMut for CatalogGuard<'_> {
    fn deref_mut(&mut self) -> &mut Registry {
        &mut self.state.index
    }
}

fn conflict() -> IpcError {
    error(ErrorCode::Conflict)
}

impl CatalogGuard<'_> {
    pub(super) fn holds(&self, uid: &str) -> bool {
        self.state.owners.contains_key(uid)
    }

    pub(super) fn check_bindings(&self) -> Result<()> {
        for owner in self.state.owners.values() {
            if self.revision != owner.revision
                || !self
                    .find(&owner.record.library_uid)
                    .is_some_and(|r| r.same_binding(&owner.record))
            {
                return Err(conflict());
            }
        }
        Ok(())
    }

    // 仅用于持锁复核过身份、且不改变任何运行中记录绑定的操作。
    pub(super) fn advance_bindings(&mut self) {
        let revision = self.revision;
        for owner in self.state.owners.values_mut() {
            owner.revision = revision;
        }
    }

    fn owner(&self, record: &Record) -> Result<&Owner> {
        self.state
            .owners
            .get(&record.library_uid)
            .filter(|owner| owner.record.same_binding(record))
            .ok_or_else(conflict)
    }

    // SQLite 保持写连接时同样复核布局和硬链接，不能因使用已核验的根就跳过文件保护。
    fn check_files(&self, record: &Record) -> Result<()> {
        let data = &self.catalog.data;
        record.check_pending(data)?;
        let dir = record.directory(data)?;
        paths::check_databases(&dir)?;
        if !dir.join("library.db").is_file() {
            return Err(recovery("运行中的资料库文件缺失"));
        }
        Ok(())
    }

    /// 冷库读取期间仅有占位和根快照，不能将其视为已经启动的写服务。
    pub(crate) fn check_reserved(&self, record: &Record, roots: &[RegisteredRoot]) -> Result<()> {
        self.check_bindings()?;
        let owner = self.owner(record)?;
        if owner.phase != Phase::Preparing || owner.roots != roots {
            return Err(conflict());
        }
        self.check_files(record)
    }

    /// 核对当前运行对象是否仍允许执行根变更或发布窗口选择。
    pub(crate) fn running(&self, record: &Record) -> Result<()> {
        self.check_bindings()?;
        if self.owner(record)?.phase != Phase::Open {
            return Err(error(ErrorCode::Busy));
        }
        self.check_files(record)
    }

    pub(crate) fn menu_roots(&self, record: &Record) -> Result<Vec<RegisteredRoot>> {
        self.running(record)?;
        Ok(self.owner(record)?.roots.clone())
    }

    // 登记锁与窗口锁内先持久化，再发布选择。失败时保留完整旧登记。
    pub(crate) fn save_choice(&mut self, record: &Record) -> Result<()> {
        self.running(record)?;
        self.check_selected_pending(&self.catalog.data)?;
        if self.last_uid.as_deref() == Some(&record.library_uid) {
            return Ok(());
        }
        let mut next = self.state.index.clone();
        next.last_uid = Some(record.library_uid.clone());
        self.publish_metadata(next)
    }

    pub(super) fn publish_metadata(&mut self, mut next: Registry) -> Result<()> {
        self.check_bindings()?;
        self.check_selected_pending(&self.catalog.data)?;
        next.advance()?;
        next.save(&self.catalog.data)?;
        self.state.index = next;
        self.advance_bindings();
        Ok(())
    }

    /// 仅供显式启用的索引副本使用。退出刷盘允许在停止中使用原来的根，
    /// 副本互斥锁保证验证之后到临时文件清理完毕之前，该根不能被解除。
    pub(crate) fn verify_copy_root(&self, record: &Record, path: &Path, flush: bool) -> Result<()> {
        self.check_bindings()?;
        let owner = self.owner(record)?;
        if owner.phase != Phase::Open && !(flush && owner.phase == Phase::Stopping) {
            return Err(error(ErrorCode::Busy));
        }
        self.check_files(record)?;
        paths::check_directory(path)?;
        let probe = self.catalog.probe.as_ref();
        let (_, rel) = benzi_platform::split_volume_path(path).map_err(crate::error::platform)?;
        let serial = probe
            .volume_of(path)
            .map_err(crate::error::platform)?
            .serial;
        let entry = owner
            .roots
            .iter()
            .find(|r| r.volume_serial == serial && r.rel_path == rel)
            .ok_or_else(conflict)?;
        let mounted = probe.mounted_volumes().map_err(crate::error::platform)?;
        let current = ownership::current(entry, &mounted, true)?.ok_or_else(conflict)?;
        if paths::identity(path).map_err(io)? != paths::identity(&current).map_err(io)? {
            return Err(conflict());
        }
        // 退出时其它库可能也在停止；其原归属仍保留到连接彻底关闭。
        let others = self.others(record, !flush)?;
        ownership::verify_ownership(
            std::slice::from_ref(entry),
            &others,
            &self.catalog.data,
            probe,
            true,
        )
    }

    fn others(&self, record: &Record, writing: bool) -> Result<Vec<RegisteredRoot>> {
        self.other_entries(&record.library_uid, writing)
    }

    pub(crate) fn verify_new_roots(&self, entries: &[RegisteredRoot]) -> Result<()> {
        self.check_bindings()?;
        ownership::verify_ownership(
            entries,
            &self.other_entries("", true)?,
            &self.catalog.data,
            self.catalog.probe.as_ref(),
            true,
        )
    }

    fn other_entries(&self, uid: &str, writing: bool) -> Result<Vec<RegisteredRoot>> {
        let catalog = self.catalog;
        self.other_roots(uid, |item| {
            let Some(owner) = self.state.owners.get(&item.library_uid) else {
                item.check_pending(&catalog.data)?;
                return item.read_roots(&catalog.data, catalog.probe.as_ref());
            };
            // 并行准备可比对已预检的根。预检后到实际发布前、停服到连接释放前禁止跨库写入。
            if owner.phase == Phase::Startup || (writing && owner.phase != Phase::Open) {
                return Err(error(ErrorCode::Busy));
            }
            self.check_files(item)?;
            paths::check_registered_roots(&catalog.data, &owner.roots, catalog.probe.as_ref())?;
            Ok(owner.roots.clone())
        })
    }

    /// 根增删与数据库事务、清单同步同锁。仅在写事务成功返回后更新此快照。
    pub(crate) fn roots_mut(&mut self, record: &Record) -> Result<&mut Vec<RegisteredRoot>> {
        self.running(record)?;
        self.state
            .owners
            .get_mut(&record.library_uid)
            .map(|owner| &mut owner.roots)
            .ok_or_else(conflict)
    }

    /// 新增根或恢复根目录时核对当前运行对象和其他库。
    pub(crate) fn verify_assignment(
        &self,
        record: &Record,
        roots: &[RegisteredRoot],
    ) -> Result<()> {
        self.running(record)?;
        self.verify_others(record, roots, true)
    }

    fn verify_others(
        &self,
        record: &Record,
        roots: &[RegisteredRoot],
        writing: bool,
    ) -> Result<()> {
        let others = self.others(record, writing)?;
        ownership::verify_ownership(
            roots,
            &others,
            &self.catalog.data,
            self.catalog.probe.as_ref(),
            writing,
        )
    }

    /// 持锁至目标文件落盘，保护默认目录、未打开库、已打开库和解除登记后的保留根。
    pub(crate) fn protected_roots(&self, record: &Record) -> Result<Vec<PathBuf>> {
        self.running(record)?;
        let mut roots = self.others(record, true)?;
        if let Some(reserved) = &self.state.backup_roots {
            roots.extend_from_slice(reserved);
        }
        ownership::protected_destinations(roots, self.catalog)
    }
}

/// 创建备份前预留即将恢复的根。只在登记锁外释放，成功签发的预留持续到进程退出。
pub(crate) struct Reservation<'a> {
    catalog: &'a Catalog,
    committed: bool,
}

impl Reservation<'_> {
    pub(crate) fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if !self.committed {
            if let Ok(mut state) = self.catalog.state.lock() {
                state.backup_roots = None;
            }
        }
    }
}

impl Catalog {
    pub(crate) fn reserve_backup_roots(
        &self,
        entries: &[RegisteredRoot],
    ) -> Result<Reservation<'_>> {
        let mut guard = self.guard()?;
        guard.check_bindings()?;
        if guard.state.backup_roots.is_some() {
            return Err(error(ErrorCode::Busy));
        }
        paths::check_registered_roots(&self.data, entries, self.probe.as_ref())?;
        guard.state.backup_roots = Some(entries.to_vec());
        Ok(Reservation {
            catalog: self,
            committed: false,
        })
    }

    /// 在同一把锁内核对磁盘登记与活动根快照，待发布的创建操作一律阻断。
    pub(crate) fn guard(&self) -> Result<CatalogGuard<'_>> {
        #[cfg(test)]
        let start = std::time::Instant::now();
        let state = self.state.lock().map_err(|_| error(ErrorCode::Internal))?;
        #[cfg(test)]
        let state = {
            let mut state = state;
            state.stats.0 += 1;
            state.stats.1 += start.elapsed().as_nanos() as u64;
            state
        };
        let creating = self.data.join(CREATE);
        paths::check_file_destination(&creating)?;
        if Registry::load(&self.data)?.as_ref() != Some(&state.index)
            || creating.try_exists().map_err(io)?
        {
            return Err(conflict());
        }
        Ok(CatalogGuard {
            catalog: self,
            state,
        })
    }

    /// 当前宿主登记读盘次数及累计锁等待纳秒，采样不触发额外读盘。
    #[cfg(test)]
    pub(crate) fn guard_stats(&self) -> (u64, u64) {
        self.state.lock().unwrap().stats
    }

    /// 冷开先做拒写预检并占位。后续打开连接、构造服务不持有登记锁。
    pub(crate) fn reserve(&self, uid: &str) -> Result<(Record, Vec<RegisteredRoot>)> {
        let mut guard = self.guard()?;
        guard.check_bindings()?;
        if guard.holds(uid) {
            return Err(error(ErrorCode::Busy));
        }
        let record = guard
            .find(uid)
            .cloned()
            .ok_or_else(|| error(ErrorCode::NotFound))?;
        record.check_pending(&self.data)?;
        let roots = record.read_roots(&self.data, self.probe.as_ref())?;
        guard.verify_others(&record, &roots, false)?;
        let revision = guard.revision;
        guard.state.owners.insert(
            uid.to_owned(),
            Owner {
                record: record.clone(),
                revision,
                phase: Phase::Preparing,
                roots: roots.clone(),
            },
        );
        Ok((record, roots))
    }

    /// 只接收实际打开连接后复核过的身份、代次与根，不能替换已运行的对象。
    pub(crate) fn publish(&self, record: &Record, entries: &[RegisteredRoot]) -> Result<()> {
        let mut guard = self.guard()?;
        guard.check_bindings()?;
        let owner = guard.owner(record)?;
        match owner.phase {
            Phase::Startup => {}
            Phase::Preparing if owner.roots == entries => {}
            _ => return Err(conflict()),
        }
        guard.check_files(record)?;
        guard.verify_others(record, entries, false)?;
        let owner = guard
            .state
            .owners
            .get_mut(&record.library_uid)
            .ok_or_else(conflict)?;
        owner.roots = entries.to_vec();
        owner.phase = Phase::Open;
        Ok(())
    }

    /// 释放条件由运行池核验，登记继续占位直到最后的连接关闭。
    pub(crate) fn stopping(&self, record: &Record) -> Result<()> {
        let mut guard = self.guard()?;
        if guard.owner(record)?.phase != Phase::Open {
            return Err(conflict());
        }
        guard
            .state
            .owners
            .get_mut(&record.library_uid)
            .ok_or_else(conflict)?
            .phase = Phase::Stopping;
        Ok(())
    }

    /// 准备失败和正常停服都在关闭连接后执行，登记文件异常也要允许释放失败占位。
    pub(crate) fn released(&self, record: &Record) {
        if let Ok(mut state) = self.state.lock() {
            if state
                .owners
                .get(&record.library_uid)
                .is_some_and(|owner| owner.record.same_binding(record))
            {
                state.owners.remove(&record.library_uid);
            }
        }
    }
}
