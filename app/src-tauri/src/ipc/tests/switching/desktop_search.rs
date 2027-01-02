//! 注册入口只读 SQLite。即使已启用本地来源，也不应发起挂载探测。
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Probe(AtomicUsize);

impl VolumeProbe for Probe {
    fn mounted_volumes(&self) -> Result<MountedVolumes, PlatformError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(PlatformError::PermissionDenied)
    }

    fn volume_of(&self, _: &Path) -> Result<VolumeInfo, PlatformError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Err(PlatformError::PermissionDenied)
    }
}

fn body(text: &str) -> Value {
    let mut input = query_body();
    input["args"]["text"] = json!(text);
    input
}

fn setup(run: impl FnOnce(&Window, &Probe, &LibraryDb, &str)) {
    let tmp = tempfile::tempdir().unwrap();
    let serial = benzi_platform::volume_of(tmp.path()).unwrap().serial;
    let mounts = [0, 1].map(|i| benzi_platform::MountedVolume {
        mount: tmp.path().join(format!("卷{i}")),
        serial: serial.wrapping_add(i),
    });
    for (i, book) in [(0, "a"), (0, "b"), (1, "c")] {
        let dir = mounts[i].mount.join("root").join(book);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("1.bmp"), synthetic_bmp()).unwrap();
        fs::write(
            dir.join("ComicInfo.xml"),
            "<ComicInfo><Tags>other:美食</Tags><PageCount>1</PageCount></ComicInfo>",
        )
        .unwrap();
    }
    let probe = Arc::new(Probe::default());
    let state =
        AppState::open_with_probe(app_config(&tmp.path().join("db")), |_| {}, probe.clone())
            .unwrap();
    let service = state.service().unwrap();
    service.db.write(move |tx| {
        tx.execute("INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,?1,0),(2,?2,0)", [serial,serial.wrapping_add(1)])?;
        tx.execute_batch("
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'root','合成一',0),(2,2,'root','合成二',0);
        INSERT INTO works(id,title,title_norm,created_at,updated_at,notes) VALUES(1,'甲','甲',0,0,'草木'),(2,'乙','乙',0,0,NULL),(3,'丙','丙',0,0,NULL);
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
           VALUES(1,1,1,'a','a','folder',1,0,1,1,0,0),(2,2,1,'b','b','folder',1,0,1,1,0,0),
           (3,3,2,'c','c','folder',1,0,1,1,0,0);")?;
        Ok(())
    }).unwrap();
    let (app, window) = mock_app(state);
    let uid = bootstrap(&window).context.unwrap().library_uid;
    benzi_core::local_import::save(&service.db, &uid, true, false, Default::default(), false)
        .unwrap();
    for text in ["美食", "-美食", "草木 -美食"] {
        call::<CollectionArgs>(
            &window,
            "collections_create",
            json!({"args":{"name":text,"query":body(text)["args"]}}),
        );
    }
    probe.0.store(0, Ordering::Relaxed);
    run(&window, &probe, &service.db, &uid);
    assert_eq!(probe.0.load(Ordering::Relaxed), 0);
    app.state::<AppState>().shutdown();
}

fn verify(window: &Window, expected: [u64; 3]) {
    let rows = call::<Vec<SmartCollection>>(window, "collections_list", json!({}));
    for (text, count) in ["美食", "-美食", "草木 -美食"].into_iter().zip(expected) {
        let row = rows.iter().find(|r| r.name == text).unwrap();
        let ids = call::<LibraryQueryResult>(window, "library_query", body(text));
        assert_eq!(ids.total, count);
        assert_eq!(
            call::<LibraryFacets>(window, "library_facets", body(text)).total,
            count
        );
        assert_eq!(row.count, count);
        assert_eq!(row.preview_covers.as_ref().unwrap().len() as u64, count);
    }
}

#[test]
fn saved_notes_and_tags_without_mounts_or_sidecars() {
    setup(|w, _, db, uid| {
        verify(w, [0, 3, 1]);
        for (text, count) in [
            ("", 3),
            ("title:甲", 1),
            ("title:草木", 0),
            ("tag:美食", 0),
            ("-草木", 2),
        ] {
            assert_eq!(
                call::<LibraryQueryResult>(w, "library_query", body(text)).total,
                count
            );
            assert_eq!(
                call::<LibraryFacets>(w, "library_facets", body(text)).total,
                count
            );
        }
        call::<WorkTagDto>(
            w,
            "work_add_tag",
            json!({"args":{"workId":2,"namespace":"personal","name":"美食"}}),
        );
        verify(w, [1, 2, 1]);
        benzi_core::local_import::save(db, uid, false, false, Default::default(), false).unwrap();
        verify(w, [1, 2, 1]);
    });
}

#[test]
fn invalid_ratings_never_start_a_probe_even_if_a_saved_query_is_invalid() {
    setup(|w, _, db, _| {
        for (min, max, unrated) in [
            (Some(0), None, false),
            (None, Some(0), false),
            (Some(11), None, false),
            (None, Some(11), false),
            (Some(5), Some(2), false),
            (Some(1), None, true),
            (None, Some(10), true),
        ] {
            let mut args = body("美食");
            args["args"]["ratingMin"] = json!(min);
            args["args"]["ratingMax"] = json!(max);
            args["args"]["unrated"] = json!(unrated);
            for method in ["library_query", "library_facets"] {
                assert_eq!(fail(w, method, args.clone()), ErrorCode::InvalidArgument);
            }
            // 最后一项无效，之前的合法合集也不能开始准备来源。
            db.write(move |tx| {
                    tx.execute("UPDATE smart_collections SET query=json_set(query,'$.ratingMin',?1,
                        '$.ratingMax',?2,'$.unrated',json(?3)) WHERE id=(SELECT max(id) FROM smart_collections)",
                        (min,max,if unrated {"true"}else{"false"}))?;
                    Ok(())
                }).unwrap();
            assert_eq!(
                fail(w, "collections_list", json!({})),
                ErrorCode::InvalidArgument
            );
        }
    });
}
