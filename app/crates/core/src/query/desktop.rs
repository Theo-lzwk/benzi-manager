//! 桌面显式请求的附加命中。服务端、补全和公共查询没有此入口，缓存不写数据库。
mod budget;
mod fields;
mod sources;

use super::{library, mapped, search::parse_search, LibraryFacets, LibraryQuery};
use crate::{
    db::{
        repo::{tags::PreviewCover, VolumeId, WorkId},
        LibraryDb,
    },
    error::DbError,
    online::Dictionary,
    watch::WatchBatch,
};
pub(super) use fields::{note_hits, Fields};
use rusqlite::Connection;
use sources::{Cache, Changes, Plan};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};

const CHANGED: DbError = DbError::Conflict(DesktopIndex::CHANGED_MESSAGE);

/// 单个运行库持有。并发首查共用源文件检查，等锁和文件读取时均不占读连接。
pub struct DesktopIndex {
    db: Arc<LibraryDb>,
    cache: Mutex<Cache>,
    changes: Mutex<Changes>,
    volumes: AtomicU64,
}

/// 同一读事务内的列表、分面和合集查询。不能将附加命中带出本次调用。
pub struct DesktopView<'a> {
    conn: &'a Connection,
    fields: Option<&'a Fields>,
}

impl DesktopView<'_> {
    /// 桌面默认检索只读当前 SQLite 快照。空附加词集保留普通词的笔记匹配，
    /// 不枚举挂载、不读取作品文件。公共查询仍不传本地字段。
    pub fn read_saved<T>(
        db: &LibraryDb,
        read: impl FnOnce(DesktopView<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        db.read(|conn| {
            let tx = conn.unchecked_transaction()?;
            read(DesktopView {
                conn: &tx,
                fields: Some(&Fields::default()),
            })
        })
    }

    /// 沿用主版本、排序和标签 ID 条件。
    pub fn list(&self, q: &LibraryQuery<'_>, expand: bool) -> Result<Vec<WorkId>, DbError> {
        library::list(self.conn, q, expand, self.fields)
    }

    /// 沿用各维度自排除的计数。
    pub fn facets(&self, q: &LibraryQuery<'_>, expand: bool) -> Result<LibraryFacets, DbError> {
        library::facets(self.conn, q, expand, self.fields)
    }

    /// 数量和四张代表封面必须在同一快照中读取。
    pub fn collection(
        &self,
        q: &LibraryQuery<'_>,
        expand: bool,
    ) -> Result<(u64, Vec<PreviewCover>), DbError> {
        library::collection(self.conn, q, expand, self.fields)
    }
}

// 各连接只能对比其自己的 data_version。没有一致性证据就重新读取、比较实际值。
struct Observed<T> {
    value: Arc<T>,
    readers: Vec<Weak<()>>,
}

impl<T: Eq> Observed<T> {
    fn knows(&self, epoch: &Arc<()>) -> bool {
        self.readers
            .iter()
            .any(|e| Weak::ptr_eq(e, &Arc::downgrade(epoch)))
    }

    fn confirm(&mut self, window: &[Weak<()>]) {
        self.readers.retain(|e| e.strong_count() > 0);
        for key in window {
            if !self.readers.iter().any(|e| Weak::ptr_eq(e, key)) {
                self.readers.push(key.clone());
            }
        }
    }

    fn get(
        slot: &mut Option<Self>,
        epoch: &Arc<()>,
        load: impl FnOnce() -> Result<T, DbError>,
    ) -> Result<Arc<T>, DbError> {
        let key = Arc::downgrade(epoch);
        if let Some(old) = slot {
            if old.knows(epoch) {
                return Ok(old.value.clone());
            }
        }
        let next = load()?;
        if let Some(old) = slot {
            if old.value.as_ref() == &next {
                old.readers.retain(|e| e.strong_count() > 0);
                old.readers.push(key);
                return Ok(old.value.clone());
            }
        }
        let value = Arc::new(next);
        *slot = Some(Self {
            value: value.clone(),
            readers: vec![key],
        });
        Ok(value)
    }
}

// 首建后下一次可能借到不同读连接。仅当最初那条只读连接再次出现，且两次之间
// 这条连接的代次和字典均未变，才可确认期间采样的其他连接读的是同一份库。
// 最多四次顺序借还，不占住连接等其他读者；写入、词典替换或读池忙都会退回逐次校验。
fn confirmed_readers(
    db: &LibraryDb,
    start: &Arc<()>,
    dictionary: &Arc<Dictionary>,
) -> Result<Vec<Weak<()>>, DbError> {
    let mut window = vec![];
    for _ in 0..4 {
        let (epoch, dict) = db.read(mapped::desktop_epoch)?;
        if !Arc::ptr_eq(dictionary, &dict) {
            break;
        }
        window.push(Arc::downgrade(&epoch));
        if Arc::ptr_eq(start, &epoch) {
            return Ok(window);
        }
    }
    Ok(Vec::new())
}

impl DesktopIndex {
    /// 仅供桌面入口区分可重试的来源变化和普通持久冲突。
    pub const CHANGED_MESSAGE: &'static str = "本地检索来源已变化，请重试。";
    /// 整次挂载枚举失败时不能以空结果替代，亦不透出卷或路径详情。
    pub const MOUNTS_MESSAGE: &'static str = "无法检查本地检索来源的挂载状态，请重试。";

    /// 超出本库可重建索引估算额度时，可直接显示的固定提示。
    pub const LIMIT_MESSAGE: &'static str = budget::EXCEEDED;

    /// 与运行对象和当前数据库绑定，退出或恢复重开即丢弃。
    pub fn new(db: Arc<LibraryDb>) -> Self {
        Self {
            db,
            cache: Mutex::default(),
            changes: Mutex::default(),
            volumes: AtomicU64::new(0),
        }
    }

    /// 复用宿主收到的监视通知作为提示，不另开监视或排队扫描。
    pub fn changed(&self, batch: &WatchBatch) {
        self.changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .add(batch)
    }

    /// 即使移动盘在两次查询间回到同一盘符，先前的文件状态也不能当作当前证据。
    pub fn volume_changed(&self, volume: VolumeId) {
        self.changes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .volumes
            .insert(volume);
        self.volumes.fetch_add(1, Ordering::Release);
    }

    /// 每批只准备一次附带标签。无普通词不查文件，关闭来源时笔记仍可检索。
    pub fn read<'a, T>(
        &self,
        texts: impl IntoIterator<Item = &'a str>,
        mounted: impl Fn() -> Vec<(u32, PathBuf)>,
        serial_of: impl Fn(&Path) -> Option<u32>,
        stopping: impl Fn() -> bool,
        read: impl FnOnce(DesktopView<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.read_checked(texts, || Some(mounted()), serial_of, stopping, read)
    }

    /// 宿主枚举失败返回 None。成功枚举里的离线或跳过项只影响对应的根。
    pub fn read_checked<'a, T>(
        &self,
        texts: impl IntoIterator<Item = &'a str>,
        mounted: impl Fn() -> Option<Vec<(u32, PathBuf)>>,
        serial_of: impl Fn(&Path) -> Option<u32>,
        stopping: impl Fn() -> bool,
        read: impl FnOnce(DesktopView<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        if stopping() {
            return Err(DbError::Closed);
        }
        if !texts.into_iter().any(|text| {
            parse_search(text)
                .iter()
                .any(|(_, scope, _)| *scope == "any")
        }) {
            return self.db.read(|conn| {
                let tx = conn.unchecked_transaction()?;
                read(DesktopView {
                    conn: &tx,
                    fields: None,
                })
            });
        }
        let mut cache = self.cache.lock().map_err(|_| DbError::Closed)?;
        if stopping() {
            return Err(DbError::Closed);
        }
        let plan_budget = cache.budget;
        let (plan, start, dict) = self.db.read(|conn| {
            let tx = conn.unchecked_transaction()?;
            let (epoch, dict) = mapped::desktop_epoch(&tx)?;
            let plan = cache.observe_plan(&tx, &epoch)?;
            Ok((plan, epoch, dict))
        })?;
        let window = if plan.has_sources_or_limit()
            && !cache.fields.as_ref().is_some_and(|f| f.knows(&start))
        {
            let confirmed = confirmed_readers(&self.db, &start, &dict)?;
            if let Some(plan) = &mut cache.plan {
                plan.confirm(&confirmed);
            }
            confirmed
        } else {
            Vec::new()
        };
        let volumes = self.volumes.load(Ordering::Acquire);
        let changes = std::mem::take(&mut *self.changes.lock().map_err(|_| DbError::Closed)?);
        let check = || {
            if stopping() {
                return Err(DbError::Closed);
            }
            if self.volumes.load(Ordering::Acquire) != volumes {
                return Err(CHANGED);
            }
            Ok(())
        };
        if let Err(err) = cache.refresh(&self.db, &plan, changes, &mounted, &serial_of, &check) {
            // 即使同盘符随后恢复、且文件时间相同，也不能复用中断批次的部分证据。
            // 其他查询可能已经释放缓存锁，仍在执行同库 SQL。同步使其旧结果失效。
            cache.failed(&plan, &err);
            return Err(err);
        }
        let mount_snapshot = Arc::downgrade(&cache.mount_snapshot);
        let result = self.db.read(|conn| {
            let tx = conn.unchecked_transaction()?;
            let (epoch, dict) = mapped::desktop_epoch(&tx)?;
            let current = cache.observe_plan(&tx, &epoch)?;
            if !Arc::ptr_eq(&current, &plan) {
                return Err(CHANGED);
            }
            let fields = cache
                .fields(&tx, &plan, &epoch, &dict, &stopping)
                .inspect_err(|err| {
                    if budget::is_exceeded(err) {
                        cache.failed(&plan, err);
                    }
                })?;
            // 文件检查期间可能有新写入。只给仍处于短窗口的最终快照补齐读者标记。
            if window
                .iter()
                .any(|e| Weak::ptr_eq(e, &Arc::downgrade(&epoch)))
            {
                if let Some(f) = &mut cache.fields {
                    f.confirm(&window)
                }
            }
            drop(cache);
            let result = read(DesktopView {
                conn: &tx,
                fields: Some(&fields),
            })?;
            drop(tx);
            if plan.rules.is_some() {
                // 快照内发起撤权、更新版本或禁用根时，不能把旧证据的结果再交给桌面。
                // 无写入只核对同连接代次，不为每个词再取整库版本。
                let (now, _) = mapped::desktop_epoch(conn)?;
                if !Arc::ptr_eq(&epoch, &now) {
                    let current = conn.unchecked_transaction()?;
                    if Plan::load(&current, plan_budget)? != *plan {
                        return Err(CHANGED);
                    }
                }
            }
            Ok(result)
        })?;
        if stopping() {
            return Err(DbError::Closed);
        }
        if !plan.files.is_empty()
            && (self.volumes.load(Ordering::Acquire) != volumes
                || mount_snapshot.strong_count() == 0)
        {
            return Err(CHANGED);
        }
        Ok(result)
    }
}
