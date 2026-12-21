use super::{render_cover, RenderedCover};
use crate::{
    db::{
        repo::{
            editions::{self, Fingerprint},
            roots, settings, thumbs, EditionId, VolumeId,
        },
        LibraryDb, ThumbsDb,
    },
    error::{DbError, ErrorCode},
    jobs::{
        Job, JobContext, JobError, JobHandler, JobKind, JobOutcome, JobResource, JobSpec, JobTarget,
    },
    pages::{read_page, EditionSource},
};
use std::{
    hash::Hasher,
    path::{Path, PathBuf},
    sync::Arc,
};
use twox_hash::XxHash3_64;

/// 计算封面 rev。元数据回退为两个 little-endian i64，参数为 little-endian u32 和一个 u8。
pub fn cover_rev(
    fingerprint: Option<Fingerprint>,
    size_bytes: i64,
    mtime_ns: i64,
    size: u32,
    quality: u8,
) -> String {
    let mut hash = XxHash3_64::new();
    hash.write(b"cover-v1");
    if let Some(fp) = fingerprint {
        hash.write(&fp.bytes);
    } else {
        hash.write(&size_bytes.to_le_bytes());
        hash.write(&mtime_ns.to_le_bytes());
    }
    hash.write(&size.to_le_bytes());
    hash.write(&[quality]);
    format!("{:016x}", hash.finish())
}

/// 构造封面任务。协议层请求优先级 1，后台预生成使用优先级 2。
pub fn cover_job(id: EditionId, volume: VolumeId, priority: u8) -> JobSpec {
    JobSpec {
        kind: JobKind::Cover,
        priority,
        resource: JobResource::Io(volume),
        target: Some(JobTarget::Edition(id)),
        dedupe_key: Some(format!("cover:{}", id.0)),
        payload: None,
        max_attempts: 3,
        not_before: None,
    }
}

/// 在一个事务内批量提交后台封面任务。
pub fn enqueue_covers(
    tx: &rusqlite::Transaction<'_>,
    ids: &[EditionId],
    volume: VolumeId,
) -> Result<(), DbError> {
    for &id in ids {
        crate::db::repo::jobs::enqueue(tx, &cover_job(id, volume, 2), now_ms())?;
    }
    Ok(())
}

type VolumeMount = dyn Fn(VolumeId) -> Option<PathBuf> + Send + Sync;
type Ready = dyn Fn(EditionId, &str) + Send + Sync;

/// 读取封面页、生成 WebP 并持久化结果。
pub struct CoverJobHandler {
    library: Arc<LibraryDb>,
    thumbs: Arc<ThumbsDb>,
    volume_mount: Box<VolumeMount>,
    ready: Box<Ready>,
}

#[derive(PartialEq, Eq)]
struct CoverSource {
    page: u32,
    source: EditionSource,
    rev: String,
    size: u32,
    quality: u8,
}

/// 只在非零页派生新修订号，保留普通封面的既有缓存。
pub fn page_cover_rev(base: String, page: u32) -> String {
    if page == 0 {
        return base;
    }
    let mut hash = XxHash3_64::new();
    hash.write(base.as_bytes());
    hash.write(&page.to_le_bytes());
    format!("{:016x}", hash.finish())
}

/// 取已标记广告的连续前缀之后的首页，全广告则回退第零页。
pub fn cover_page(conn: &rusqlite::Connection, id: EditionId, count: i64) -> rusqlite::Result<u32> {
    let mut stmt = conn.prepare_cached(
        "SELECT page_index FROM page_marks WHERE edition_id=? AND kind='ad' ORDER BY page_index",
    )?;
    let pages = stmt
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<u32>>>()?;
    Ok(first_content(&pages, count))
}
pub(crate) fn first_content(marked: &[u32], count: i64) -> u32 {
    let first = marked
        .iter()
        .copied()
        .zip(0..)
        .take_while(|(page, index)| page == index)
        .count() as u32;
    if i64::from(first) < count {
        first
    } else {
        0
    }
}

fn cover_source(library: &LibraryDb, id: EditionId) -> Result<Option<CoverSource>, DbError> {
    library.read(|conn| {
        let Some(edition) = editions::get(conn, id)? else {
            return Ok(None);
        };
        let Some(root) = roots::get(conn, edition.location.root_id)? else {
            return Ok(None);
        };
        let opts = settings::get(conn)?;
        let quality = u8::try_from(opts.thumb_quality)
            .map_err(|_| DbError::InvalidArgument("封面质量超出范围"))?;
        let page = cover_page(conn, id, edition.file.page_count)?;
        Ok(Some(CoverSource {
            page,
            source: EditionSource {
                volume_id: root.volume_id,
                root_rel_path: root.rel_path,
                edition_rel_path: edition.location.rel_path,
                format: edition.format,
            },
            rev: page_cover_rev(
                cover_rev(
                    edition.fingerprint,
                    edition.file.size_bytes,
                    edition.file.mtime_ns,
                    opts.thumb_size,
                    quality,
                ),
                page,
            ),
            size: opts.thumb_size,
            quality,
        }))
    })
}

/// 指纹写入后，尝试使已缓存的封面或失败记录匹配正式 rev。
pub enum CoverRelabel {
    /// 没有可复用的缓存，需要补排封面。
    Missing,
    /// 封面或失败标记已是正式 rev。
    Current,
    /// 改了至少一个标签。封面更新时需要发出就绪事件。
    Updated { cover: bool },
}

/// 在缩略图库的写线程上复查正式 rev，再检查或更新缓存标签。
pub fn relabel_cover(
    library: Arc<LibraryDb>,
    thumbs: &ThumbsDb,
    id: EditionId,
    previous: String,
    current: String,
) -> Result<CoverRelabel, DbError> {
    thumbs.write(move |tx| {
        // 与封面写入共用同一写线程，避免在设置或版本变化后替换更新的结果。
        if !cover_source(&library, id)?.is_some_and(|source| source.rev == current) {
            return Ok(CoverRelabel::Missing);
        }
        if thumbs::get_rev(tx, id)?.as_deref() == Some(current.as_str())
            || thumbs::get_failure(tx, id, &current)?.is_some()
        {
            return Ok(CoverRelabel::Current);
        }
        let (cover, failure) = thumbs::relabel(tx, id, &previous, &current)?;
        Ok(if cover || failure {
            CoverRelabel::Updated { cover }
        } else {
            CoverRelabel::Missing
        })
    })
}

/// 查询版本当前封面 rev 的失败记录，沿用生成任务的 rev 计算规则。
pub fn has_current_cover_failure(
    library: &LibraryDb,
    thumbs: &ThumbsDb,
    id: EditionId,
) -> Result<bool, DbError> {
    let Some(source) = cover_source(library, id)? else {
        return Ok(false);
    };
    thumbs.read(|conn| Ok(thumbs::get_failure(conn, id, &source.rev)?.is_some()))
}

fn now_ms() -> i64 {
    (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
}

impl CoverJobHandler {
    /// 注入当前的卷挂载点查询和持久化成功通知。离线卷返回 None。
    pub fn new(
        library: Arc<LibraryDb>,
        thumbs: Arc<ThumbsDb>,
        volume_mount: impl Fn(VolumeId) -> Option<PathBuf> + Send + Sync + 'static,
        ready: impl Fn(EditionId, &str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            library,
            thumbs,
            volume_mount: Box::new(volume_mount),
            ready: Box::new(ready),
        }
    }

    fn render(&self, source: &CoverSource, mount: &Path) -> Result<RenderedCover, ErrorCode> {
        let location = source.source.resolve(mount).map_err(|e| e.code())?;
        let page = read_page(&location, source.page).map_err(|e| e.code())?;
        render_cover(&page.bytes, source.size, source.quality).map_err(|e| e.code())
    }
}

impl JobHandler for CoverJobHandler {
    fn kind(&self) -> &'static str {
        "cover"
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        let Some(JobTarget::Edition(id)) = job.task.target else {
            return Err(JobError::Code(ErrorCode::InvalidArgument));
        };
        let Some(source) = cover_source(&self.library, id)? else {
            return Ok(JobOutcome::Done);
        };
        if self.thumbs.read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM covers WHERE edition_id=? AND rev=? AND page_index=?)",
                rusqlite::params![id, source.rev, source.page],
                |r| r.get::<_, bool>(0),
            )? || thumbs::get_failure(conn, id, &source.rev)?.is_some())
        })? {
            return Ok(JobOutcome::Done);
        }
        let volume = source.source.volume_id;
        let Some(mount) = (self.volume_mount)(volume) else {
            return Ok(JobOutcome::Requeue);
        };
        if ctx.is_cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let result = self.render(&source, &mount);
        if (self.volume_mount)(volume).as_ref() != Some(&mount) {
            return Ok(JobOutcome::Requeue);
        }
        if ctx.is_cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }

        let library = Arc::clone(&self.library);
        let rev = source.rev.clone();
        let (outcome, notify) = self.thumbs.write(move |tx| {
            // 在缩略图库写事务内复查主库，避免发布已知过时的结果。
            match cover_source(&library, id)? {
                None => return Ok((JobOutcome::Done, false)),
                Some(current) if current != source => return Ok((JobOutcome::Requeue, false)),
                Some(_) => {}
            }
            let now = now_ms();
            match result {
                Ok(cover) => {
                    thumbs::put_hashed(
                        tx,
                        &thumbs::NewCover {
                            edition_id: id,
                            cover: thumbs::Cover {
                                rev: source.rev,
                                bytes: cover.bytes,
                            },
                            page_index: i64::from(source.page),
                            width: i64::from(cover.width),
                            height: i64::from(cover.height),
                            created_at: now,
                        },
                        Some(cover.dhash),
                    )?;
                    Ok((JobOutcome::Done, true))
                }
                Err(code) => {
                    thumbs::record_failure(
                        tx,
                        &thumbs::CoverFailure {
                            edition_id: id,
                            rev: source.rev,
                            code,
                            failed_at: now,
                        },
                    )?;
                    Ok((JobOutcome::Done, false))
                }
            }
        })?;
        if notify {
            (self.ready)(id, &rev);
        }
        Ok(outcome)
    }
}

/// 清除已删除版本的封面和失败标记。
pub struct ThumbsGcHandler {
    library: Arc<LibraryDb>,
    thumbs: Arc<ThumbsDb>,
}

impl ThumbsGcHandler {
    /// 使用应用现有的主库和缩略图库连接。
    pub fn new(library: Arc<LibraryDb>, thumbs: Arc<ThumbsDb>) -> Self {
        Self { library, thumbs }
    }
}

impl JobHandler for ThumbsGcHandler {
    fn kind(&self) -> &'static str {
        "thumbs_gc"
    }

    fn run(&self, _job: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
        if ctx.is_cancelled() {
            return Err(JobError::Code(ErrorCode::Cancelled));
        }
        let library = Arc::clone(&self.library);
        self.thumbs.write(move |tx| {
            let live = library.read(editions::list_ids)?;
            thumbs::prune_orphans(tx, &live)
        })?;
        // 分批解码，不占写锁。跳过坏缓存，避免替换后的封面被写入旧结果。
        let mut after = 0i64;
        loop {
            let batch = self.thumbs.read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT edition_id,rev,bytes FROM covers
                     WHERE dhash IS NULL AND edition_id>?1 ORDER BY edition_id LIMIT 32",
                )?;
                let rows = stmt.query_map([after], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                })?;
                Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
            })?;
            if batch.is_empty() {
                break;
            }
            let mut hashes = Vec::new();
            for (id, rev, bytes) in batch {
                if ctx.is_cancelled() {
                    return Err(JobError::Code(ErrorCode::Cancelled));
                }
                after = id;
                if let Ok(hash) = super::render::cached_hash(&bytes) {
                    hashes.push((id, rev, hash));
                }
            }
            self.thumbs.write(move |tx| {
                let mut stmt = tx.prepare(
                    "UPDATE covers SET dhash=?3
                     WHERE edition_id=?1 AND rev=?2 AND dhash IS NULL",
                )?;
                for (id, rev, hash) in hashes {
                    stmt.execute(rusqlite::params![id, rev, hash])?;
                }
                Ok(())
            })?;
        }
        Ok(JobOutcome::Done)
    }
}

#[test]
fn cover_skips_ad_prefix() {
    assert_eq!(first_content(&[0, 1, 3], 4), 2);
    assert_eq!(first_content(&[1], 3), 0);
    assert_eq!(first_content(&[0, 1], 2), 0);
}
