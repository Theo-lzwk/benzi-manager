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
        cover_rev: rev(&row.file, row.fingerprint, settings),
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

pub(crate) fn settings(s: settings::Settings) -> Settings {
    Settings {
        scan_threads: s.scan_threads,
        watch_quiet_secs: s.watch_quiet_secs,
        thumb_threads: s.thumb_threads,
        thumb_size: s.thumb_size,
        thumb_quality: s.thumb_quality as u8,
        heart_ratings: (
            s.heart_ratings[0] as u8,
            s.heart_ratings[1] as u8,
            s.heart_ratings[2] as u8,
        ),
    }
}

pub(crate) fn core_settings(s: Settings) -> settings::Settings {
    settings::Settings {
        scan_threads: s.scan_threads,
        watch_quiet_secs: s.watch_quiet_secs,
        thumb_threads: s.thumb_threads,
        thumb_size: s.thumb_size,
        thumb_quality: s.thumb_quality.into(),
        heart_ratings: [
            s.heart_ratings.0.into(),
            s.heart_ratings.1.into(),
            s.heart_ratings.2.into(),
        ],
    }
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
                CorePhase::ThumbsGc => JobPhase::ThumbsGc,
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
