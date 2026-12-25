use benzi_core::{
    db::{
        repo::{VolumeId, WorkId},
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
    pages::{CatalogCache, EditionSource},
    thumbs::PageThumbCache,
};
use std::{path::PathBuf, sync::Arc};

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
}
