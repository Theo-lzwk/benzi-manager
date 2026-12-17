use benzi_core::{
    db::{
        repo::{editions::EditionFormat, tags, RootId, SeriesId, TagId, WorkId},
        LibraryDb,
    },
    error::ErrorCode,
    query::{
        library_count, library_facets, library_query, FacetStatus, LibraryQuery, SortKey,
        StatusFilter,
    },
};
use tempfile::TempDir;

fn seed() -> (TempDir, LibraryDb) {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,1,0);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES (1,1,'a','Synthetic A',0),(2,1,'b','Synthetic B',0),(3,1,'c','Empty',0);
             INSERT INTO works(id,title,title_norm,search_key,rating,created_at,updated_at) VALUES
             (1,'ＡＢＣ　カタカナ','abc カタカナ','abc かたかな',17,0,0),
             (2,'Blue sky','blue sky',NULL,5,0,0),
             (3,'unused:word','unused:word',NULL,NULL,0,0),
             (4,'Four','four','four',17,0,0),
             (5,'Five','five','five',17,0,0),
             (6,'Six','six','six',17,0,0),
             (7,'Seven','seven','seven',17,0,0),
             (8,'Eight','eight','eight',3,0,0),
             (9,'Nine','nine','nine',17,0,0),
             (10,'Ten','ten','ten',NULL,0,0);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             SELECT id,id,CASE id WHEN 4 THEN 2 ELSE 1 END,printf('book-%d',id),title,
                    CASE id WHEN 2 THEN 'cbz' WHEN 3 THEN 'folder' WHEN 6 THEN 'folder' ELSE 'zip' END,
                    100,0,25,CASE id WHEN 5 THEN 'missing' WHEN 9 THEN 'unreadable' ELSE 'ok' END,id,0,1
             FROM works;
             INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             VALUES (1,2,'other-a','Synthetic alt A','cbz',0,0,1,'missing',0,0,1);
             INSERT INTO tags(id,namespace,name,name_norm,created_at)
             VALUES (4,'author','Legacy Maker','legacy maker',0),(5,'personal','Unused','unused',0);
             INSERT INTO series(id,name,name_norm,source,created_at)
             VALUES (2,'Legacy Books','legacy books','folder',0),(3,'Empty Series','empty series','folder',0);",
        )?;
        // 使用真实写入路径生成标签及系列的搜索键。
        tx.execute("INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES (1,'type','Included','included',0)", [])?;
        let maker = tags::get_or_create(tx, tags::TagNamespace::Author, "カナ　Maker", 0)?;
        let theme = tags::get_or_create(tx, tags::TagNamespace::Content, "カナ Maker", 0)?;
        let series = tags::get_or_create_series(tx, "シリーズ　Ａ", tags::SeriesSource::Folder, 0)?;
        assert_eq!((maker, theme, series), (TagId(6), TagId(7), SeriesId(4)));
        tx.execute_batch(
            "INSERT INTO work_tags(work_id,tag_id,source,created_at)
             SELECT id,1,'manual',0 FROM works;
             INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES
             (1,6,'manual',0),(1,7,'manual',0),(2,4,'manual',0),(3,7,'manual',0),(5,6,'manual',0);
             INSERT INTO work_series(work_id,series_id,source)
             SELECT id,CASE WHEN id IN (2,3,7) THEN 2 ELSE 4 END,'folder' FROM works;",
        )?;
        Ok(())
    }).unwrap();
    (dir, db)
}

fn query() -> LibraryQuery<'static> {
    LibraryQuery {
        text: None,
        root: None,
        include: &[],
        exclude: &[],
        rating_min: None,
        rating_max: None,
        unrated: false,
        formats: &[],
        series_id: None,
        status: StatusFilter::All,
        sort: SortKey::Added,
        descending: false,
        seed: 1,
    }
}

fn ids(db: &LibraryDb, q: LibraryQuery<'_>) -> Vec<i64> {
    db.read(|conn| {
        let result = library_query(conn, &q)?;
        assert_eq!(library_count(conn, &q, true)?, result.len() as u64);
        Ok(result)
    })
    .unwrap()
    .into_iter()
    .map(|id| id.0)
    .collect()
}

#[test]
fn query_prefers_healthy_edition_over_older_missing_one() {
    let (_dir, db) = seed();
    let mut q = LibraryQuery {
        text: Some("title:five"),
        status: StatusFilter::Missing,
        ..query()
    };
    assert_eq!(
        db.read(|conn| library_query(conn, &q)).unwrap(),
        [WorkId(5)]
    );
    db.write(|tx| {
        tx.execute(
            "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                                  page_count,status,added_at,updated_at,seen_scan_id)
             VALUES (5,1,'other-b','Synthetic alt B','folder',0,0,1,'ok',0,0,1)",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(db.read(|conn| library_query(conn, &q)).unwrap().is_empty());
    q.status = StatusFilter::Ok;
    q.formats = &[EditionFormat::Folder];
    let facets = db.read(|conn| library_facets(conn, &q)).unwrap();
    assert_eq!(ids(&db, q), [5]);
    assert_eq!(facets.statuses, [(FacetStatus::Ok, 1)]);
}

#[test]
fn query_filters_by_rating_format_series_and_tags() {
    let (_dir, db) = seed();
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                rating_max: Some(5),
                ..query()
            }
        ),
        [2, 8]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                unrated: true,
                ..query()
            }
        ),
        [3, 10]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                formats: &[EditionFormat::Cbz, EditionFormat::Folder],
                ..query()
            }
        ),
        [2, 3, 6]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                status: StatusFilter::Missing,
                ..query()
            }
        ),
        [5]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                series_id: Some(SeriesId(2)),
                ..query()
            }
        ),
        [2, 3, 7]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                include: &[TagId(1), TagId(6), TagId(6)],
                ..query()
            }
        ),
        [1, 5]
    );
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                exclude: &[TagId(4), TagId(7)],
                ..query()
            }
        ),
        [4, 5, 6, 7, 8, 9, 10]
    );
    let combined = LibraryQuery {
        root: Some(RootId(1)),
        rating_min: Some(16),
        rating_max: Some(17),
        formats: &[EditionFormat::Zip],
        series_id: Some(SeriesId(4)),
        status: StatusFilter::Ok,
        include: &[TagId(6), TagId(7)],
        exclude: &[TagId(4), TagId(5)],
        ..query()
    };
    assert_eq!(ids(&db, combined), [1]);
    assert_eq!(
        ids(
            &db,
            LibraryQuery {
                unrated: true,
                formats: &[EditionFormat::Cbz, EditionFormat::Folder],
                series_id: Some(SeriesId(2)),
                ..query()
            }
        ),
        [3]
    );
    for q in [
        LibraryQuery {
            unrated: true,
            rating_min: Some(0),
            ..query()
        },
        LibraryQuery {
            unrated: true,
            rating_max: Some(20),
            ..query()
        },
        LibraryQuery {
            rating_min: Some(12),
            rating_max: Some(11),
            ..query()
        },
    ] {
        assert_eq!(
            db.read(|conn| library_query(conn, &q)).unwrap_err().code(),
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            db.read(|conn| library_facets(conn, &q)).unwrap_err().code(),
            ErrorCode::InvalidArgument
        );
    }
}

#[test]
fn search_matches_scopes_intersection_exclusions_and_legacy_keys() {
    let (_dir, db) = seed();
    for (text, expected) in [
        ("title:ＡＢＣ", &[1][..]),
        ("かたかな", &[1]),
        ("カナ", &[1, 3, 5]),
        ("tag:かな", &[1, 3, 5]),
        ("AUTHOR：\"かな maker\"", &[1, 5]),
        ("content:かな", &[1, 3]),
        ("circle:かな", &[]),
        ("シリーズ", &[1, 4, 5, 6, 8, 9, 10]),
        ("series:\"シリーズ a\"", &[1, 4, 5, 6, 8, 9, 10]),
        ("かたかな tag:maker series:しりーず -title:missing", &[1]),
        ("author:かな -content:maker", &[5]),
        (
            "-title:abc -tag:legacy -series:legacy",
            &[4, 5, 6, 8, 9, 10],
        ),
        ("title:\"blue sky\" tag:legacy series:legacy", &[2]),
        ("UNUSED：word", &[3]),
        ("author:　\"\"", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]),
        ("title:% title:_", &[]),
        ("title:\"x' OR 1=1 --\"", &[]),
    ] {
        assert_eq!(
            ids(
                &db,
                LibraryQuery {
                    text: Some(text),
                    ..query()
                }
            ),
            expected,
            "{text}"
        );
    }
}

#[test]
fn facets_ignore_only_their_own_filter_count_positive_buckets_and_limit_results() {
    let (_dir, db) = seed();
    let q = LibraryQuery {
        root: Some(RootId(1)),
        rating_min: Some(16),
        rating_max: Some(17),
        formats: &[EditionFormat::Zip],
        series_id: Some(SeriesId(4)),
        status: StatusFilter::Ok,
        include: &[TagId(1)],
        ..query()
    };
    let f = db.read(|c| library_facets(c, &q)).unwrap();
    assert_eq!(f.total, ids(&db, q).len() as u64);
    assert_eq!(f.total, 1);
    assert_eq!(f.formats.len(), 2);
    assert!(f.formats.contains(&(EditionFormat::Zip, 1)));
    assert!(f.formats.contains(&(EditionFormat::Folder, 1)));
    assert_eq!(
        f.statuses,
        [(FacetStatus::Missing, 1), (FacetStatus::Ok, 1)]
    );
    assert_eq!(f.roots, [(RootId(1), 1), (RootId(2), 1)]);
    assert_eq!(f.ratings, [(None, 1), (Some(1), 1), (Some(8), 1)]);
    assert_eq!(
        f.series
            .iter()
            .map(|s| (s.series_id, s.count))
            .collect::<Vec<_>>(),
        [(SeriesId(2), 1), (SeriesId(4), 1)]
    );
    assert_eq!(
        f.tags
            .iter()
            .map(|t| (t.tag.id, t.count))
            .collect::<Vec<_>>(),
        [(TagId(6), 1), (TagId(7), 1)]
    );
    assert_eq!(f.tags[0].tag.work_count, 2);

    db.write(|tx| {
        for i in 0..35 {
            let name = format!("Synthetic extra {i}");
            let tag_id = tags::get_or_create(tx, tags::TagNamespace::Personal, &name, 1)?;
            tags::add_manual(tx, WorkId(1), tag_id, 1)?;
            let series_id = tags::get_or_create_series(tx, &name, tags::SeriesSource::Manual, 1)?;
            tags::set_series(
                tx,
                tags::WorkSeries {
                    work_id: WorkId(1),
                    series_id,
                    ordinal: None,
                    source: tags::SeriesSource::Manual,
                },
            )?;
        }
        Ok(())
    })
    .unwrap();
    let f = db
        .read(|c| {
            library_facets(
                c,
                &LibraryQuery {
                    text: Some("title:abc"),
                    include: &[TagId(1)],
                    ..query()
                },
            )
        })
        .unwrap();
    assert_eq!(f.total, 1);
    assert_eq!(f.tags.len(), 30);
    assert_eq!(f.series.len(), 30);
    assert_eq!(f.tags.first().unwrap().tag.id, TagId(6));
    assert_eq!(f.tags.last().unwrap().tag.id, TagId(35));
    assert_eq!(f.series.last().unwrap().series_id, SeriesId(33));
}
