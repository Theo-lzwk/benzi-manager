//! 封面渲染、版本号和持久化后台处理器。
mod jobs;
mod render;

pub use jobs::{cover_job, cover_rev, enqueue_covers, CoverJobHandler, ThumbsGcHandler};
pub use render::{render_cover, RenderedCover, ThumbError};
