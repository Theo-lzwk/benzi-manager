use benzi_core::{
    db::{
        repo::{editions, history, EditionId, VolumeId},
        LibraryDb,
    },
    error::DbError,
};
use rusqlite::params;

fn setup() -> (tempfile::TempDir, LibraryDb) {
    let temp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(temp.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,11,0),(2,22,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'synthetic-a','Synthetic A',0),(2,2,'synthetic-b','Synthetic B',0);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES (1,'Synthetic work','synthetic work',0,0),(2,'B','b',0,0),(3,'C','c',0,0);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             VALUES (1,1,1,'edition-a','Synthetic A','folder',10,20,25,'ok',0,0,1),
                    (2,2,2,'edition-b','Synthetic B','folder',10,20,25,'ok',0,0,1),
                    (3,3,1,'edition-c','Synthetic C','folder',10,20,25,'missing',0,0,1);",
        )?;
        Ok(())
    })
    .unwrap();
    (temp, db)
}

fn progress(page: i64, count: i64, at: i64) -> editions::Progress {
    editions::Progress {
        edition_id: EditionId(1),
        page,
        page_count: count,
        updated_at: at,
    }
}

fn open(db: &LibraryDb, count: u32, at: i64) -> u32 {
    db.write(move |tx| history::open(tx, EditionId(1), count, at))
        .unwrap()
}

fn list(
    db: &LibraryDb,
    limit: i64,
    before: Option<history::HistoryCursor>,
) -> history::HistoryPage {
    db.read(|conn| history::list(conn, before, limit, |volume| volume == VolumeId(1)))
        .unwrap()
}

fn session_count(db: &LibraryDb) -> i64 {
    db.read(|conn| Ok(conn.query_row("SELECT count(*) FROM reading_sessions", [], |r| r.get(0))?))
        .unwrap()
}

#[test]
fn open_resumes_strictly_within_thirty_minutes_and_starts_at_saved_page() {
    let (_temp, db) = setup();
    let start = 100_000;
    assert_eq!(open(&db, 25, start), 0);
    assert_eq!(session_count(&db), 1);
    let at = start + 12_000;
    db.write(move |tx| history::set_progress(tx, progress(8, 25, at)))
        .unwrap();
    assert_eq!(open(&db, 25, at + 1_799_999), 8);
    assert_eq!(session_count(&db), 1);
    assert_eq!(open(&db, 6, at + 1_800_000), 5);
    assert_eq!(session_count(&db), 2);
    assert_eq!(open(&db, 25, at + 3_600_001), 8);
    assert_eq!(session_count(&db), 3);
    db.read(|conn| {
        let second = conn.query_row(
            "SELECT started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned
             FROM reading_sessions WHERE id=2",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )?;
        assert_eq!(
            second,
            (at + 1_800_000, at + 1_800_000, 5i64, 5i64, 5i64, 6i64, 0i64)
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn progress_tracks_turns_maximum_and_heartbeat_and_recreates_deleted_session() {
    let (_temp, db) = setup();
    open(&db, 25, 0);
    for (page, count, at) in [(5, 25, 12_000), (2, 30, 20_000), (2, 35, 40_000)] {
        db.write(move |tx| history::set_progress(tx, progress(page, count, at)))
            .unwrap();
    }
    let page = list(&db, 1, None);
    let row = &page.entries[0];
    assert_eq!((row.started_at, row.ended_at), (0, 40_000));
    assert_eq!(
        (
            row.start_page,
            row.end_page,
            row.max_page,
            row.page_count,
            row.pages_turned
        ),
        (0, 2, 5, 35, 2)
    );
    assert!(page.next.is_none());

    let id = row.session_id;
    db.write(move |tx| history::delete(tx, &[id, -1, id]))
        .unwrap();
    assert_eq!(session_count(&db), 0);
    db.write(|tx| history::set_progress(tx, progress(3, 35, 41_000)))
        .unwrap();
    assert_eq!(session_count(&db), 1);
    db.write(|tx| history::set_progress(tx, progress(3, 35, 51_000)))
        .unwrap();
    let page = list(&db, 1, None);
    let row = &page.entries[0];
    assert_eq!(
        (
            row.started_at,
            row.ended_at,
            row.start_page,
            row.end_page,
            row.max_page,
            row.pages_turned
        ),
        (41_000, 51_000, 3, 3, 3, 0)
    );

    db.write(|tx| {
        tx.execute("DELETE FROM editions WHERE id=1", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(session_count(&db), 0);
}

#[test]
fn failed_session_write_rolls_back_progress_and_leaves_session_unchanged() {
    let (_temp, db) = setup();
    open(&db, 25, 0);
    db.write(|tx| {
        history::set_progress(tx, progress(5, 25, 10_000))?;
        tx.execute_batch(
            "CREATE TRIGGER fail_session BEFORE UPDATE ON reading_sessions
             WHEN (SELECT page FROM progress WHERE edition_id=OLD.edition_id)=8
             BEGIN SELECT RAISE(ABORT, 'synthetic session write failure'); END;",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(db
        .write(|tx| history::set_progress(tx, progress(8, 40, 20_000)))
        .is_err());
    assert_eq!(
        db.read(|conn| editions::get_progress(conn, EditionId(1)))
            .unwrap(),
        Some(progress(5, 25, 10_000))
    );
    let page = list(&db, 1, None);
    let row = &page.entries[0];
    assert_eq!(
        (
            row.ended_at,
            row.end_page,
            row.max_page,
            row.page_count,
            row.pages_turned
        ),
        (10_000, 5, 5, 25, 1)
    );
}

#[test]
fn history_paginates_timestamp_ties_and_checks_duration_and_availability() {
    let (_temp, db) = setup();
    db.write(|tx| {
        for (id, edition, ended, duration) in [
            (1, 1, 20_000, 12_000), (2, 2, 20_000, 10_000),
            (3, 3, 20_001, 10_000), (4, 1, 20_002, 9_999), (5, 1, 20_000, 10_000),
        ] {
            tx.execute(
                "INSERT INTO reading_sessions(id,edition_id,started_at,ended_at,start_page,end_page,max_page,page_count)
                 VALUES (?1,?2,?3,?4,0,0,0,25)",
                params![id, edition, ended - duration, ended],
            )?;
        }
        Ok(())
    }).unwrap();
    let first = list(&db, 2, None);
    assert_eq!(
        first
            .entries
            .iter()
            .map(|r| (r.session_id, r.available))
            .collect::<Vec<_>>(),
        [(3, false), (5, true)]
    );
    assert_eq!(
        first.next,
        Some(history::HistoryCursor {
            ended_at: 20_000,
            id: 5
        })
    );
    assert_eq!(first.entries[1].session_count, 2);
    let second = list(&db, 2, first.next);
    assert_eq!(
        second
            .entries
            .iter()
            .map(|r| (r.session_id, r.available))
            .collect::<Vec<_>>(),
        [(2, false)]
    );
    assert!(second.next.is_none());
    assert_eq!(list(&db, 200, None).entries.len(), 3);
    assert_eq!(session_count(&db), 5);
    db.write(|tx| history::delete(tx, &[5])).unwrap();
    assert_eq!(session_count(&db), 2);
    assert_eq!(list(&db, 200, None).entries.len(), 2);
    for limit in [-1, 0, 201] {
        assert!(matches!(
            db.read(|conn| history::list(conn, None, limit, |_| true)),
            Err(DbError::InvalidArgument(_))
        ));
    }
}

#[test]
fn history_delete_validates_size_and_clear_preserves_progress() {
    let (_temp, db) = setup();
    for size in [0, 10_001] {
        assert!(matches!(
            db.write(move |tx| history::delete(tx, &vec![0; size])),
            Err(DbError::InvalidArgument(_))
        ));
    }
    db.write(|tx| history::delete(tx, &vec![0; 10_000]))
        .unwrap();
    db.write(|tx| history::set_progress(tx, progress(5, 25, 20_000)))
        .unwrap();
    assert_eq!(session_count(&db), 1);
    db.write(history::clear).unwrap();
    assert_eq!(session_count(&db), 0);
    assert_eq!(
        db.read(|conn| editions::get_progress(conn, EditionId(1)))
            .unwrap(),
        Some(progress(5, 25, 20_000))
    );
}

#[test]
fn history_clear_does_not_reuse_ids_and_stale_delete_keeps_new_session() {
    let (_temp, db) = setup();
    for start in [20_000, 2_000_000] {
        open(&db, 25, start);
        db.write(move |tx| history::set_progress(tx, progress(5, 25, start + 10_000)))
            .unwrap();
    }
    let old_ids: Vec<_> = list(&db, 50, None)
        .entries
        .into_iter()
        .map(|entry| entry.session_id)
        .collect();
    assert_eq!(old_ids.len(), 1);

    db.write(history::clear).unwrap();
    assert_eq!(session_count(&db), 0);
    open(&db, 25, 2_020_000);
    db.write(|tx| history::set_progress(tx, progress(6, 25, 2_030_000)))
        .unwrap();
    let new_page = list(&db, 50, None);
    assert_eq!(new_page.entries.len(), 1);
    let new_id = new_page.entries[0].session_id;
    assert!(old_ids.iter().all(|&old_id| new_id > old_id));

    db.write(move |tx| history::delete(tx, &old_ids)).unwrap();
    assert_eq!(session_count(&db), 1);
    assert_eq!(list(&db, 50, None).entries[0].session_id, new_id);
}

#[test]
fn history_groups_editions_before_paging_and_deletes_all_versions() {
    let (_temp, db) = setup();
    db.write(|tx|{
tx.execute_batch("UPDATE editions SET work_id=1 WHERE id=2;
INSERT INTO reading_sessions(id,edition_id,started_at,ended_at,start_page,end_page,max_page,page_count)
VALUES(1,1,0,12000,0,3,3,25),(2,2,20000,36000,0,11,11,36);")?;
Ok(())
}).unwrap();
    let result = list(&db, 1, None);
    assert!(result.next.is_none());
    let entry = &result.entries[0];
    assert_eq!(
        (
            entry.session_count,
            entry.session_id,
            entry.ended_at,
            entry.end_page,
            entry.page_count
        ),
        (2, 2, 36000, 11, 36)
    );
    assert_eq!(session_count(&db), 2);
    db.write(|tx| history::delete(tx, &[2])).unwrap();
    assert_eq!(session_count(&db), 0);
}
