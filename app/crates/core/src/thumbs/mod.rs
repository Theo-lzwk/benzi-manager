//! 封面渲染、版本号和持久化后台处理器。
mod jobs;
pub(crate) use jobs::first_content;
mod page_cache;
pub use page_cache::{PageThumbCache, PageThumbKey};
pub(crate) mod render;

pub use jobs::{
    cover_job, cover_page, cover_rev, enqueue_covers, has_current_cover_failure, page_cover_rev,
    relabel_cover, CoverJobHandler, CoverRelabel, ThumbsGcHandler,
};
pub use render::{
    page_dimensions, page_hash, render_cover, render_page_webp, RenderedCover, ThumbError,
};
