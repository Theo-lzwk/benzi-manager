use benzi_core::{
    db::{
        repo::{stats, EditionId, WorkId},
        LibraryDb,
    },
    error::ErrorCode,
};

const DAY: i64 = 86_400_000;

#[test]
fn stats_overview_counts_healthy_editions_and_groups_in_local_time() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let now = db
        .read(|conn| {
            Ok(
                conn.query_row("SELECT unixepoch('2026-12-06 12:00:00')*1000", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .unwrap();
    db.write(move |tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES (1,1,'synthetic','Synthetic',0);
             INSERT INTO works(id,title,title_norm,rating,created_at,updated_at) VALUES
               (1,'First','first',9,unixepoch('2026-11-30 23:30:00')*1000,0),
               (2,'Second','second',NULL,unixepoch('2026-12-01 04:00:00')*1000,0),
               (3,'Third','third',0,unixepoch('2023-12-31 12:00:00')*1000,0),
               (4,'Fourth','fourth',9,unixepoch('2024-01-01 12:00:00')*1000,0);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id) VALUES
               (1,1,1,'one.zip','One','zip',200,0,20,'ok',0,0,1),
               (2,1,1,'one.cbz','One','cbz',100,0,10,'ok',0,0,1),
               (3,2,1,'two','Two','folder',300,0,30,'ok',0,0,1),
               (4,3,1,'three','Three','folder',400,0,40,'missing',0,0,1),
               (5,4,1,'four','Four','folder',500,0,50,'unreadable',0,0,1);
             INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
               (1,'author','A','a',0),(2,'author','B','b',0),(3,'language','C','c',0);
             INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES
               (1,1,'manual',0),(2,1,'manual',0),(2,2,'manual',0),(3,3,'manual',0);
             INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned)
             SELECT 1,t-15000,t,0,4,4,20,4 FROM (SELECT unixepoch('2026-11-30 23:30:00')*1000 AS t)
             UNION ALL
             SELECT 2,t-10000,t,0,2,2,10,2 FROM (SELECT unixepoch('2026-12-01 04:00:00')*1000 AS t)
             UNION ALL
             SELECT 3,t-9999,t,0,29,29,30,29 FROM (SELECT unixepoch('2026-12-05 10:00:00')*1000 AS t);"
        )?;
        tx.execute(
            "INSERT INTO reading_sessions(edition_id,started_at,ended_at,start_page,end_page,max_page,page_count,pages_turned)
             VALUES (3,?1-11000,?1,0,3,3,30,3),(4,?2-12000,?2,0,1,1,40,1)",
            [now - 89 * DAY, now - 90 * DAY],
        )?;
        Ok(())
    }).unwrap();

    let utc = db.read(|conn| stats::overview(conn, 0, now)).unwrap();
    assert_eq!(
        (
            utc.works,
            utc.editions,
            utc.pages,
            utc.bytes,
            utc.missing_editions
        ),
        (2, 3, 60, 600, 1)
    );
    assert_eq!(
        utc.formats
            .iter()
            .map(|row| (row.format.as_str(), row.editions, row.bytes))
            .collect::<Vec<_>>(),
        [("cbz", 1, 100), ("folder", 1, 300), ("zip", 1, 200)]
    );
    assert_eq!(
        utc.ratings
            .iter()
            .map(|row| (row.half_points, row.works))
            .collect::<Vec<_>>(),
        [(None, 1), (Some(0), 1), (Some(9), 2)]
    );
    assert_eq!(utc.tags.len(), 2);
    let author = &utc.tags[0];
    assert_eq!((author.namespace.as_str(), author.total), ("author", 2));
    assert_eq!(
        author
            .top
            .iter()
            .map(|row| (row.tag.name.as_str(), row.count))
            .collect::<Vec<_>>(),
        [("A", 2), ("B", 1)]
    );
    assert_eq!(
        (
            utc.tags[1].namespace.as_str(),
            utc.tags[1].total,
            utc.tags[1].top[0].count
        ),
        ("language", 1, 1)
    );

    let months = |s: &stats::Overview| {
        s.added_by_month
            .iter()
            .map(|row| (row.month.clone(), row.works))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        months(&utc),
        [
            ("2024-01".into(), 1),
            ("2026-11".into(), 1),
            ("2026-12".into(), 1)
        ]
    );
    let plus_hour = db.read(|conn| stats::overview(conn, 60, now)).unwrap();
    assert_eq!(
        months(&plus_hour),
        [("2024-01".into(), 1), ("2026-12".into(), 2)]
    );

    let days = |s: &stats::Overview| {
        s.reading
            .days
            .iter()
            .map(|row| (row.date.clone(), row.ms, row.pages_turned))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        days(&utc),
        [
            ("2026-09-08".into(), 11000, 3),
            ("2026-11-30".into(), 15000, 4),
            ("2026-12-01".into(), 10000, 2)
        ]
    );
    assert_eq!(
        days(&plus_hour),
        [
            ("2026-09-08".into(), 11000, 3),
            ("2026-12-01".into(), 25000, 6)
        ]
    );
    let reading = utc.reading;
    assert_eq!(
        (reading.total_ms, reading.sessions, reading.pages_turned),
        (48_000, 4, 10)
    );
    assert_eq!(
        reading
            .top_works
            .iter()
            .map(|row| (row.work_id, row.edition_id, row.ms, row.sessions))
            .collect::<Vec<_>>(),
        [
            (WorkId(1), EditionId(2), 25_000, 2),
            (WorkId(3), EditionId(4), 12_000, 1),
            (WorkId(2), EditionId(3), 11_000, 1)
        ]
    );
    assert_eq!(reading.top_works[0].title, "First");
    assert_eq!(reading.top_works[0].cover_rev.len(), 16);
}

#[test]
fn stats_overview_returns_empty_totals_and_validates_utc_offset() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    for offset in [-840, 0, 840] {
        let s = db.read(|conn| stats::overview(conn, offset, 0)).unwrap();
        assert_eq!(
            (s.works, s.editions, s.pages, s.bytes, s.missing_editions),
            (0, 0, 0, 0, 0)
        );
        assert!(
            s.formats.is_empty()
                && s.ratings.is_empty()
                && s.tags.is_empty()
                && s.added_by_month.is_empty()
        );
        let r = s.reading;
        assert_eq!((r.total_ms, r.sessions, r.pages_turned), (0, 0, 0));
        assert!(r.days.is_empty() && r.top_works.is_empty());
    }
    for offset in [-841, 841] {
        assert_eq!(
            db.read(|conn| stats::overview(conn, offset, 0))
                .err()
                .unwrap()
                .code(),
            ErrorCode::InvalidArgument
        );
    }
}
