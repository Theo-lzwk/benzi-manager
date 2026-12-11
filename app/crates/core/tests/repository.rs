use benzi_core::{
    db::{
        repo::{
            editions::{
                self, EditionFile, EditionFormat, EditionLocation, EditionStatus, EditionUpdate,
                Fingerprint, NewEdition, Progress,
            },
            folders::{self, DirKind, DirSnapshot, FolderMeaning, FolderRuleInput, RuleSource},
            jobs::{self, JobKind, JobResource, JobState, JobTarget, NewJob},
            roots::{self, BusType, NewRoot, VolumeInfo},
            scans::{self, ScanIssue, ScanMode, ScanOutcome, ScanStats},
            settings::{self, Settings},
            tags::{self, SeriesSource, TagNamespace, TagSource, WorkSeries, WorkTag},
            EditionId, RootId, ScanRunId, WorkId,
        },
        LibraryDb,
    },
    error::{DbError, ErrorCode},
};
use rusqlite::Transaction;
use serde_json::json;
use std::{
    collections::HashSet,
    sync::{Arc, Barrier},
    thread,
    time::Instant,
};
use tempfile::tempdir;

fn synthetic_volume(serial: u32) -> VolumeInfo {
    VolumeInfo {
        serial,
        guid_path: None,
        label: None,
        fs_name: None,
        bus_type: BusType::Unknown,
        seek_penalty: None,
        last_mount: None,
        last_seen_at: 1,
    }
}

fn root(tx: &Transaction<'_>, path: &str) -> Result<RootId, benzi_core::error::DbError> {
    let volume_id = roots::upsert_volume(tx, &synthetic_volume(11))?;
    roots::insert(
        tx,
        &NewRoot {
            volume_id,
            rel_path: path.to_owned(),
            display_name: "synthetic".into(),
            enabled: true,
            added_at: 1,
        },
    )
}

fn new_edition(root_id: RootId, rel_path: &str) -> NewEdition {
    NewEdition {
        location: EditionLocation {
            root_id,
            dir_id: None,
            rel_path: rel_path.into(),
            name: "ＡＢＣ测试テスト🎨".into(),
        },
        format: EditionFormat::Zip,
        file: EditionFile {
            size_bytes: 123,
            mtime_ns: 456,
            page_count: 10,
            seen_scan_id: ScanRunId(0),
        },
        fingerprint: None,
    }
}

#[test]
fn settings_and_meta_round_trip_and_invalid_keys_fall_back_individually() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path().join("合成データ🧪")).unwrap();
    assert_eq!(db.read(settings::get).unwrap(), Settings::default());
    let meta = db.read(settings::get_meta).unwrap();
    assert_eq!(meta.db_uuid.len(), 36);
    assert_eq!(meta.db_uuid.as_bytes()[14], b'4');
    assert!(matches!(
        meta.db_uuid.as_bytes()[19],
        b'8' | b'9' | b'a' | b'b'
    ));
    assert!(meta.created_at > 0);
    assert_eq!(meta.created_by_version, env!("CARGO_PKG_VERSION"));
    let other = LibraryDb::open(dir.path().join("another-synthetic-db")).unwrap();
    assert_ne!(
        other.read(settings::get_meta).unwrap().db_uuid,
        meta.db_uuid
    );

    let saved = Settings {
        library_index_copy: false,
        scan_threads: Some(8),
        watch_quiet_secs: 1,
        thumb_threads: Some(2),
        thumb_size: 320,
        thumb_quality: 99,
        heart_ratings: [1, 2, 3],
        log_level: settings::LogLevel::Info,
        suggest_auto_accept: vec![],
    };
    let input = saved.clone();
    db.write(move |tx| settings::set(tx, &input, 7)).unwrap();
    assert_eq!(db.read(settings::get).unwrap(), saved);
    assert_eq!(
        db.write(|tx| settings::set(
            tx,
            &Settings {
                thumb_quality: 101,
                ..Settings::default()
            },
            8
        ))
        .unwrap_err()
        .code(),
        ErrorCode::InvalidArgument
    );
    assert_eq!(db.read(settings::get).unwrap(), saved);

    db.write(|tx| {
        tx.execute(
            "UPDATE settings SET value=CAST(x'FF' AS TEXT) WHERE key='scan.threads'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        db.read(settings::get).unwrap(),
        Settings {
            scan_threads: None,
            ..saved
        }
    );

    db.write(|tx| {
        tx.execute_batch(
            "UPDATE settings SET value='0' WHERE key='scan.threads';
             UPDATE settings SET value='false' WHERE key='scan.watch_quiet_secs';
             UPDATE settings SET value='null' WHERE key='thumbs.threads';
             UPDATE settings SET value='[12,21,20]' WHERE key='folders.heart_ratings';
             UPDATE settings SET value='not-json' WHERE key='thumbs.quality';",
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        db.read(settings::get).unwrap(),
        Settings {
            thumb_size: 320,
            ..Settings::default()
        }
    );
}

#[test]
fn settings_accept_inclusive_bounds_and_reject_out_of_range_values() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let defaults = Settings::default();
    let lower = Settings {
        library_index_copy: false,
        scan_threads: Some(1),
        watch_quiet_secs: 1,
        thumb_threads: Some(1),
        thumb_size: 128,
        thumb_quality: 1,
        heart_ratings: [0; 3],
        log_level: settings::LogLevel::Info,
        suggest_auto_accept: vec![],
    };
    let upper = Settings {
        library_index_copy: false,
        scan_threads: Some(64),
        watch_quiet_secs: 60,
        thumb_threads: Some(64),
        thumb_size: 1024,
        thumb_quality: 100,
        heart_ratings: [20; 3],
        log_level: settings::LogLevel::Debug,
        suggest_auto_accept: vec![],
    };
    for settings in [defaults.clone(), lower, upper.clone()] {
        settings::validate(&settings).unwrap();
        let input = settings.clone();
        db.write(move |tx| settings::set(tx, &input, 1)).unwrap();
        assert_eq!(db.read(settings::get).unwrap(), settings);
    }

    macro_rules! check_invalid {
        ($key:literal, $field:ident, $($value:expr),+ $(,)?) => {
            $(
                let invalid = Settings { $field: $value, ..upper.clone() };
                assert_eq!(settings::validate(&invalid).unwrap_err().code(), ErrorCode::InvalidArgument, $key);
                let raw = json!(invalid.$field).to_string();
                db.write(move |tx| {
                    tx.execute("UPDATE settings SET value=?1 WHERE key=?2", rusqlite::params![raw, $key])?;
                    Ok(())
                }).unwrap();
                let expected = Settings { $field: defaults.$field, ..upper.clone() };
                assert_eq!(db.read(settings::get).unwrap(), expected, $key);
                let reset = upper.clone();
                db.write(move |tx| settings::set(tx, &reset, 2)).unwrap();
            )+
        };
    }
    check_invalid!("scan.threads", scan_threads, Some(0), Some(65));
    check_invalid!("scan.watch_quiet_secs", watch_quiet_secs, 0, 61);
    check_invalid!("thumbs.threads", thumb_threads, Some(0), Some(65));
    check_invalid!("thumbs.size", thumb_size, 127, 1025);
    check_invalid!("thumbs.quality", thumb_quality, 0, 101);
    check_invalid!("folders.heart_ratings", heart_ratings, [0, 21, 20]);
}

#[test]
fn volumes_upsert_and_roots_show_counts_and_cascade() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (root, volume, updated, edition) = db
        .write(|tx| {
            let root = root(tx, "合成ルート")?;
            let volume = roots::upsert_volume(tx, &synthetic_volume(u32::MAX))?;
            let updated = VolumeInfo {
                guid_path: Some("synthetic-guid".into()),
                label: Some("临时卷".into()),
                fs_name: Some("NTFS".into()),
                bus_type: BusType::Nvme,
                seek_penalty: Some(false),
                last_mount: Some("synthetic-mount".into()),
                last_seen_at: 2,
                ..synthetic_volume(u32::MAX)
            };
            assert_eq!(roots::upsert_volume(tx, &updated)?, volume);
            let ids = editions::insert_batch(tx, &[new_edition(root, "synthetic.cbz")], 10)?;
            assert_eq!(
                editions::mark_missing_unseen(tx, root, ScanRunId(2), 11)?,
                1
            );
            assert!(roots::update_scan_times(tx, root, Some(10), Some(11))?);
            Ok((root, volume, updated, ids[0]))
        })
        .unwrap();
    let volumes = db.read(roots::list_volumes).unwrap();
    assert_eq!(volumes.len(), 2);
    assert_eq!(volumes[1].id, volume);
    assert_eq!(volumes[1].info, updated);
    let roots = db.read(roots::list).unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(
        db.read(|c| roots::get(c, root)).unwrap().as_ref(),
        roots.first()
    );
    assert_eq!((roots[0].edition_count, roots[0].missing_count), (1, 1));
    assert_eq!(roots[0].last_full_scan_at, Some(10));
    assert_eq!(roots[0].last_check_at, Some(11));
    db.write(move |tx| roots::delete(tx, root)).unwrap();
    assert_eq!(db.read(|c| editions::get(c, edition)).unwrap(), None);
    let count: i64 = db
        .read(|c| Ok(c.query_row("SELECT count(*) FROM works", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn directory_subtrees_use_literal_segment_boundaries_and_rules_preserve_manual() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (root, ancestor, rule) = db
        .write(|tx| {
            let root = root(tx, "")?;
            let mut sample = DirSnapshot {
                root_id: root,
                parent_id: None,
                rel_path: "合成%_Ａ📚".into(),
                mtime_ns: 10,
                kind: DirKind::Category,
                image_count: 0,
                subdir_count: 1,
                seen_scan_id: ScanRunId(1),
            };
            let ancestor = folders::upsert_dirs(tx, &[sample.clone()])?[0];
            sample.mtime_ns = 20;
            assert_eq!(folders::upsert_dirs(tx, &[sample.clone()])?, [ancestor]);

            let path = sample.rel_path.clone();
            sample.rel_path = format!("{path}/子テスト");
            sample.parent_id = Some(ancestor);
            sample.kind = DirKind::Book;
            folders::upsert_dirs(tx, &[sample.clone()])?;
            sample.rel_path = format!("{path}suffix");
            sample.parent_id = None;
            folders::upsert_dirs(tx, &[sample.clone()])?;
            sample.rel_path = "合成XYＡ📚/child".into();
            folders::upsert_dirs(tx, &[sample.clone()])?;
            sample.rel_path = "../outside".into();
            assert_eq!(
                folders::upsert_dirs(tx, &[sample]).unwrap_err().code(),
                ErrorCode::InvalidArgument
            );

            let mut rule = FolderRuleInput {
                root_id: root,
                rel_path: path,
                meaning: FolderMeaning::Series,
                value: Some("合成系列".into()),
                source: RuleSource::Manual,
                updated_at: 15,
            };
            let rule_id = folders::upsert_rule(tx, &rule)?;
            rule.source = RuleSource::Suggested;
            rule.meaning = FolderMeaning::Ignore;
            assert_eq!(folders::upsert_rule(tx, &rule)?, rule_id);
            Ok((root, ancestor, rule_id))
        })
        .unwrap();
    let dirs = db.read(|c| folders::list_dirs(c, root)).unwrap();
    assert_eq!(dirs.len(), 4);
    let subtree = db
        .read(|c| folders::list_subtree(c, root, "合成%_Ａ📚"))
        .unwrap();
    assert_eq!(subtree.len(), 2);
    assert_eq!(subtree[0].id, ancestor);
    assert_eq!(subtree[0].snapshot.mtime_ns, 20);
    assert_eq!(subtree[1].snapshot.kind, DirKind::Book);
    let rules = db.read(|c| folders::list_rules(c, root)).unwrap();
    assert_eq!(rules[0].id, rule);
    assert_eq!(rules[0].rule.meaning, FolderMeaning::Series);
    db.write(move |tx| {
        folders::delete_subtree(tx, root, "合成%_Ａ📚")?;
        assert!(folders::delete_rule(tx, rule)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(db.read(|c| folders::list_dirs(c, root)).unwrap().len(), 2);
    assert!(db
        .read(|c| folders::list_rules(c, root))
        .unwrap()
        .is_empty());
}

#[test]
fn editions_relink_latest_missing_and_keep_work_rating_tags_and_progress() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (old, new_root, scan, ids, work, fp, tag) = db
        .write(|tx| {
            let old = root(tx, "source")?;
            let new_root = root(tx, "destination")?;
            let scan = scans::start(tx, new_root, ScanMode::Incremental, 4, 30)?;
            let fp = Fingerprint {
                bytes: [11; 16],
                algorithm: 1,
            };
            let mut one = new_edition(old, "合成%_🐈/前編Ａ.zip");
            one.fingerprint = Some(fp);
            let mut two = one.clone();
            two.location.rel_path = "合成%_🐈/後編Ｂ.zip".into();
            two.fingerprint = None;
            let mut copy = one.clone();
            copy.location.rel_path = "合成%_🐈copy.zip".into();
            let ids = editions::insert_batch(tx, &[one, two.clone(), copy], 1)?;
            editions::set_fingerprint(tx, ids[1], Some(fp), 2)?;
            let update = EditionUpdate {
                id: ids[1],
                file: EditionFile {
                    page_count: 13,
                    seen_scan_id: scan,
                    ..two.file
                },
            };
            assert_eq!(editions::update_batch(tx, &[update], 3)?, 1);
            assert_eq!(
                editions::mark_missing_subtree(tx, old, "合成%_🐈/前編Ａ.zip", 10)?,
                1
            );
            assert_eq!(editions::mark_missing_subtree(tx, old, "合成%_🐈", 20)?, 1);
            let work = editions::get(tx, ids[1])?.unwrap().work_id;
            tx.execute(
                "UPDATE works SET rating=17,rating_source='manual' WHERE id=?1",
                [work],
            )?;
            let tag = tags::get_or_create(tx, TagNamespace::Personal, " テスト中文Ａ🎨 ", 5)?;
            tags::add(
                tx,
                WorkTag {
                    work_id: work,
                    tag_id: tag,
                    source: TagSource::Manual,
                    confidence: 1.0,
                    confirmed: true,
                    created_at: 5,
                },
            )?;
            editions::set_progress(
                tx,
                Progress {
                    edition_id: ids[1],
                    page: 7,
                    page_count: 13,
                    updated_at: 7,
                },
            )?;
            Ok((old, new_root, scan, ids, work, fp, tag))
        })
        .unwrap();
    let candidates = db
        .read(|c| editions::find_missing(c, fp, EditionFormat::Zip))
        .unwrap();
    assert_eq!(
        candidates.iter().map(|e| e.id).collect::<Vec<_>>(),
        [ids[1], ids[0]]
    );
    assert!(db
        .read(|c| editions::find_missing(c, fp, EditionFormat::Cbz))
        .unwrap()
        .is_empty());
    let same_content = Fingerprint { algorithm: 2, ..fp };
    assert!(db
        .read(|c| editions::find_missing(c, same_content, EditionFormat::Zip))
        .unwrap()
        .is_empty());
    let moved_path = "合成📚/移動後Ａ.zip";
    let moved = db
        .write(move |tx| {
            let mut item = new_edition(new_root, moved_path);
            item.location.name = "移動後Ａ".into();
            item.fingerprint = Some(fp);
            item.file.seen_scan_id = scan;
            item.file.page_count = 13;
            editions::relink(tx, &item, 35)
        })
        .unwrap();
    assert_eq!(moved, Some(ids[1]));
    let after = db.read(|c| editions::get(c, ids[1])).unwrap().unwrap();
    assert_eq!(after.work_id, work);
    assert_eq!(after.location.root_id, new_root);
    assert_eq!(after.location.rel_path, moved_path);
    assert_eq!(after.location.name, "移動後Ａ");
    assert_eq!(
        (after.status, after.missing_since),
        (EditionStatus::Ok, None)
    );
    assert_eq!(after.added_at, 1);
    assert_eq!(
        db.read(|c| editions::get(c, ids[2]))
            .unwrap()
            .unwrap()
            .status,
        EditionStatus::Ok
    );
    assert_eq!(
        db.read(|c| editions::get(c, ids[0]))
            .unwrap()
            .unwrap()
            .missing_since,
        Some(10)
    );
    assert_eq!(
        db.read(|c| scans::list_issues(c, scan)).unwrap()[0].code,
        ErrorCode::Conflict
    );
    let proc = db
        .read(|c| editions::get_progress(c, ids[1]))
        .unwrap()
        .unwrap();
    assert_eq!(proc.page, 7);
    let cards = db
        .read(|c| editions::cards_by_work_ids(c, &[WorkId(-1), work, work]))
        .unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(cards[0], cards[1]);
    assert_eq!(cards[0].title, "ＡＢＣ测试テスト🎨");
    assert_eq!(cards[0].rating, Some(17));
    assert_eq!(cards[0].tags[0].id, tag);
    assert_eq!(cards[0].progress, Some(proc));
    let (title_norm, search_key): (String, String) = db
        .read(|c| {
            Ok(c.query_row(
                "SELECT title_norm,search_key FROM works WHERE id=?1",
                [work],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(title_norm, "abc测试テスト🎨");
    assert_eq!(search_key, "abc测试てすと🎨");
    let cards = db
        .read(|c| editions::cards_by_edition_ids(c, &[ids[2], ids[0], ids[1]]))
        .unwrap();
    assert_eq!(
        cards.iter().map(|card| card.edition_id).collect::<Vec<_>>(),
        [ids[2], ids[0], ids[1]]
    );
    assert_eq!(
        db.read(|c| roots::get(c, old))
            .unwrap()
            .unwrap()
            .missing_count,
        1
    );

    db.write(move |tx| {
        let mut item = new_edition(new_root, "another-copy.zip");
        item.fingerprint = Some(Fingerprint {
            bytes: [99; 16],
            algorithm: 1,
        });
        editions::set_fingerprint(tx, ids[2], item.fingerprint, 40)?;
        assert_eq!(editions::relink(tx, &item, 41)?, None);
        assert_eq!(editions::insert_batch(tx, &[item], 41)?.len(), 1);
        Ok(())
    })
    .unwrap();
}

#[test]
fn tag_priority_and_vetoes_and_series_are_applied_in_writes() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (work, tag, folder_tag, edition) = db
        .write(|tx| {
            let root = root(tx, "")?;
            let edition = editions::insert_batch(tx, &[new_edition(root, "one.cbz")], 1)?[0];
            let work = editions::get(tx, edition)?.unwrap().work_id;
            let tag = tags::get_or_create(tx, TagNamespace::Personal, "　ＡＢＣ_日本中文🎨　", 2)?;
            let normalized = tags::get_or_create(tx, TagNamespace::Personal, "abc_日本中文🎨", 3)?;
            assert_eq!(tag, normalized);
            assert_ne!(
                tag,
                tags::get_or_create(tx, TagNamespace::Author, "abc_日本中文🎨", 4)?
            );
            let mut link = WorkTag {
                work_id: work,
                tag_id: tag,
                source: TagSource::Filename,
                confidence: 0.5,
                confirmed: false,
                created_at: 5,
            };
            assert!(tags::add(tx, link)?);
            for source in [TagSource::Folder, TagSource::Rule, TagSource::Plugin] {
                assert!(tags::add(tx, WorkTag { source, ..link })?);
            }
            assert!(!tags::add(tx, link)?);
            assert!(tags::remove(tx, work, tag, 6)?);
            assert!(tags::is_vetoed(tx, work, tag)?);
            assert!(!tags::add(tx, link)?);
            link.source = TagSource::Manual;
            assert!(tags::add(tx, link)?);
            assert!(!tags::is_vetoed(tx, work, tag)?);
            assert!(!tags::add(
                tx,
                WorkTag {
                    source: TagSource::Plugin,
                    ..link
                }
            )?);
            assert!(tags::remove(tx, work, tag, 7)?);
            assert!(!tags::is_vetoed(tx, work, tag)?);
            tags::add(tx, link)?;

            let folder_tag = tags::get_or_create(tx, TagNamespace::Personal, "folder-only", 8)?;
            tags::add(
                tx,
                WorkTag {
                    tag_id: folder_tag,
                    source: TagSource::Folder,
                    ..link
                },
            )?;
            assert_eq!(tags::delete_source(tx, work, TagSource::Folder)?, 1);

            let series =
                tags::get_or_create_series(tx, "　Ｓｅｒｉｅｓ🎨", SeriesSource::Folder, 10)?;
            assert_eq!(
                series,
                tags::get_or_create_series(tx, "series🎨", SeriesSource::Folder, 11)?
            );
            let mut link = WorkSeries {
                work_id: work,
                series_id: series,
                ordinal: Some(2.5),
                source: SeriesSource::Folder,
            };
            assert!(tags::set_series(tx, link)?);
            let ordinal: f64 = tx.query_row(
                "SELECT ordinal FROM work_series WHERE work_id=?1",
                [work],
                |r| r.get(0),
            )?;
            assert_eq!(ordinal, 2.5);
            assert_eq!(
                tags::delete_series_source(tx, work, SeriesSource::Folder)?,
                1
            );
            link.source = SeriesSource::Manual;
            assert!(tags::set_series(tx, link)?);
            assert!(!tags::set_series(
                tx,
                WorkSeries {
                    source: SeriesSource::Folder,
                    ordinal: Some(3.0),
                    ..link
                }
            )?);
            assert_eq!(
                tags::delete_series_source(tx, work, SeriesSource::Folder)?,
                0
            );
            Ok((work, tag, folder_tag, edition))
        })
        .unwrap();
    assert!(!db.read(|c| tags::is_vetoed(c, work, folder_tag)).unwrap());
    let found = db
        .read(|c| tags::list(c, Some(TagNamespace::Personal), Some("ＡＢＣ_日"), 1))
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "　ＡＢＣ_日本中文🎨　");
    assert_eq!((found[0].id, found[0].work_count), (tag, 1));
    let cards = db
        .read(|c| editions::cards_by_edition_ids(c, &[edition]))
        .unwrap();
    assert_eq!(cards[0].tags.len(), 1);
    assert_eq!(cards[0].tags[0].source, TagSource::Manual);
}

#[test]
fn scan_runs_write_all_statistics_and_issues() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let scan = db
        .write(|tx| {
            let root = root(tx, "")?;
            let scan = scans::start(tx, root, ScanMode::Full, 4, 100)?;
            scans::append_issues(
                tx,
                scan,
                &[
                    ScanIssue {
                        rel_path: "".into(),
                        code: ErrorCode::PathNotUnicode,
                        detail: None,
                    },
                    ScanIssue {
                        rel_path: "合成データ✨".into(),
                        code: ErrorCode::CorruptFile,
                        detail: Some("synthetic".into()),
                    },
                ],
            )?;
            let stats = ScanStats {
                dirs_checked: 9,
                dirs_changed: 8,
                editions_added: 7,
                editions_updated: 6,
                editions_missing: 5,
                editions_relinked: 4,
                issues: 2,
            };
            assert!(scans::finish(
                tx,
                scan,
                ScanOutcome::Partial,
                110,
                10,
                stats
            )?);
            assert!(!scans::finish(
                tx,
                scan,
                ScanOutcome::Ok,
                111,
                11,
                ScanStats::default()
            )?);
            Ok(scan)
        })
        .unwrap();
    let issues = db.read(|c| scans::list_issues(c, scan)).unwrap();
    assert_eq!(issues[0].code, ErrorCode::PathNotUnicode);
    assert_eq!(issues[1].rel_path, "合成データ✨");
    let stats = db.read(|c| Ok(c.query_row(
        "SELECT status,mode,threads,started_at,finished_at,duration_ms,dirs_checked,dirs_changed,
         editions_added,editions_updated,editions_missing,editions_relinked,issues FROM scan_runs WHERE id=?1",
        [scan],
        |r| {
            let text: (String, String) = (r.get(0)?, r.get(1)?);
            let nums = (2..13).map(|i| r.get::<_, i64>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((text, nums))
        },
    )?)).unwrap();
    assert_eq!(
        stats,
        (
            ("partial".into(), "full".into()),
            vec![4, 100, 110, 10, 9, 8, 7, 6, 5, 4, 2]
        )
    );
}

fn job(key: Option<&str>, priority: u8, resource: JobResource) -> NewJob {
    NewJob {
        kind: JobKind::Cover,
        priority,
        resource,
        target: Some(JobTarget::Edition(EditionId(42))),
        dedupe_key: key.map(str::to_owned),
        payload: Some(json!({"synthetic": true})),
        max_attempts: 3,
        not_before: None,
    }
}

#[test]
fn deleting_a_root_cancels_its_queued_jobs_without_reusing_its_id() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (removed, queued, deferred, running, other_root, other_kind) = db
        .write(|tx| {
            let retained = root(tx, "retained-root")?;
            let removed = root(tx, "synthetic-root")?;
            let resource = JobResource::Cpu;
            let scan = NewJob {
                kind: JobKind::ScanFull,
                target: Some(JobTarget::Root(removed)),
                ..job(None, 3, resource)
            };
            let running = jobs::enqueue(tx, &scan, 1)?;
            assert_eq!(jobs::take_next(tx, &[resource], 2)?.unwrap().id, running);
            let queued = jobs::enqueue(tx, &scan, 3)?;
            let deferred = jobs::enqueue(
                tx,
                &NewJob {
                    not_before: Some(100),
                    ..scan.clone()
                },
                3,
            )?;
            let other_root = jobs::enqueue(
                tx,
                &NewJob {
                    target: Some(JobTarget::Root(retained)),
                    ..scan
                },
                3,
            )?;
            let other_kind = jobs::enqueue(
                tx,
                &NewJob {
                    target: Some(JobTarget::Edition(EditionId(removed.0))),
                    ..job(None, 3, resource)
                },
                3,
            )?;
            Ok((removed, queued, deferred, running, other_root, other_kind))
        })
        .unwrap();

    let result = db.write(move |tx| {
        assert!(roots::delete(tx, removed)?);
        Err::<(), _>(DbError::InvalidArgument("测试回滚"))
    });
    assert_eq!(result.unwrap_err().code(), ErrorCode::InvalidArgument);
    db.read(|conn| {
        assert!(roots::get(conn, removed)?.is_some());
        assert_eq!(jobs::get(conn, queued)?.unwrap().state, JobState::Queued);
        Ok(())
    })
    .unwrap();

    let replacement = db
        .write(move |tx| {
            assert!(roots::delete(tx, removed)?);
            root(tx, "synthetic-root")
        })
        .unwrap();
    assert!(replacement.0 > removed.0);
    db.read(|conn| {
        assert!(roots::get(conn, removed)?.is_none());
        for id in [queued, deferred] {
            let cancelled = jobs::get(conn, id)?.unwrap();
            assert_eq!(cancelled.state, JobState::Cancelled);
            assert_eq!(cancelled.task.target, Some(JobTarget::Root(removed)));
            assert_eq!(cancelled.finished_at, Some(cancelled.updated_at));
        }
        assert_eq!(jobs::get(conn, running)?.unwrap().state, JobState::Running);
        for id in [other_root, other_kind] {
            assert_eq!(jobs::get(conn, id)?.unwrap().state, JobState::Queued);
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn jobs_dedupe_pick_backoff_offline_startup_and_retention() {
    const DAY_MS: i64 = 86_400_000;
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let (candidate, deferred, io_job, failed_at) = db
        .write(|tx| {
            let cpu = JobResource::Cpu;
            assert_eq!(
                jobs::enqueue(tx, &job(None, 0, cpu), 10)
                    .unwrap_err()
                    .code(),
                ErrorCode::InvalidArgument
            );
            let candidate = jobs::enqueue(tx, &job(Some("cover:42"), 3, cpu), 10)?;
            assert_eq!(
                jobs::set_priority(tx, "cover:42", 0, 11)
                    .unwrap_err()
                    .code(),
                ErrorCode::InvalidArgument
            );
            let mut duplicate = job(Some("cover:42"), 1, JobResource::Db);
            duplicate.payload = None;
            assert_eq!(jobs::enqueue(tx, &duplicate, 11)?, candidate);
            let peer = jobs::enqueue(tx, &job(None, 1, cpu), 12)?;
            let deferred = jobs::enqueue(
                tx,
                &NewJob {
                    not_before: Some(100),
                    ..job(None, 1, cpu)
                },
                13,
            )?;
            let io = JobResource::Io(benzi_core::db::repo::VolumeId(9));
            let io_job = jobs::enqueue(tx, &job(None, 1, io), 14)?;
            assert_eq!(jobs::take_next(tx, &[], 20)?, None);

            let picked = jobs::take_next(tx, &[cpu], 20)?.unwrap();
            assert_eq!(
                (picked.id, picked.state, picked.attempts, picked.started_at),
                (candidate, JobState::Running, 0, Some(20))
            );
            assert_eq!(picked.task.resource, cpu);
            assert_eq!(picked.task.payload, Some(json!({"synthetic": true})));
            assert_eq!(
                jobs::enqueue(tx, &job(Some("cover:42"), 1, cpu), 21)?,
                candidate
            );
            assert!(jobs::set_priority(tx, "cover:42", 2, 22)?);
            jobs::set_checkpoint(tx, candidate, Some(&json!({"offset": 10})), 23)?;
            assert_eq!(
                jobs::fail(tx, candidate, ErrorCode::Io, 25)?,
                Some(JobState::Queued)
            );
            let row = jobs::get(tx, candidate)?.unwrap();
            assert_eq!((row.task.not_before, row.attempts), (Some(20_025), 1));
            assert_eq!(row.last_error, Some(ErrorCode::Io));
            assert_eq!(jobs::take_next(tx, &[cpu], 26)?.unwrap().id, peer);
            assert!(jobs::complete(tx, peer, 27)?);
            assert!(jobs::take_next(tx, &[cpu], 99)?.is_none());
            assert_eq!(jobs::take_next(tx, &[cpu], 100)?.unwrap().id, deferred);
            assert_eq!(jobs::take_next(tx, &[io], 101)?.unwrap().id, io_job);
            assert!(jobs::return_offline(tx, io_job, 102)?);
            let offline = jobs::get(tx, io_job)?.unwrap();
            assert_eq!(
                (offline.state, offline.attempts, offline.task.not_before),
                (JobState::Queued, 0, None)
            );
            assert_eq!(offline.last_error, Some(ErrorCode::LibraryOffline));
            assert_eq!(jobs::requeue_running(tx, 103)?, 1);
            let deferred_result = jobs::get(tx, deferred)?.unwrap();
            assert_eq!(
                (deferred_result.state, deferred_result.started_at),
                (JobState::Queued, None)
            );
            assert_eq!(jobs::take_next(tx, &[cpu], 20_024)?.unwrap().id, deferred);
            assert!(jobs::complete(tx, deferred, 20_024)?);
            let restarted = jobs::take_next(tx, &[cpu], 20_025)?.unwrap();
            assert_eq!((restarted.id, restarted.attempts), (candidate, 1));
            assert_eq!(restarted.checkpoint, Some(json!({"offset": 10})));
            assert_eq!(
                jobs::fail(tx, candidate, ErrorCode::LibraryOffline, 20_026)?,
                Some(JobState::Queued)
            );
            assert_eq!(jobs::take_next(tx, &[cpu], 20_027)?.unwrap().attempts, 1);
            assert_eq!(
                jobs::fail(tx, candidate, ErrorCode::Timeout, 20_028)?,
                Some(JobState::Queued)
            );
            assert_eq!(
                jobs::get(tx, candidate)?.unwrap().task.not_before,
                Some(60_028)
            );
            assert!(jobs::take_next(tx, &[cpu], 60_027)?.is_none());
            assert_eq!(jobs::take_next(tx, &[cpu], 60_028)?.unwrap().attempts, 2);
            let failed_at = 60_029;
            assert_eq!(
                jobs::fail(tx, candidate, ErrorCode::Io, failed_at)?,
                Some(JobState::Failed)
            );
            assert_eq!(jobs::get(tx, candidate)?.unwrap().attempts, 3);
            assert_ne!(
                jobs::enqueue(tx, &job(Some("cover:42"), 3, cpu), failed_at)?,
                candidate
            );
            Ok((candidate, deferred, io_job, failed_at))
        })
        .unwrap();
    let summary = db.read(|c| jobs::summary(c, true)).unwrap();
    assert_eq!(summary.queued, [0, 1, 0, 1]);
    assert_eq!(
        (summary.running, summary.failed, summary.paused),
        (0, 1, true)
    );
    db.write(move |tx| {
        assert_eq!(jobs::prune(tx, 7 * DAY_MS + 27)?, 0);
        assert_eq!(jobs::prune(tx, 8 * DAY_MS)?, 2);
        assert!(jobs::get(tx, deferred)?.is_none());
        assert!(jobs::get(tx, candidate)?.is_some());
        assert_eq!(jobs::prune(tx, failed_at + 30 * DAY_MS + 1)?, 1);
        assert!(jobs::get(tx, candidate)?.is_none());
        assert!(jobs::get(tx, io_job)?.is_some());
        Ok(())
    })
    .unwrap();
}

#[test]
fn concurrent_job_pickers_claim_each_job_once() {
    let dir = tempdir().unwrap();
    let db = Arc::new(LibraryDb::open(dir.path()).unwrap());
    db.write(|tx| {
        for _ in 0..55 {
            jobs::enqueue(tx, &job(None, 2, JobResource::Cpu), 1)?;
        }
        Ok(())
    })
    .unwrap();
    let start = Arc::new(Barrier::new(8));
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let (db, start) = (Arc::clone(&db), Arc::clone(&start));
            thread::spawn(move || {
                start.wait();
                let mut items = Vec::new();
                while let Some(job) = db
                    .write(|tx| jobs::take_next(tx, &[JobResource::Cpu], 2))
                    .unwrap()
                {
                    items.push(job.id);
                }
                items
            })
        })
        .collect();
    let claimed: Vec<_> = workers
        .into_iter()
        .flat_map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(claimed.len(), 55);
    assert_eq!(claimed.iter().copied().collect::<HashSet<_>>().len(), 55);
    assert_eq!(
        db.read(|conn| jobs::summary(conn, false)).unwrap().running,
        55
    );
}

#[test]
#[ignore = "25,000 个合成版本的 release 规模测试"]
fn database_scale_25k() {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let root = db.write(|tx| root(tx, "")).unwrap();
    let start = Instant::now();
    let editions = (0..25_000).map(|i| new_edition(root, &format!("synthetic-{i}.zip")));
    db.write_batches(editions, |tx, batch| {
        editions::insert_batch(tx, batch, 1)?;
        Ok(())
    })
    .unwrap();
    let insert_time = start.elapsed();
    let tags = db
        .write(|tx| {
            [
                "synthetic-one",
                "synthetic-two",
                "synthetic-three",
                "synthetic-four",
            ]
            .map(|label| tags::get_or_create(tx, TagNamespace::Personal, label, 2))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
        })
        .unwrap();
    let all: Vec<WorkId> = db
        .read(|c| {
            let mut stmt =
                c.prepare("SELECT work_id FROM editions ORDER BY added_at DESC,id DESC")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    assert_eq!(all.len(), 25_000);
    let tagging_start = Instant::now();
    db.write_batches(
        all.into_iter().take(12_500).flat_map(|work_id| {
            tags.iter().map(move |&tag_id| WorkTag {
                work_id,
                tag_id,
                source: TagSource::Folder,
                confidence: 1.0,
                confirmed: false,
                created_at: 3,
            })
        }),
        |tx, batch| {
            for &tag in batch {
                tags::add(tx, tag)?;
            }
            Ok(())
        },
    )
    .unwrap();
    let tagging_time = tagging_start.elapsed();

    let read_start = Instant::now();
    let all: Vec<WorkId> = db
        .read(|c| {
            let mut stmt =
                c.prepare("SELECT work_id FROM editions ORDER BY added_at DESC,id DESC")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    let read_time = read_start.elapsed();
    let filter_start = Instant::now();
    let filtered: Vec<WorkId> = db
        .read(|c| {
            let mut stmt = c.prepare(
                "SELECT e.work_id FROM work_tags wt JOIN editions e ON e.work_id=wt.work_id
             WHERE wt.tag_id=?1 ORDER BY e.added_at DESC,e.id DESC",
            )?;
            let rows = stmt.query_map([tags[0]], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    let filter_time = filter_start.elapsed();
    assert_eq!(all.len(), 25_000);
    assert_eq!(filtered.len(), 12_500);
    drop(db); // 关闭连接后，文件大小包含回写的 WAL 内容。
    let size = dir.path().join("library.db").metadata().unwrap().len();
    println!("插入 25,000 个版本与作品 {:.2} ms；写 50,000 条标签关联 {:.2} ms；合计 {:.2} ms；取全部作品 ID {:.2} ms；按标签取作品 ID {:.2} ms；主库 {size} 字节",
        insert_time.as_secs_f64()*1000.0, tagging_time.as_secs_f64()*1000.0,
        (insert_time + tagging_time).as_secs_f64()*1000.0, read_time.as_secs_f64()*1000.0,
        filter_time.as_secs_f64()*1000.0);
}
