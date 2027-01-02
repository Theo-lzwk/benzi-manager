//! 每个窗口各自持有选择。窗口标签来自宿主，调用方只回传先前签发的上下文和准备号。
use crate::{
    error::error,
    events::Router,
    libraries::Shutdown,
    registry::{Catalog, CatalogGuard, Record},
    state::{AppState, Service},
};
use benzi_core::error::ErrorCode;
use benzi_ipc::{IpcError, LibraryContext};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, MutexGuard, OnceLock,
    },
    time::SystemTime,
};

pub(crate) const MAIN: &str = "main";
type Result<T> = std::result::Result<T, IpcError>;

fn conflict() -> IpcError {
    error(ErrorCode::Conflict)
}

// 只分配序号，不保存任何选择。即使两个窗口同时打开同一库，或关闭后复用标签，
// 旧上下文和准备号也不能在另一个窗口命中。每次启动换起点，旧资源 URL 不跨进程复用。
fn issue() -> Result<u64> {
    static NEXT: OnceLock<AtomicU64> = OnceLock::new();
    NEXT.get_or_init(|| {
        let start = RandomState::new().hash_one(SystemTime::now()) >> 1;
        AtomicU64::new(start + 1)
    })
    .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
    .map_err(|_| error(ErrorCode::Internal))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Context {
    pub(crate) library_uid: String,
    pub(crate) data_generation: u64,
    pub(crate) selection_epoch: u64,
}

impl From<&Context> for LibraryContext {
    fn from(value: &Context) -> Self {
        Self {
            library_uid: value.library_uid.clone(),
            data_generation: value.data_generation.to_string(),
            selection_epoch: value.selection_epoch.to_string(),
        }
    }
}

impl TryFrom<LibraryContext> for Context {
    type Error = IpcError;

    fn try_from(value: LibraryContext) -> Result<Self> {
        let invalid = || error(ErrorCode::InvalidArgument);
        let positive = |s: &str| {
            s.parse::<u64>()
                .ok()
                .filter(|n| *n > 0 && n.to_string() == s)
                .ok_or_else(invalid)
        };
        if value.library_uid.len() != 32
            || !value
                .library_uid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(invalid());
        }
        Ok(Self {
            library_uid: value.library_uid,
            data_generation: positive(&value.data_generation)?,
            selection_epoch: positive(&value.selection_epoch)?,
        })
    }
}

struct Pending {
    id: u64,
    target: Record,
    ready: Option<Arc<Service>>,
}

/// 仅由宿主的主文档加载事件推进。未选库时没有对外的选择代次，也必须区分两次加载。
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) struct Document(u64);

#[derive(Default)]
struct State {
    document: Document,
    restarting: bool,
    current: Option<(Context, Arc<Service>)>,
    // 只有提交会改变 current，且与消费 pending 同一临界区，准备号因此绑定原选择。
    pending: Option<Pending>,
}

pub(crate) struct WindowSelection {
    label: String,
    catalog: Arc<Catalog>,
    shutdown: Shutdown,
    state: Mutex<State>,
    writes: Arc<AtomicUsize>,
    desktop: Option<Arc<Router>>,
}

/// 每库独立的写屏障。窗口关闭、取消异步等待都不会缩短实际执行期。
#[derive(Default)]
pub(crate) struct WriteBarrier {
    active: Mutex<usize>,
    drained: Condvar,
}

impl WriteBarrier {
    fn enter(&self, service: &Service) -> Result<()> {
        let mut active = self.active.lock().map_err(|_| error(ErrorCode::Internal))?;
        if service.is_stopping() {
            return Err(conflict());
        }
        *active += 1;
        Ok(())
    }

    fn leave(&self) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        *active -= 1;
        if *active == 0 {
            self.drained.notify_all();
        }
    }

    /// 先关停入口再等待，不持有窗口、登记、运行对象池或根目录锁。
    pub(crate) fn drain(&self) {
        let active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        drop(
            self.drained
                .wait_while(active, |n| *n != 0)
                .unwrap_or_else(|e| e.into_inner()),
        );
    }
}

/// 必须把整个请求移入实际执行写入的线程，避免外层 future 取消时提前释放写屏障。
#[must_use]
pub(crate) struct Request {
    service: Arc<Service>,
    write: Option<Arc<AtomicUsize>>,
}

impl Request {
    /// 固定到接收请求时的运行对象，不随窗口后续选择改变。
    pub(crate) fn service(&self) -> &Arc<Service> {
        &self.service
    }

    /// 整体移入工作线程后执行。调用结束（含失败或展开）才释放两级屏障。
    pub(crate) fn run<T>(self, operation: impl FnOnce(&Arc<Service>) -> T) -> T {
        operation(self.service())
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Some(count) = &self.write {
            count.fetch_sub(1, Ordering::Release);
            self.service.writes.leave();
        }
    }
}

impl WindowSelection {
    /// 空登记或主动选择启动时不自动绑定其他服务。
    pub(crate) fn empty(label: &str, catalog: Arc<Catalog>, shutdown: Shutdown) -> Self {
        Self {
            label: label.to_owned(),
            catalog,
            shutdown,
            state: Mutex::default(),
            writes: Arc::default(),
            desktop: None,
        }
    }

    /// 首次绑定也只接收已按登记和数据库身份核验过的真实运行对象。
    pub(crate) fn initial(label: &str, host: &AppState, uid: &str) -> Result<Self> {
        let catalog = host.catalog.as_ref().ok_or_else(conflict)?;
        let window = Self::empty(label, catalog.clone(), host.shutdown_signal());
        let id = window.begin(label, None, uid)?;
        window.prepare(label, id, host)?;
        window.publish(label, id, false)?;
        Ok(window)
    }

    /// 只在真正由主窗口接管时订阅后台事件。其它临时窗口不能替换主窗口路由。
    pub(crate) fn attach(&mut self, router: Arc<Router>) {
        let current = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        router.select(current.current.as_ref().map(|(c, _)| c));
        self.desktop = Some(router);
    }

    fn lock(&self, label: &str) -> Result<MutexGuard<'_, State>> {
        if label != self.label {
            return Err(conflict());
        }
        self.state.lock().map_err(|_| error(ErrorCode::Internal))
    }

    /// 同一个 WebView 重建文档后，旧文档不再有机会取消自己的准备。同步作废旧票和
    /// 选择代次，不等待正在开库的线程，也不缩短已受理写入的保护期。
    pub(crate) fn document_started(&self, label: &str) -> Result<()> {
        let mut state = self.lock(label)?;
        state.document = Document(issue()?);
        if let Some((context, _)) = &mut state.current {
            context.selection_epoch = issue()?;
            if let Some(router) = &self.desktop {
                router.select(Some(context));
            }
        }
        let retired = state.pending.take();
        drop(state);
        drop(retired);
        Ok(())
    }

    /// 在接收线程取得宿主身份，不在此等待开库或管理互斥锁。
    pub(crate) fn document(&self, label: &str) -> Result<Document> {
        Ok(self.lock(label)?.document)
    }

    /// 仅用于复核管理请求和交接确认票据。闭包内不得读库、停服或再次取登记锁。
    pub(crate) fn in_document<T>(
        &self,
        label: &str,
        expected: Option<&Context>,
        document: Document,
        action: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let (_index, state) = self.checked(label)?;
        if state.document != document || state.current.as_ref().map(|(c, _)| c) != expected {
            return Err(conflict());
        }
        action()
    }

    /// 只在原文档、原选择、无未决切换及写入时交接操作。登记锁先于窗口锁。
    /// 调用方只能在 action 内写宿主意图，不得等待数据库或停止服务。
    pub(crate) fn partition<T>(
        &self,
        label: &str,
        expected: Option<&Context>,
        document: Document,
        restart: bool,
        verify: impl FnOnce(&CatalogGuard<'_>) -> Result<()>,
        action: impl FnOnce(&CatalogGuard<'_>) -> Result<T>,
    ) -> Result<T> {
        let (index, mut state) = self.checked_after(label, verify)?;
        if state.document != document || state.current.as_ref().map(|(c, _)| c) != expected {
            return Err(conflict());
        }
        if state.pending.is_some() || self.writes.load(Ordering::Acquire) != 0 {
            return Err(error(ErrorCode::Busy).with_detail("请等待切换或保存完成，再重新预览"));
        }
        let value = action(&index)?;
        state.restarting = restart;
        Ok(value)
    }

    // 统一先拿登记锁再拿窗口锁，锁内不打开数据库、不等待写入、不析构退役服务。
    // 旧库被替换或解除登记后，不能仅凭两个相同的旧上下文继续访问或提交准备结果。
    fn checked(&self, label: &str) -> Result<(CatalogGuard<'_>, MutexGuard<'_, State>)> {
        self.checked_after(label, |_| Ok(()))
    }

    fn checked_after(
        &self,
        label: &str,
        verify: impl FnOnce(&CatalogGuard<'_>) -> Result<()>,
    ) -> Result<(CatalogGuard<'_>, MutexGuard<'_, State>)> {
        self.shutdown.check()?;
        let index = self.catalog.guard()?;
        verify(&index)?;
        let mut state = self.lock(label)?;
        self.shutdown.check()?;
        if state.restarting {
            return Err(error(ErrorCode::Busy).with_detail("正在重启以处理资料库，请稍候"));
        }
        if let Some((context, service)) = &state.current {
            if service.is_stopping()
                || !index
                    .find(&context.library_uid)
                    .is_some_and(|record| record.same_binding(&service.record))
            {
                let retired = (state.current.take(), state.pending.take());
                self.clear_route();
                drop((state, index));
                drop(retired);
                return Err(conflict());
            }
        }
        Ok((index, state))
    }

    /// 获取用于后续请求或核对迟到结果的选择快照。
    pub(crate) fn context(&self, label: &str) -> Result<Option<Context>> {
        let (_index, state) = self.checked(label)?;
        Ok(state.current.as_ref().map(|(c, _)| c.clone()))
    }

    /// 在同一把窗口锁下核验完整上下文和登记在途写请求。准备期间允许旧库读，不接新写。
    pub(crate) fn request(&self, label: &str, expected: &Context, write: bool) -> Result<Request> {
        let (_index, state) = self.checked(label)?;
        let (_, service) = state
            .current
            .as_ref()
            .filter(|(c, _)| c == expected)
            .ok_or_else(conflict)?;
        if write && state.pending.is_some() {
            return Err(error(ErrorCode::Busy));
        }
        if write {
            service.writes.enter(service)?;
        }
        Ok(Request {
            service: service.clone(),
            write: write.then(|| {
                self.writes.fetch_add(1, Ordering::Relaxed);
                self.writes.clone()
            }),
        })
    }

    /// 使用宿主保留的目标准备。开库时不持窗口锁，取消和后来的选择都能淘汰它。
    pub(crate) fn prepare(&self, label: &str, id: u64, host: &AppState) -> Result<()> {
        let uid = self
            .lock(label)?
            .pending
            .as_ref()
            .filter(|p| p.id == id && p.ready.is_none())
            .ok_or_else(conflict)?
            .target
            .library_uid
            .clone();
        let opened = if host
            .catalog
            .as_ref()
            .is_some_and(|catalog| Arc::ptr_eq(catalog, &self.catalog))
        {
            host.open_library(&uid)
        } else {
            Err(conflict())
        };
        self.finish(label, id, opened)
    }

    /// 先登记意图，再在锁外准备资源。只有合法的新意图能淘汰前一次准备。
    pub(crate) fn begin(&self, label: &str, expected: Option<&Context>, uid: &str) -> Result<u64> {
        self.begin_in_document(label, expected, self.document(label)?, uid)
    }

    pub(crate) fn begin_in_document(
        &self,
        label: &str,
        expected: Option<&Context>,
        document: Document,
        uid: &str,
    ) -> Result<u64> {
        let (index, mut state) = self.checked(label)?;
        if state.document != document || state.current.as_ref().map(|(c, _)| c) != expected {
            return Err(conflict());
        }
        let target = index
            .find(uid)
            .ok_or_else(|| error(ErrorCode::NotFound))?
            .clone();
        let id = issue()?;
        let retired = state.pending.replace(Pending {
            id,
            target,
            ready: None,
        });
        drop((state, index));
        drop(retired);
        Ok(id)
    }

    /// 接收一次宿主准备结果。失败或对象不匹配即作废，迟到或重复完成不能破坏新意图。
    pub(crate) fn finish(&self, label: &str, id: u64, opened: Result<Arc<Service>>) -> Result<()> {
        let mut state = self.lock(label)?;
        let mut pending = state
            .pending
            .take_if(|p| p.id == id && p.ready.is_none())
            .ok_or_else(conflict)?;
        let service = opened?;
        if service.is_stopping()
            || !Arc::ptr_eq(&self.catalog, &service.catalog)
            || !service.record.same_binding(&pending.target)
        {
            drop(state);
            return Err(conflict());
        }
        pending.ready = Some(service);
        state.pending = Some(pending);
        Ok(())
    }

    /// 正在准备和已就绪均可取消，只释放该意图持有的对象。
    pub(crate) fn cancel(&self, label: &str, id: u64) -> Result<()> {
        let retired = self
            .lock(label)?
            .pending
            .take_if(|p| p.id == id)
            .ok_or_else(conflict)?;
        drop(retired);
        Ok(())
    }

    /// 发布时复核登记。已有写请求未结束时保留准备结果，调用方可重试或取消。
    pub(crate) fn commit(&self, label: &str, id: u64) -> Result<Context> {
        self.publish(label, id, true)
    }

    fn publish(&self, label: &str, id: u64, remember: bool) -> Result<Context> {
        let (mut index, mut state) = match self.checked(label) {
            Ok(guards) => guards,
            Err(e) => {
                let _ = self.cancel(label, id);
                return Err(e);
            }
        };
        let service = state
            .pending
            .as_ref()
            .filter(|p| p.id == id)
            .and_then(|p| p.ready.as_ref())
            .ok_or_else(conflict)?;
        let verified = if service.is_stopping() {
            Err(conflict())
        } else {
            index.running(&service.record)
        };
        if let Err(e) = verified {
            let retired = state.pending.take();
            drop((state, index));
            drop(retired);
            return Err(e);
        }
        self.shutdown.check()?;
        if self.writes.load(Ordering::Acquire) != 0 {
            return Err(error(ErrorCode::Busy));
        }
        let epoch = issue()?;
        let service = service.clone();
        let context = Context {
            library_uid: service.record.library_uid.clone(),
            data_generation: service.record.data_generation,
            selection_epoch: epoch,
        };
        if remember {
            if let Some((_, old)) = &state.current {
                old.record.check_pending(&self.catalog.data)?;
            }
            // 保存失败保留旧选择及准备号；写入成功后只做内存交接，不再执行可失败步骤。
            index.save_choice(&service.record)?;
        }
        let consumed = state.pending.take();
        let retired = state.current.replace((context.clone(), service.clone()));
        if let Some(router) = &self.desktop {
            router.select(Some(&context));
        }
        drop((state, index));
        drop((retired, consumed));
        if self.desktop.is_some() {
            service.activate();
        }
        Ok(context)
    }

    fn clear_route(&self) {
        if let Some(router) = &self.desktop {
            router.select(None);
            crate::logging::apply_level(None);
        }
    }

    /// 确认停用后不再借出该库，连同以它为源或目标的准备一起作废。
    pub(crate) fn retire(&self, label: &str, uid: &str) -> Result<()> {
        let mut state = self.lock(label)?;
        let current = state.current.take_if(|(c, _)| c.library_uid == uid);
        let pending = state
            .pending
            .take_if(|p| current.is_some() || p.target.library_uid == uid);
        if current.is_some() {
            self.clear_route();
        }
        drop(state);
        drop((current, pending));
        Ok(())
    }
}
