use benzi_core::{
    offline_packs::{OFFLINE_EH_ID as ID, *},
    plugins::PluginError,
};
use flate2::{write::GzEncoder, Compression};
use rusqlite::Connection;
use std::{fs, io::Write};
const ONE: &str = r#"{"gid":42,"title":"ＦＯＯ \"bar\"","title_jpn":"テスト 月","token":"abc","tags":["language:japanese","artist:sample","bare"],"filecount":"12","posted":123}"#;
const TWO: &str = r#"{"external_id":"43","title":"Second","tags":[]}"#;
fn wrapper(version: &str) -> String {
    format!(r#"{{"version":"{version}","galleries":[{ONE},{TWO}]}}"#)
}

#[test]
fn absent_and_uninstall_leave_no_index() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    assert!(!status(data, ID).unwrap().installed);
    assert!(status(data, "../library").is_err());
    assert!(lookup(data, ID, "1").is_err());
    assert!(search(data, ID, "a", 10).is_err());
    assert!(!data.join("offline_packs").exists());
    let bad = data.join("bad.json");
    fs::write(&bad, "{").unwrap();
    assert!(import(data, ID, &bad).is_err());
    assert!(!data.join("offline_packs").exists());
    let src = data.join("包 #%.json");
    fs::write(&src, wrapper("v1")).unwrap();
    import(data, ID, &src).unwrap();
    let dir = data.join("offline_packs");
    for suffix in ["-shm", "-wal", ".tmp-old", ".bak-old"] {
        fs::write(dir.join(format!("{ID}.db{suffix}")), []).unwrap()
    }
    uninstall(data, ID).unwrap();
    assert!(!dir.exists());
    assert_eq!(fs::read_to_string(src).unwrap(), wrapper("v1"));
}

#[test]
fn json_streams_and_readonly_lookup() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let nd = format!("{ONE}\r\n{TWO}\n");
    for (name, content, kind) in [
        ("a.json", wrapper("v1"), "json"),
        ("a.jsonl", nd.clone(), "ndjson"),
        ("b.gz", nd, "ndjson"),
        ("a.gz", format!("[{ONE},{TWO}]"), "json"),
    ] {
        let src = data.join(name);
        if name.ends_with(".gz") {
            let mut enc = GzEncoder::new(fs::File::create(&src).unwrap(), Compression::fast());
            enc.write_all(content.as_bytes()).unwrap();
            enc.finish().unwrap();
        } else {
            fs::write(&src, content).unwrap()
        }
        let s = import(data, ID, &src).unwrap();
        assert_eq!(s.source_format.as_deref(), Some(kind));
        assert_eq!(s.item_count, 2);
        assert_eq!(s.bytes, path(data, ID).unwrap().metadata().unwrap().len());
        assert!(s.version.is_some() && s.bytes > 0);
        let results = search(data, ID, " foo  てすと 月 ", 100).unwrap();
        assert_eq!(results.len(), 1);
        let c = &results[0];
        assert_eq!(c.language.as_deref(), Some("japanese"));
        assert_eq!(c.page_count, Some(12));
        assert_eq!(c.posted_at, Some(123));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(c.extra_json.as_ref().unwrap()).unwrap(),
            serde_json::json!({"origin_provider":"eh","origin_gid":"42","token":"abc"})
        );
        for input in [
            "42",
            "eh:42",
            "https://e-hentai.org/g/42/abc/",
            "https://exhentai.org/g/42/abc/",
        ] {
            assert_eq!(lookup(data, ID, input).unwrap().raw_tags.len(), 3);
        }
        assert!(matches!(lookup(data, ID, "99"), Err(PluginError::NotFound)));
    }
}

#[test]
fn sqlite_snapshot_without_sidecars() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let src = data.join("快照 #%.sqlite3");
    let db = Connection::open(&src).unwrap();
    db.execute_batch(
        r#"PRAGMA journal_mode=WAL;
 CREATE TABLE galleries(id INTEGER,title TEXT,page_count INTEGER,posted_at TEXT,tags TEXT);
 INSERT INTO galleries VALUES(1,'测试',7,'99','group:a, bare'),(2,'作品',8,'77','["artist:b"]');
 CREATE TABLE meta(key TEXT,value TEXT);
 INSERT INTO meta VALUES('version','v3');"#,
    )
    .unwrap();
    drop(db);
    let original = fs::read(&src).unwrap();
    let s = import(data, ID, &src).unwrap();
    assert_eq!(s.source_format.as_deref(), Some("sqlite"));
    assert_eq!(s.version.as_deref(), Some("v3"));
    assert_eq!(s.item_count, 2);
    assert_eq!(lookup(data, ID, "1").unwrap().raw_tags, ["group:a", "bare"]);
    assert_eq!(lookup(data, ID, "2").unwrap().raw_tags, ["artist:b"]);
    assert_eq!(fs::read(&src).unwrap(), original);
    assert_eq!(fs::read_dir(data).unwrap().count(), 2);
}
#[test]
fn failed_updates_keep_bytes_then_replace() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path();
    let src = data.join("input.json");
    fs::write(&src, wrapper("v1")).unwrap();
    import(data, ID, &src).unwrap();
    let file = path(data, ID).unwrap();
    let bytes = fs::read(&file).unwrap();
    for (ext, bad) in [
        ("json", "[]"),
        ("json", "[{}]"),
        ("json", "{"),
        ("db", "bad"),
        ("gz", "bad"),
        ("json", &"x".repeat(1024 * 1024 + 1)),
    ] {
        let bad_path = src.with_extension(ext);
        fs::write(&bad_path, bad).unwrap();
        assert!(import(data, ID, &bad_path).is_err());
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert_eq!(status(data, ID).unwrap().version.as_deref(), Some("v1"));
        assert_eq!(lookup(data, ID, "43").unwrap().title, "Second");
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
    }
    fs::write(&src, wrapper("v2").replace("Second", "Updated")).unwrap();
    assert_eq!(
        import(data, ID, &src).unwrap().version.as_deref(),
        Some("v2")
    );
    assert_eq!(lookup(data, ID, "43").unwrap().title, "Updated");
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
}
