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
