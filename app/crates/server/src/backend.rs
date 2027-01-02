use benzi_core::{
    db::{
        repo::{VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    pages::{CatalogCache, EditionSource},
    thumbs::PageThumbCache,
};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, sync::Arc};

/// 受控增量刷新任务聚合阶段。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryRefreshState {
    Queued,
    Running,
    Done,
    PartialFailure,
    Failed,
}

/// 跨端增量刷新的安全状态快照（不含任何宿主机路径）。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRefreshStatus {
    pub state: LibraryRefreshState,
    pub job_ids: Vec<i64>,
    pub deduped: bool,
    pub roots_total: u32,
    pub roots_online: u32,
    pub roots_offline: u32,
    pub completed_jobs: u32,
    pub total_jobs: u32,
    pub failed_jobs: u32,
    /// 仅在整批成功且每个任务均有可靠计数时返回。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_works: Option<u64>,
}

/// 由宿主提供挂载点、共享缓存和通知通道。
pub trait ServerBackend: Send + Sync + 'static {
    /// 本库已加载的离线词表。须在借用单连接冷库之前取得。
    fn reading_dictionary(&self) -> Arc<benzi_core::online::Dictionary> {
        Arc::default()
    }
    /// 只读内存中的服务存活状态。写线程回调不可重复获取租约或连接。
    fn reading_active(&self) -> bool {
        true
    }
    /// 冷库读取结束时复核文件和登记状态，拒绝在读取期间发生变化的来源。
    fn validate_read(&self) -> bool {
        true
    }
    /// 通过宿主检查官方发布清单，失败时不向客户端暴露内部错误。
    fn check_update(&self) -> Option<serde_json::Value> {
        None
    }
    /// 主库。
    fn db(&self) -> Arc<LibraryDb>;
    /// 封面库。
    fn thumbs(&self) -> Arc<ThumbsDb>;
    /// 压缩包目录。
    fn catalogs(&self) -> Arc<CatalogCache>;
    /// 页缩略图。
    fn page_thumbs(&self) -> &PageThumbCache;
    /// 卷离线时返回空。
    fn volume_mount(&self, id: VolumeId) -> Option<PathBuf>;
    /// 核实根目录仍在线。
    fn root_mount(&self, source: &EditionSource) -> Result<PathBuf, ErrorCode>;
    /// 通知作品状态变化。
    fn notify_work_updated(&self, id: WorkId);
    /// 通知待确认建议及其计数发生变化。
    fn notify_suggestions_changed(&self) {}
    /// 通知收藏变化。
    fn notify_favorites_changed(&self);
    /// 移入系统回收站，返回成功和失败数。
    fn trash_works(&self, _work_ids: &[WorkId]) -> Result<(usize, usize), ErrorCode> {
        Err(ErrorCode::Internal)
    }
    /// 宿主是否支持管理员受控触发增量扫描。
    fn supports_library_refresh(&self) -> bool {
        false
    }
    /// 触发已登记在线启用根目录的增量扫描。
    fn trigger_library_refresh(&self) -> Result<LibraryRefreshStatus, ErrorCode> {
        Err(ErrorCode::Internal)
    }
    /// 查询指定扫描任务的聚合状态。
    fn library_refresh_status(&self, _job_ids: &[i64]) -> Result<LibraryRefreshStatus, ErrorCode> {
        Err(ErrorCode::Internal)
    }
}

/// 授权库的展示信息，不带根目录或数据文件位置。
pub struct LibrarySummary {
    pub name: String,
    pub icon: String,
    pub work_count: u64,
    pub unavailable: bool,
}

/// 多库监听宿主。名称和实例均须核验当前登记、数据代次与可用性。
pub trait ServerHost: Send + Sync + 'static {
    /// 宿主提供阅读标签所需的按库词表、挂载快照及通知。
    fn supports_reading_tags(&self) -> bool {
        false
    }
    /// 整个监听期间保持同一全局权限库。
    fn access(&self) -> Arc<benzi_core::remote_access::RemoteAccess>;
    /// 在权限锁内读取可安全展示的登记摘要。
    fn summary(&self, uid: &str, generation: u64) -> Option<LibrarySummary>;
    /// 在权限锁内取得固定目标的业务实例，不能跟随桌面选择。
    /// read_only 为真时不得激活写服务或执行初始化维护，失败不得降级到写服务。
    fn resolve(
        &self,
        uid: &str,
        generation: u64,
        read_only: bool,
    ) -> Option<Arc<dyn ServerBackend>>;
    /// 宿主级能力，各库仍须单独核验。
    fn supports_library_refresh(&self) -> bool {
        true
    }
}
