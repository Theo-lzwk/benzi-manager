use crate::error::{error, with_cause};
use benzi_core::{
    db::repo::{editions, roots, settings, tags},
    error::ErrorCode,
    query, thumbs,
};
use benzi_ipc::*;
use serde::de::DeserializeOwned;
use std::path::Path;

pub(crate) fn enum_value<T: DeserializeOwned>(value: &str) -> Result<T, IpcError> {
    serde_json::from_value(serde_json::Value::String(value.into()))
        .map_err(|e| with_cause(ErrorCode::Internal, &e))
}

pub(crate) fn rating(value: Option<f64>) -> Result<Option<i64>, IpcError> {
    value
        .map(|value| {
            if (0.0..=10.0).contains(&value) && (value * 2.0).fract() == 0.0 {
                Ok((value * 2.0) as i64)
            } else {
                Err(error(ErrorCode::InvalidArgument).with_detail("评分须为 0 至 10，步长为 0.5"))
            }
        })
        .transpose()
}

pub(crate) fn rev(
    file: &editions::EditionFile,
    fingerprint: Option<editions::Fingerprint>,
    settings: &settings::Settings,
) -> String {
    thumbs::cover_rev(
        fingerprint,
        file.size_bytes,
        file.mtime_ns,
        settings.thumb_size,
        settings.thumb_quality as u8,
    )
}

pub(crate) fn edition_status(status: editions::EditionStatus, online: bool) -> EditionStatus {
    if !online {
        return EditionStatus::Offline;
    }
    match status {
        editions::EditionStatus::Ok => EditionStatus::Ok,
        editions::EditionStatus::Missing => EditionStatus::Missing,
        editions::EditionStatus::Unreadable => EditionStatus::Unreadable,
    }
}

pub(crate) fn edition(row: editions::Edition, online: bool) -> Result<EditionDto, IpcError> {
    Ok(EditionDto {
        id: EditionId(row.id.0),
        root_id: RootId(row.location.root_id.0),
        rel_path: row.location.rel_path,
        format: enum_value(row.format.as_str())?,
        size_bytes: row.file.size_bytes as u64,
        page_count: row.file.page_count as u32,
        status: edition_status(row.status, online),
        fingerprint: row
            .fingerprint
            .map(|fp| format!("{:032x}", u128::from_be_bytes(fp.bytes))),
        added_at: row.added_at,
        missing_since: row.missing_since,
    })
}

pub(crate) fn card(
    row: editions::CardFields,
    online: bool,
    settings: &settings::Settings,
) -> Result<WorkCard, IpcError> {
    Ok(WorkCard {
        id: WorkId(row.work_id.0),
        title: row.title,
        rating: row.rating.map(|n| n as f64 / 2.0),
        primary_edition_id: EditionId(row.edition_id.0),
        format: enum_value(row.format.as_str())?,
        page_count: row.file.page_count as u32,
        status: edition_status(row.status, online),
        cover_rev: thumbs::page_cover_rev(
            rev(&row.file, row.fingerprint, settings),
            row.cover_page,
        ),
        tags: row
            .tags
            .into_iter()
            .map(|tag| {
                Ok(TagChip {
                    id: TagId(tag.id.0),
                    namespace: enum_value(tag.namespace.as_str())?,
                    name: tag.name,
                    source: enum_value(tag.source.as_str())?,
                })
            })
            .collect::<Result<_, IpcError>>()?,
        added_at: row.added_at,
        last_read_at: row.progress.map(|p| p.updated_at),
        progress_page: row.progress.map(|p| p.page as u32),
    })
}

pub(crate) fn tag(row: tags::Tag) -> Result<TagDto, IpcError> {
    Ok(TagDto {
        id: TagId(row.id.0),
        namespace: enum_value(row.namespace.as_str())?,
        name: row.name,
        work_count: row.work_count as u64,
    })
}

pub(crate) fn work_tag(row: query::WorkTag) -> Result<WorkTagDto, IpcError> {
    Ok(WorkTagDto {
        tag: tag(row.tag)?,
        source: enum_value(row.source.as_str())?,
        confidence: row.confidence,
        confirmed: row.confirmed,
    })
}

pub(crate) fn settings(s: settings::Settings) -> Result<Settings, IpcError> {
    Ok(Settings {
        library_index_copy: Some(s.library_index_copy),
        scan_threads: s.scan_threads,
        watch_quiet_secs: s.watch_quiet_secs,
        thumb_threads: s.thumb_threads,
        thumb_size: s.thumb_size,
        thumb_quality: s.thumb_quality as u8,
        log_level: match s.log_level {
            settings::LogLevel::Info => benzi_ipc::LogLevel::Info,
            settings::LogLevel::Debug => benzi_ipc::LogLevel::Debug,
        },
        heart_ratings: (
            s.heart_ratings[0] as u8,
            s.heart_ratings[1] as u8,
            s.heart_ratings[2] as u8,
        ),
        suggest_auto_accept: s
            .suggest_auto_accept
            .into_iter()
            .map(|namespace| enum_value(namespace.as_str()))
            .collect::<Result<_, _>>()?,
    })
}

pub(crate) fn core_settings(s: Settings) -> settings::Settings {
    settings::Settings {
        library_index_copy: s.library_index_copy.unwrap_or_default(),
        scan_threads: s.scan_threads,
        watch_quiet_secs: s.watch_quiet_secs,
        thumb_threads: s.thumb_threads,
        thumb_size: s.thumb_size,
        thumb_quality: s.thumb_quality.into(),
        log_level: match s.log_level {
            benzi_ipc::LogLevel::Info => settings::LogLevel::Info,
            benzi_ipc::LogLevel::Debug => settings::LogLevel::Debug,
        },
        heart_ratings: [
            s.heart_ratings.0.into(),
            s.heart_ratings.1.into(),
            s.heart_ratings.2.into(),
        ],
        suggest_auto_accept: s
            .suggest_auto_accept
            .into_iter()
            .map(crate::library::core_namespace)
            .collect(),
    }
}

pub(crate) fn stats_overview(
    s: benzi_core::db::repo::stats::Overview,
) -> Result<benzi_ipc::StatsOverview, IpcError> {
    use benzi_ipc::*;
    Ok(StatsOverview {
        works: s.works,
        editions: s.editions,
        pages: s.pages,
        bytes: s.bytes,
        missing_editions: s.missing_editions,
        formats: s
            .formats
            .into_iter()
            .map(|row| {
                Ok(StatsFormat {
                    format: enum_value(row.format.as_str())?,
                    editions: row.editions,
                    bytes: row.bytes,
                })
            })
            .collect::<Result<_, IpcError>>()?,
        ratings: s
            .ratings
            .into_iter()
            .map(|row| StatsRating {
                rating: row.half_points.map(|rating| f64::from(rating) / 2.0),
                works: row.works,
            })
            .collect(),
        tags: s
            .tags
            .into_iter()
            .map(|group| {
                Ok(StatsNamespace {
                    namespace: enum_value(group.namespace.as_str())?,
                    total: group.total,
                    top: group
                        .top
                        .into_iter()
                        .map(|row| {
                            Ok(TagCount {
                                tag: tag(row.tag)?,
                                count: row.count,
                            })
                        })
                        .collect::<Result<_, IpcError>>()?,
                })
            })
            .collect::<Result<_, IpcError>>()?,
        added_by_month: s
            .added_by_month
            .into_iter()
            .map(|row| StatsMonth {
                month: row.month,
                works: row.works,
            })
            .collect(),
        reading: StatsReading {
            total_ms: s.reading.total_ms,
            sessions: s.reading.sessions,
            pages_turned: s.reading.pages_turned,
            days: s
                .reading
                .days
                .into_iter()
                .map(|row| StatsDay {
                    date: row.date,
                    ms: row.ms,
                    pages_turned: row.pages_turned,
                })
                .collect(),
            top_works: s
                .reading
                .top_works
                .into_iter()
                .map(|row| StatsWork {
                    work_id: WorkId(row.work_id.0),
                    edition_id: EditionId(row.edition_id.0),
                    title: row.title,
                    cover_rev: Some(row.cover_rev),
                    ms: row.ms,
                    sessions: row.sessions,
                })
                .collect(),
        },
    })
}

pub(crate) fn jobs(s: benzi_core::jobs::JobsSummary) -> JobsSummary {
    use benzi_core::jobs::JobPhase as CorePhase;

    let applying_folder_rules = s.phases.iter().any(|p| p.phase == CorePhase::FolderRules);
    let phases = s
        .phases
        .into_iter()
        .map(|p| PhaseProgress {
            phase: match p.phase {
                CorePhase::Scan => JobPhase::Scan,
                CorePhase::Cover => JobPhase::Cover,
                CorePhase::Fingerprint => JobPhase::Fingerprint,
                CorePhase::Verify => JobPhase::Verify,
                CorePhase::FolderRules => JobPhase::FolderRules,
                CorePhase::AdCheck => JobPhase::AdCheck,
                CorePhase::ThumbsGc => JobPhase::ThumbsGc,
                CorePhase::RestoreIndex => JobPhase::RestoreIndex,
            },
            queued: p.queued as u64,
            running: p.running as u64,
            done: p.done as u64,
            failed: p.failed as u64,
        })
        .collect();
    JobsSummary {
        queued: (
            s.queued[0] as u64,
            s.queued[1] as u64,
            s.queued[2] as u64,
            s.queued[3] as u64,
        ),
        running: s.running as u64,
        failed: s.failed as u64,
        paused: s.paused,
        applying_folder_rules,
        phases,
    }
}

pub(crate) fn volume(v: roots::Volume, mount: Option<&Path>) -> Result<VolumeDto, IpcError> {
    Ok(VolumeDto {
        id: VolumeId(v.id.0),
        serial_hex: format!("{:08x}", v.info.serial),
        label: v.info.label,
        mount_path: mount.map(crate::error::path_string).transpose()?,
        online: mount.is_some(),
        bus_type: enum_value(v.info.bus_type.as_str())?,
        seek_penalty: v.info.seek_penalty,
    })
}

// 旧服务只返回基本字段。按本页稳定建议 ID 一次补齐来源，避免按作品逐条查询。
fn providers(
    service: &crate::state::Service,
    items: impl Iterator<Item = i64>,
) -> Result<std::collections::HashMap<i64, String>, IpcError> {
    let ids = serde_json::json!(items.collect::<Vec<_>>()).to_string();
    service.db.read(|conn|{
 let mut stmt=conn.prepare("SELECT id,source_provider FROM tag_suggestions WHERE id IN (SELECT value FROM json_each(?1)) AND source_provider IS NOT NULL")?;
 let rows=stmt.query_map([ids],|r|Ok((r.get(0)?,r.get(1)?)))?;
 Ok(rows.collect::<Result<_,_>>()?)
}).map_err(crate::error::database)
}
fn suggestion(
    row: benzi_ipc::SuggestionDto,
    sources: &mut std::collections::HashMap<i64, String>,
) -> benzi_ipc::sourced::SuggestionDto {
    benzi_ipc::sourced::SuggestionDto {
        id: row.id,
        namespace: row.namespace,
        name: row.name,
        confidence: row.confidence,
        origin: row.origin,
        source_provider: sources.remove(&row.id),
    }
}
/// 返回单件作品的建议来源。
pub(crate) fn sourced_items(
    service: &crate::state::Service,
    items: Vec<benzi_ipc::SuggestionDto>,
) -> Result<Vec<benzi_ipc::sourced::SuggestionDto>, IpcError> {
    let mut sources = providers(service, items.iter().map(|r| r.id))?;
    Ok(items
        .into_iter()
        .map(|r| suggestion(r, &mut sources))
        .collect())
}
/// 返回建议页及来源。
pub(crate) fn sourced_page(
    service: &crate::state::Service,
    page: benzi_ipc::SuggestionsPage,
) -> Result<benzi_ipc::sourced::SuggestionsPage, IpcError> {
    use benzi_ipc::sourced;
    let mut sources = providers(
        service,
        page.works.iter().flat_map(|w| w.items.iter().map(|r| r.id)),
    )?;
    Ok(sourced::SuggestionsPage {
        next: page.next,
        works: page
            .works
            .into_iter()
            .map(|w| sourced::WorkSuggestionsDto {
                work_id: w.work_id,
                title: w.title,
                cover_rev: w.cover_rev,
                edition_id: w.edition_id,
                items: w
                    .items
                    .into_iter()
                    .map(|r| suggestion(r, &mut sources))
                    .collect(),
            })
            .collect(),
    })
}
