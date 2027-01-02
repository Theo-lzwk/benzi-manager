//! 一次读出允许的版本，释放读连接后才检查挂载和文件。仅在桌面有普通搜索词时运行。
use super::{
    budget::{self, Budget},
    DesktopIndex, Fields, Observed, CHANGED,
};
use crate::{
    db::{registration, repo::VolumeId, LibraryDb},
    error::DbError,
    local_import,
    local_metadata::{self, FileStamp, Mode, Rules, Version},
    online::Dictionary,
    watch::{WatchBatch, WatchScope},
};
use rusqlite::{params, Connection};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

const PROBES: usize = 16;
const INTERVAL_PROBES: usize = 128;
const VERIFY: Duration = Duration::from_secs(3);
const SWEEP: Duration = Duration::from_secs(60);
const RECHECK_MOUNTS: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Changes {
    roots: BTreeSet<i64>,
    dirs: BTreeSet<(i64, String)>,
    pub(super) volumes: BTreeSet<VolumeId>,
    all: bool,
}

impl Changes {
    fn is_empty(&self) -> bool {
        !self.all && self.roots.is_empty() && self.dirs.is_empty() && self.volumes.is_empty()
    }

    pub(super) fn add(&mut self, batch: &WatchBatch) {
        if self.roots.len() + self.dirs.len() >= 256 {
            self.all = true;
        } else if let WatchScope::Directories(dirs) = &batch.scope {
            for path in dirs {
                if self.dirs.len() >= 256 || path.len() > 4096 {
                    self.roots.insert(batch.root_id.0);
                    break;
                }
                self.dirs.insert((batch.root_id.0, path.clone()));
            }
        } else {
            self.roots.insert(batch.root_id.0);
        }
    }
    fn touches(&self, v: &Version) -> bool {
        self.all
            || self.roots.contains(&v.root_id)
            || self.dirs.iter().any(|(root, dir)| {
                *root == v.root_id
                    && (dir.is_empty()
                        || v.source
                            .edition_rel_path
                            .strip_prefix(dir.as_str())
                            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/')))
            })
    }

    // 目录本身有定点通知时，旁文件可能是保留原大小和修改时间的替换。
    // 通知只到压缩包父目录，不能据此打开其中的所有包。
    fn edited_folder(&self, v: &Version) -> bool {
        v.source.format == crate::db::repo::editions::EditionFormat::Folder
            && self
                .dirs
                .iter()
                .any(|(root, dir)| *root == v.root_id && *dir == v.source.edition_rel_path)
    }
}

#[derive(PartialEq, Eq)]
struct Mount {
    volume: PathBuf,
    root: PathBuf,
}

#[derive(PartialEq, Eq)]
pub(super) struct Source {
    pub(super) work: i64,
    version: Version,
    size: i64,
    mtime: i64,
    fingerprint: Option<[u8; 16]>,
    algorithm: Option<i64>,
}

impl Source {
    // 大库首建可能持续很久。每次真正打开源文件之前，另取短快照核实本库及此版本。
    fn permitted(&self, db: &LibraryDb, plan: &Plan) -> Result<bool, DbError> {
        let v = &self.version;
        db.read(|c| {
            Ok(c.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM local_options o, editions e
             JOIN roots r ON r.id=e.root_id JOIN volumes vol ON vol.id=r.volume_id
             WHERE o.singleton=1 AND o.enabled=1 AND o.uid=?1 AND o.revision=?2
             AND e.id=?3 AND e.work_id=?4 AND e.status='ok' AND r.enabled=1
             AND r.id=?5 AND r.volume_id=?6 AND vol.serial=?7 AND r.rel_path=?8 AND e.rel_path=?9
             AND e.format=?10 AND e.page_count=?11 AND e.size_bytes=?12 AND e.mtime_ns=?13
             AND e.fp IS ?14 AND e.fp_algo IS ?15)",
            )?
            .query_row(
                params![
                    plan.uid,
                    plan.revision,
                    v.id,
                    self.work,
                    v.root_id,
                    v.source.volume_id,
                    v.serial,
                    v.source.root_rel_path,
                    v.source.edition_rel_path,
                    v.source.format,
                    v.pages,
                    self.size,
                    self.mtime,
                    self.fingerprint,
                    self.algorithm
                ],
                |r| r.get(0),
            )?)
        })
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Plan {
    // None 表示仅版本表已超额。只保留库、授权和读代次，不保留半份路径或版本身份。
    storage: Option<usize>,
    uid: String,
    pub(super) revision: i64,
    pub(super) rules: Option<Rules>,
    pub(super) files: Vec<Source>,
    roots: BTreeMap<i64, usize>,
}

impl Plan {
    pub(super) fn has_sources_or_limit(&self) -> bool {
        self.storage != Some(0)
    }

    pub(super) fn load(c: &Connection, mut budget: Budget) -> Result<Self, DbError> {
        let rules = local_import::reading_rules(c)?.filter(|r| {
            [
                r.author,
                r.circle,
                r.ip,
                r.character,
                r.language,
                r.content,
                r.attribute,
            ]
            .iter()
            .any(|mode| *mode != Mode::Skip)
        });
        let mut result = Self {
            storage: Some(0),
            uid: registration::identity(c)?,
            revision: local_import::options_revision(c)?,
            rules,
            files: vec![],
            roots: BTreeMap::new(),
        };
        let Some(rules) = &result.rules else {
            return Ok(result);
        };
        let mut stmt=c.prepare_cached(
            "SELECT e.id,e.root_id,v.serial,r.volume_id,r.rel_path,e.rel_path,e.format,e.page_count,
             1,e.size_bytes,e.mtime_ns,e.work_id,e.fp,e.fp_algo FROM editions e JOIN roots r ON r.id=e.root_id
             JOIN volumes v ON v.id=r.volume_id
             WHERE r.enabled=1 AND e.status='ok' AND (?1 OR e.format='folder') ORDER BY e.work_id,e.id")?;
        let mut rows = stmt.query([rules.archives])?;
        budget.reset();
        while let Some(row) = rows.next()? {
            let version = Version::from_row(row)?;
            // 计划的路径、版本向量、文件槽及重排期间临时的按版本查找表。
            let fixed =
                2 * std::mem::size_of::<Source>() + 2 * std::mem::size_of::<Option<Parsed>>() + 128;
            let bytes = fixed
                .saturating_add(version.source.root_rel_path.len())
                .saturating_add(version.source.edition_rel_path.len());
            if budget.charge(bytes).is_err() {
                // 和普通计划一起按读代次缓存失败，后续按键无需反复构造过大的版本表。
                result.storage = None;
                result.files = Vec::new();
                result.roots.clear();
                return Ok(result);
            }
            result
                .roots
                .entry(version.root_id)
                .or_insert(result.files.len());
            result.files.push(Source {
                work: row.get(11)?,
                version,
                size: row.get(9)?,
                mtime: row.get(10)?,
                fingerprint: row.get(12)?,
                algorithm: row.get(13)?,
            });
        }
        result.storage = Some(budget.used());
        Ok(result)
    }

    fn mounts(
        &self,
        mounted: &impl Fn() -> Option<Vec<(u32, PathBuf)>>,
    ) -> Result<BTreeMap<i64, Mount>, DbError> {
        if self.roots.is_empty() {
            return Ok(BTreeMap::new());
        }
        let volumes = mounted().ok_or(DbError::Conflict(DesktopIndex::MOUNTS_MESSAGE))?;
        Ok(self
            .roots
            .iter()
            .filter_map(|(&root, &index)| {
                let version = &self.files[index].version;
                let mut candidates = volumes
                    .iter()
                    .filter(|(serial, _)| *serial == version.serial);
                let (_, mount) = candidates.next()?;
                if candidates.next().is_some() {
                    return None;
                }
                Some((
                    root,
                    Mount {
                        volume: mount.clone(),
                        root: local_metadata::root_available(version, mount)?,
                    },
                ))
            })
            .collect())
    }
}

pub(super) struct Parsed {
    stamp: FileStamp,
    pub(super) status: &'static str,
    pub(super) gallery: Option<i64>,
    pub(super) raw: Box<[Arc<str>]>,
}

impl Parsed {
    fn heap_bytes(&self) -> usize {
        self.stamp
            .heap_bytes()
            .saturating_add(std::mem::size_of_val(self.raw.as_ref()))
            .saturating_add(16)
    }
}

// Arc 的头、分配器和共享哈希表的键与空桶。词内容只算一次，每版的关联另算。
fn word_bytes(word: &str) -> usize {
    word.len().saturating_add(80)
}

#[derive(Default)]
pub(super) struct Cache {
    pub(super) plan: Option<Observed<Plan>>,
    active: Option<Arc<Plan>>,
    files: Vec<Option<Parsed>>,
    mounts: BTreeMap<i64, Mount>,
    // 只有缓存持强引用。正在执行 SQL 的查询可据此发现无卷事件的挂载替换或丢弃。
    pub(super) mount_snapshot: Arc<()>,
    words: HashSet<Arc<str>>,
    pub(super) budget: Budget,
    over_limit: Option<Weak<Plan>>,
    retired: Vec<Weak<Fields>>,
    cursor: usize,
    checked: Option<Instant>,
    last_interval: Option<Instant>,
    pub(super) fields: Option<Observed<Fields>>,
    #[cfg(test)]
    plan_loads: usize,
    #[cfg(test)]
    pub(super) reads: usize,
    #[cfg(test)]
    pub(super) probes: usize,
}

impl Cache {
    pub(super) fn observe_plan(
        &mut self,
        c: &Connection,
        epoch: &Arc<()>,
    ) -> Result<Arc<Plan>, DbError> {
        Observed::get(&mut self.plan, epoch, || {
            #[cfg(test)]
            {
                self.plan_loads += 1;
            }
            Plan::load(c, self.budget)
        })
    }

    fn retire(fields: &mut Option<Observed<Fields>>, retired: &mut Vec<Weak<Fields>>) {
        retired.retain(|old| old.strong_count() > 0);
        if let Some(old) = fields.take() {
            if Arc::strong_count(&old.value) > 1 {
                retired.push(Arc::downgrade(&old.value));
            }
        }
    }

    pub(super) fn failed(&mut self, plan: &Arc<Plan>, err: &DbError) {
        self.over_limit = budget::is_exceeded(err).then(|| Arc::downgrade(plan));
        self.mount_snapshot = Arc::new(());
        self.files = Vec::new();
        self.words = HashSet::new();
        self.budget.reset();
        self.mounts.clear();
        self.active = None;
        Self::retire(&mut self.fields, &mut self.retired);
        self.checked = None;
        self.last_interval = None;
    }

    // 同一 DB 的版本变动只重读新增或变化项。移除或禁用立即去掉，不借用同号作品。
    fn align(&mut self, plan: &Arc<Plan>, mounts: BTreeMap<i64, Mount>) -> Result<(), DbError> {
        if self.active.as_ref().is_some_and(|p| Arc::ptr_eq(p, plan)) && mounts == self.mounts {
            return Ok(());
        }
        self.budget.reset();
        self.budget
            .charge(plan.storage.ok_or_else(budget::exceeded)?)?;
        for mount in mounts.values() {
            self.budget.charge(mount.volume.capacity())?;
            self.budget.charge(mount.root.capacity())?;
            self.budget.charge(128)?;
        }
        if mounts != self.mounts {
            self.mount_snapshot = Arc::new(());
        }
        let mut prior = HashMap::new();
        // 每次开关、规则或映射修改都增加 revision。相同规则只前进一步时不可能经历
        // 关闭再开启。跳过多步则不能证明授权连续，哪怕时间戳相同也重新取证一次。
        if let Some(old) = self.active.as_ref().filter(|old| {
            old.uid == plan.uid
                && old.rules == plan.rules
                && (old.revision == plan.revision
                    || old.revision.checked_add(1) == Some(plan.revision))
        }) {
            for (file, seen) in old.files.iter().zip(self.files.drain(..)) {
                if let Some(seen) = seen {
                    prior.insert(file.version.id, (file, seen));
                }
            }
        } else {
            self.checked = None;
            self.mount_snapshot = Arc::new(());
        }
        self.files = plan
            .files
            .iter()
            .map(|file| {
                let v = &file.version;
                let (source, seen) = prior.remove(&v.id)?;
                if source != file || mounts.get(&v.root_id)? != self.mounts.get(&v.root_id)? {
                    return None;
                }
                Some(seen)
            })
            .collect();
        drop(prior);
        self.words.retain(|w| Arc::strong_count(w) > 1);
        self.words.shrink_to_fit();
        for word in &self.words {
            self.budget.charge(word_bytes(word))?;
        }
        for seen in self.files.iter().flatten() {
            self.budget.charge(seen.heap_bytes())?;
        }
        self.mounts = mounts;
        self.active = Some(plan.clone());
        self.cursor %= self.files.len().max(1);
        Self::retire(&mut self.fields, &mut self.retired);
        Ok(())
    }

    pub(super) fn refresh(
        &mut self,
        db: &LibraryDb,
        plan: &Arc<Plan>,
        changes: Changes,
        mounted: &impl Fn() -> Option<Vec<(u32, PathBuf)>>,
        serial_of: &impl Fn(&Path) -> Option<u32>,
        check: &impl Fn() -> Result<(), DbError>,
    ) -> Result<(), DbError> {
        check()?;
        // 超限时不保留半份命中，也不为每次按键重扫来源。设置、计划或监视变化可重新尝试。
        if changes.is_empty()
            && self
                .over_limit
                .take()
                .is_some_and(|p| p.ptr_eq(&Arc::downgrade(plan)))
        {
            return Err(budget::exceeded());
        }
        self.over_limit = None;
        self.align(plan, plan.mounts(mounted)?)?;
        check()?;
        let Some(rules) = &plan.rules else {
            return Ok(());
        };
        let len = self.files.len();
        if len == 0 {
            return Ok(());
        }
        // 已有根监视的静默期内轮换少量状态探针。定期补查丢通知，不重复遍历包内或目录内条目。
        // 只在整轮成功后恢复时间。中断或迟到时即使已取走变化通知，下次也会补查。
        let checked = self.checked.take();
        let full = changes.all || checked.is_none_or(|time| time.elapsed() >= SWEEP);
        let budget = if self
            .last_interval
            .is_none_or(|time| time.elapsed() >= VERIFY)
        {
            self.last_interval = Some(Instant::now());
            INTERVAL_PROBES
        } else {
            PROBES
        };
        let mut read = false;
        let mut verified = Instant::now();
        for (i, source) in plan.files.iter().enumerate() {
            let version = &source.version;
            let Some(mount) = self.mounts.get(&version.root_id) else {
                continue;
            };
            let slot = &mut self.files[i];
            let remounted = changes.volumes.contains(&version.source.volume_id);
            let probe = full
                || remounted
                || (i + len - self.cursor) % len < budget
                || changes.touches(version);
            if slot.is_some() && !probe {
                continue;
            }
            check()?;
            // 状态核验也可能持续很久，即使没有卷事件也要重新核挂载和根。
            if verified.elapsed() >= RECHECK_MOUNTS {
                if plan.mounts(mounted)? != self.mounts {
                    return Err(CHANGED);
                }
                check()?;
                verified = Instant::now();
            }
            #[cfg(test)]
            {
                self.probes += 1;
            }
            if !remounted
                && !changes.edited_folder(version)
                && slot
                    .as_ref()
                    .is_some_and(|entry| entry.stamp.current(version, &mount.root))
            {
                continue;
            }
            // 同导入发现的 Mounts::resolve，每次复用盘符读取元数据前核对实际卷。
            // 后台监视可能漏报，不能仅依赖开始和结束两次枚举。
            check()?;
            if serial_of(&mount.volume) != Some(version.serial) || !source.permitted(db, plan)? {
                return Err(CHANGED);
            }
            check()?;
            read = true;
            Self::retire(&mut self.fields, &mut self.retired);
            if let Some(old) = slot.take() {
                self.budget.release(old.heap_bytes());
                for word in old.raw.iter() {
                    if Arc::strong_count(word) == 2 && self.words.remove(word) {
                        self.budget.release(word_bytes(word));
                    }
                }
            }
            #[cfg(test)]
            {
                self.reads += 1;
            }
            let mut stamp = FileStamp::default();
            let evidence = local_metadata::inspect_version(
                version,
                rules,
                || Some(mount.volume.clone()),
                None,
                Some(&mut stamp),
            );
            check()?;
            // 暂时无法读取的版本不沿用旧结果，等通知或轮转再试，避免大量坏路径每键重试。
            if evidence.reason == "read_error" {
                stamp = FileStamp::default();
            }
            // 仅保留冲突所需的状态、编号及共享原词。单版已有 512 项和长度限制。
            let status = match evidence.status.as_str() {
                "ok" => "ok",
                "conflict" => "conflict",
                _ => "skipped",
            };
            let mut raw = Vec::with_capacity(evidence.raw_tags.len());
            for value in evidence.raw_tags {
                if let Some(word) = self.words.get(value.as_str()) {
                    raw.push(word.clone());
                    continue;
                }
                self.budget.charge(word_bytes(&value))?;
                let word: Arc<str> = value.into();
                self.words.insert(word.clone());
                raw.push(word);
            }
            let seen = Parsed {
                stamp,
                status,
                gallery: evidence.gallery_id,
                raw: raw.into_boxed_slice(),
            };
            self.budget.charge(seen.heap_bytes())?;
            *slot = Some(seen);
        }
        self.cursor = (self.cursor + budget) % len;
        if read && self.words.capacity() > self.words.len().saturating_mul(4) {
            self.words.shrink_to_fit();
        }
        check()?;
        if read && plan.mounts(mounted)? != self.mounts {
            return Err(CHANGED);
        }
        check()?;
        self.checked = if full { Some(Instant::now()) } else { checked };
        Ok(())
    }

    pub(super) fn fields(
        &mut self,
        conn: &Connection,
        plan: &Plan,
        epoch: &Arc<()>,
        dict: &Dictionary,
        stopping: &impl Fn() -> bool,
    ) -> Result<Arc<Fields>, DbError> {
        if let Some(known) = self.fields.as_ref().filter(|f| f.knows(epoch)) {
            return Ok(known.value.clone());
        }
        Self::retire(&mut self.fields, &mut self.retired);
        // 读事务持有上一份字段时将其计入本次估算。旧查询结束即可重试，不记为永久超限。
        let mut available = self.budget;
        let pinned = !self.retired.is_empty();
        for old in self.retired.iter().filter_map(Weak::upgrade) {
            available.charge(old.heap_bytes()).map_err(|_| CHANGED)?;
        }
        Observed::get(&mut self.fields, epoch, || {
            Fields::build(conn, plan, &self.files, dict, available, stopping)
        })
        .map_err(|err| {
            if pinned && budget::is_exceeded(&err) {
                CHANGED
            } else {
                err
            }
        })
    }
}

#[cfg(test)]
mod tests;
