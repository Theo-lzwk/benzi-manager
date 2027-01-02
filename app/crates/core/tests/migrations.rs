use benzi_core::{
    db::{
        migrate::{apply_library, library_migrations, Migration},
        repo::settings,
        LibraryDb, ThumbsDb,
    },
    error::ErrorCode,
};
use rusqlite::{Connection, OptionalExtension};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::tempdir;

const LIBRARY_TABLES: &[(&str, &str)] = &[
    ("reading_policy","singleton:INTEGER mode:TEXT authorized:TEXT revision:INTEGER"),
    ("reading_targets","tag_id:INTEGER identity:TEXT favorite:INTEGER silenced:INTEGER next_prompt:INTEGER"),
    ("reading_choices","work_id:INTEGER tag_id:INTEGER active:INTEGER"),
    ("reading_keys","work_id:INTEGER tag_id:INTEGER namespace:TEXT key:TEXT"),
    ("reading_denials","work_id:INTEGER namespace:TEXT key:TEXT tag_id:INTEGER decision:TEXT"),
    ("reading_blocks","id:INTEGER tag_id:INTEGER namespace:TEXT key:TEXT"),
    ("reading_block_keys","block_id:INTEGER namespace:TEXT key:TEXT"),
    ("reading_receipts","operation:TEXT generation:INTEGER selection:TEXT work_id:INTEGER request:TEXT evidence:TEXT result:TEXT created_at:INTEGER"),
    ("local_history","batch:INTEGER"),
    ("local_history_targets","batch:INTEGER work:INTEGER edition:INTEGER ns:TEXT norm:TEXT target_ns:TEXT target_norm:TEXT archived_batch:INTEGER"),
    ("local_scopes","batch:INTEGER dir:TEXT"),
    ("local_options","singleton:INTEGER uid:TEXT enabled:INTEGER on_scan:INTEGER auto_confirmed:INTEGER rules:TEXT revision:INTEGER watermark:INTEGER"),
    ("local_batches","id:INTEGER uid:TEXT revision:INTEGER rules:TEXT root_id:INTEGER scope:TEXT state:TEXT created_at:INTEGER total:INTEGER counts:TEXT job_id:INTEGER"),
    ("local_items","batch:INTEGER work:INTEGER state:TEXT stamp:TEXT counts:TEXT reason:TEXT attempts:INTEGER"),
    ("local_evidence","batch:INTEGER work:INTEGER edition:INTEGER revision:TEXT parser:INTEGER source:TEXT gallery:INTEGER raw:TEXT ns:TEXT norm:TEXT active:INTEGER raw_ns:TEXT raw_norm:TEXT"),
    ("local_changes","batch:INTEGER work:INTEGER ns:TEXT norm:TEXT kind:TEXT target:INTEGER stamp:INTEGER protected:INTEGER"),
    ("ad_signatures","id:INTEGER hash:INTEGER group_tag_id:INTEGER sample_edition_id:INTEGER sample_page:INTEGER created_at:INTEGER"),
    ("page_marks","edition_id:INTEGER page_index:INTEGER kind:TEXT source:TEXT created_at:INTEGER signature_id:INTEGER reason:TEXT page_name:TEXT page_hash:TEXT"),
    ("meta", "key:TEXT value:TEXT"),
    ("smart_collections", "id:INTEGER name:TEXT query:TEXT position:INTEGER created_at:INTEGER updated_at:INTEGER"),
    ("schema_migrations", "version:INTEGER name:TEXT checksum:TEXT applied_at:INTEGER app_version:TEXT"),
    ("volumes", "id:INTEGER serial:INTEGER guid_path:TEXT label:TEXT fs_name:TEXT bus_type:TEXT seek_penalty:INTEGER last_mount:TEXT last_seen_at:INTEGER"),
    ("roots", "id:INTEGER volume_id:INTEGER rel_path:TEXT display_name:TEXT enabled:INTEGER added_at:INTEGER last_full_scan_at:INTEGER last_check_at:INTEGER"),
    ("dirs", "id:INTEGER root_id:INTEGER parent_id:INTEGER rel_path:TEXT mtime_ns:INTEGER kind:TEXT image_count:INTEGER subdir_count:INTEGER seen_scan_id:INTEGER"),
    ("works", "id:INTEGER kind:TEXT title:TEXT title_norm:TEXT rating_source:TEXT acquired_at:INTEGER created_at:INTEGER updated_at:INTEGER search_key:TEXT notes:TEXT notes_updated_at:INTEGER rating:INTEGER"),
    ("editions", "id:INTEGER work_id:INTEGER root_id:INTEGER dir_id:INTEGER rel_path:TEXT name:TEXT format:TEXT size_bytes:INTEGER mtime_ns:INTEGER page_count:INTEGER fp:BLOB fp_algo:INTEGER fp_at:INTEGER status:TEXT missing_since:INTEGER error_code:TEXT added_at:INTEGER updated_at:INTEGER seen_scan_id:INTEGER ad_rev:TEXT"),
    ("progress", "edition_id:INTEGER page:INTEGER page_count:INTEGER updated_at:INTEGER"),
    ("reading_sessions", "id:INTEGER edition_id:INTEGER started_at:INTEGER ended_at:INTEGER start_page:INTEGER end_page:INTEGER max_page:INTEGER page_count:INTEGER pages_turned:INTEGER"),
    ("tags", "id:INTEGER namespace:TEXT name:TEXT name_norm:TEXT created_at:INTEGER search_key:TEXT"),
    ("work_tags", "work_id:INTEGER tag_id:INTEGER source:TEXT confidence:REAL confirmed:INTEGER created_at:INTEGER"),
    ("tag_vetoes", "work_id:INTEGER tag_id:INTEGER created_at:INTEGER"),
    ("tag_suggestions", "id:INTEGER work_id:INTEGER namespace:TEXT name:TEXT name_norm:TEXT confidence:REAL origin:TEXT state:TEXT created_at:INTEGER updated_at:INTEGER online_alias:TEXT source_provider:TEXT"),
    ("work_online_refs","work_id:INTEGER provider:TEXT external_id:TEXT extra_json:TEXT fetched_at:INTEGER"),
    ("online_tag_prefs", "namespace:TEXT raw:TEXT pref:TEXT"),
    ("online_tags", "namespace:TEXT raw:TEXT alias_id:INTEGER encounters:INTEGER"),
    ("duplicate_ignores", "kind:TEXT key:TEXT members:TEXT created_at:INTEGER"),
    ("remote_sessions", "id:INTEGER token_hash:BLOB device_name:TEXT user_agent:TEXT created_at:INTEGER last_seen_at:INTEGER expires_at:INTEGER device_id:TEXT role:TEXT user_id:INTEGER"),
    ("page_favorites", "id:INTEGER work_id:INTEGER edition_id:INTEGER page_name:TEXT page_index:INTEGER created_at:INTEGER"),
    ("tag_aliases", "id:INTEGER pattern:TEXT pattern_norm:TEXT namespace:TEXT name:TEXT created_at:INTEGER updated_at:INTEGER"),
    ("series", "id:INTEGER name:TEXT name_norm:TEXT source:TEXT created_at:INTEGER search_key:TEXT cover_edition_id:INTEGER"),
    ("work_series", "work_id:INTEGER series_id:INTEGER ordinal:REAL source:TEXT"),
    ("folder_rules", "id:INTEGER root_id:INTEGER rel_path:TEXT meaning:TEXT value:TEXT source:TEXT updated_at:INTEGER"),
    ("jobs", "id:INTEGER kind:TEXT priority:INTEGER state:TEXT resource:TEXT target_kind:TEXT target_id:INTEGER dedupe_key:TEXT payload:TEXT checkpoint:TEXT attempts:INTEGER max_attempts:INTEGER not_before:INTEGER last_error:TEXT created_at:INTEGER updated_at:INTEGER started_at:INTEGER finished_at:INTEGER"),
    ("scan_runs", "id:INTEGER root_id:INTEGER mode:TEXT status:TEXT threads:INTEGER started_at:INTEGER finished_at:INTEGER duration_ms:INTEGER dirs_checked:INTEGER dirs_changed:INTEGER editions_added:INTEGER editions_updated:INTEGER editions_missing:INTEGER editions_relinked:INTEGER issues:INTEGER"),
    ("scan_issues", "id:INTEGER scan_id:INTEGER rel_path:TEXT code:TEXT detail:TEXT"),
    ("gloss_cache", "word:TEXT gloss:TEXT fetched_at:INTEGER"),
    ("settings", "key:TEXT value:TEXT updated_at:INTEGER"),
];

const THUMBS_TABLES: &[(&str, &str)] = &[
    ("page_hashes","edition_id:INTEGER page_index:INTEGER rev:TEXT hash:INTEGER starts_z:INTEGER qr:INTEGER"),
    ("covers", "edition_id:INTEGER rev:TEXT page_index:INTEGER width:INTEGER height:INTEGER bytes:BLOB created_at:INTEGER dhash:INTEGER"),
    ("cover_failures", "edition_id:INTEGER rev:TEXT code:TEXT failed_at:INTEGER"),
];

const INDEXES: &[(&str, &str, &str, bool, bool)] = &[
    (
        "local_evidence",
        "local_raw_key",
        "raw_ns raw_norm",
        false,
        true,
    ),
    (
        "reading_targets",
        "sqlite_autoindex_reading_targets_1",
        "identity",
        true,
        false,
    ),
    (
        "reading_choices",
        "sqlite_autoindex_reading_choices_1",
        "work_id tag_id",
        true,
        false,
    ),
    (
        "reading_choices",
        "reading_counts",
        "tag_id active",
        false,
        false,
    ),
    (
        "reading_keys",
        "sqlite_autoindex_reading_keys_1",
        "work_id tag_id namespace key",
        true,
        false,
    ),
    (
        "reading_denials",
        "reading_denial_target",
        "tag_id",
        false,
        false,
    ),
    (
        "reading_denials",
        "sqlite_autoindex_reading_denials_1",
        "work_id namespace key",
        true,
        false,
    ),
    (
        "reading_blocks",
        "reading_block_targets",
        "tag_id",
        false,
        false,
    ),
    (
        "reading_block_keys",
        "sqlite_autoindex_reading_block_keys_1",
        "block_id namespace key",
        true,
        false,
    ),
    (
        "reading_block_keys",
        "reading_block_names",
        "namespace key",
        false,
        false,
    ),
    (
        "reading_receipts",
        "sqlite_autoindex_reading_receipts_1",
        "operation",
        true,
        false,
    ),
    (
        "reading_receipts",
        "reading_receipts_work",
        "work_id generation",
        false,
        false,
    ),
    (
        "local_history_targets",
        "sqlite_autoindex_local_history_targets_1",
        "batch work edition ns norm",
        true,
        false,
    ),
    (
        "local_scopes",
        "sqlite_autoindex_local_scopes_1",
        "batch dir",
        true,
        false,
    ),
    (
        "local_batches",
        "local_queued",
        "root_id scope state",
        false,
        false,
    ),
    (
        "local_options",
        "sqlite_autoindex_local_options_1",
        "uid",
        true,
        false,
    ),
    (
        "local_items",
        "sqlite_autoindex_local_items_1",
        "batch work",
        true,
        false,
    ),
    (
        "local_items",
        "local_next",
        "batch state work",
        false,
        false,
    ),
    ("local_items", "local_previous", "work batch", false, false),
    (
        "local_evidence",
        "sqlite_autoindex_local_evidence_1",
        "batch work edition ns norm",
        true,
        false,
    ),
    (
        "local_evidence",
        "local_origin",
        "work ns norm edition revision",
        false,
        false,
    ),
    (
        "local_changes",
        "sqlite_autoindex_local_changes_1",
        "batch work ns norm",
        true,
        false,
    ),
    (
        "local_changes",
        "local_tag_changes",
        "target work kind",
        false,
        false,
    ),
    ("ad_signatures", "ad_hash", "hash", false, false),
    ("page_marks", "mark_signature", "signature_id", false, false),
    (
        "page_marks",
        "sqlite_autoindex_page_marks_1",
        "edition_id page_index kind",
        true,
        false,
    ),
    (
        "smart_collections",
        "sqlite_autoindex_smart_collections_1",
        "name",
        true,
        false,
    ),
    (
        "online_tag_prefs",
        "sqlite_autoindex_online_tag_prefs_1",
        "namespace raw",
        true,
        false,
    ),
    (
        "online_tags",
        "sqlite_autoindex_online_tags_1",
        "namespace raw",
        true,
        false,
    ),
    (
        "duplicate_ignores",
        "sqlite_autoindex_duplicate_ignores_1",
        "kind key",
        true,
        false,
    ),
    (
        "remote_sessions",
        "remote_sessions_device",
        "device_id",
        false,
        true,
    ),
    (
        "remote_sessions",
        "remote_sessions_expires",
        "expires_at",
        false,
        false,
    ),
    (
        "remote_sessions",
        "sqlite_autoindex_remote_sessions_1",
        "token_hash",
        true,
        false,
    ),
    (
        "page_favorites",
        "page_favorites_created",
        "created_at",
        false,
        false,
    ),
    (
        "page_favorites",
        "sqlite_autoindex_page_favorites_1",
        "work_id page_name",
        true,
        false,
    ),
    (
        "tag_aliases",
        "sqlite_autoindex_tag_aliases_1",
        "pattern_norm",
        true,
        false,
    ),
    (
        "tag_suggestions",
        "tag_suggestions_label",
        "namespace name_norm",
        false,
        false,
    ),
    ("tag_vetoes", "tag_vetoes_tag", "tag_id", false, false),
    (
        "tag_suggestions",
        "sqlite_autoindex_tag_suggestions_1",
        "work_id namespace name_norm",
        true,
        false,
    ),
    (
        "tag_suggestions",
        "tag_suggestions_pending",
        "state namespace confidence",
        false,
        false,
    ),
    (
        "tag_suggestions",
        "tag_suggestions_pending_work",
        "work_id",
        false,
        true,
    ),
    (
        "work_online_refs",
        "sqlite_autoindex_work_online_refs_1",
        "work_id provider external_id",
        true,
        false,
    ),
    (
        "work_online_refs",
        "work_online_refs_work",
        "work_id fetched_at",
        false,
        false,
    ),
    ("meta", "sqlite_autoindex_meta_1", "key", true, false),
    (
        "volumes",
        "sqlite_autoindex_volumes_1",
        "serial",
        true,
        false,
    ),
    (
        "roots",
        "sqlite_autoindex_roots_1",
        "volume_id rel_path",
        true,
        false,
    ),
    (
        "dirs",
        "sqlite_autoindex_dirs_1",
        "root_id rel_path",
        true,
        false,
    ),
    ("dirs", "dirs_parent", "parent_id", false, false),
    ("works", "works_title_norm", "title_norm", false, false),
    (
        "editions",
        "sqlite_autoindex_editions_1",
        "root_id rel_path",
        true,
        false,
    ),
    ("editions", "editions_work", "work_id", false, false),
    ("editions", "editions_dir", "dir_id", false, false),
    ("editions", "editions_fp", "fp", false, true),
    ("editions", "editions_added", "added_at", false, false),
    (
        "reading_sessions",
        "reading_sessions_ended",
        "ended_at id",
        false,
        false,
    ),
    (
        "reading_sessions",
        "reading_sessions_edition",
        "edition_id ended_at",
        false,
        false,
    ),
    (
        "tags",
        "sqlite_autoindex_tags_1",
        "namespace name_norm",
        true,
        false,
    ),
    (
        "work_tags",
        "sqlite_autoindex_work_tags_1",
        "work_id tag_id",
        true,
        false,
    ),
    ("work_tags", "work_tags_tag", "tag_id", false, false),
    (
        "tag_vetoes",
        "sqlite_autoindex_tag_vetoes_1",
        "work_id tag_id",
        true,
        false,
    ),
    (
        "series",
        "sqlite_autoindex_series_1",
        "name_norm",
        true,
        false,
    ),
    (
        "work_series",
        "sqlite_autoindex_work_series_1",
        "work_id series_id",
        true,
        false,
    ),
    (
        "work_series",
        "work_series_series",
        "series_id ordinal",
        false,
        false,
    ),
    (
        "folder_rules",
        "sqlite_autoindex_folder_rules_1",
        "root_id rel_path",
        true,
        false,
    ),
    ("jobs", "jobs_dedupe", "dedupe_key", true, true),
    ("jobs", "jobs_pick", "state priority id", false, false),
    ("scan_issues", "scan_issues_scan", "scan_id", false, false),
    (
        "gloss_cache",
        "sqlite_autoindex_gloss_cache_1",
        "word",
        true,
        false,
    ),
    (
        "settings",
        "sqlite_autoindex_settings_1",
        "key",
        true,
        false,
    ),
];

fn check_schema(
    conn: &Connection,
    tables: &[(&str, &str)],
    indexes: &[(&str, &str, &str, bool, bool)],
) {
    let count: usize = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, tables.len());
    for &(table, columns) in tables {
        let mut stmt = conn
            .prepare("SELECT name || ':' || type FROM pragma_table_info(?1) ORDER BY cid")
            .unwrap();
        let actual = stmt
            .query_map([table], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join(" ");
        assert_eq!(actual, columns, "{table}");
        let (strict, without_rowid): (bool, bool) = conn
            .query_row(
                "SELECT strict,wr FROM pragma_table_list WHERE name=?1 AND schema='main'",
                [table],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(strict, "{table}");
        assert_eq!(
            without_rowid,
            matches!(
                table,
                "online_tags"
                    | "online_tag_prefs"
                    | "work_online_refs"
                    | "duplicate_ignores"
                    | "local_scopes"
                    | "reading_choices"
                    | "reading_keys"
                    | "reading_denials"
                    | "reading_block_keys"
                    | "local_history_targets"
                    | "local_items"
                    | "local_evidence"
                    | "local_changes"
                    | "work_tags"
                    | "tag_vetoes"
                    | "work_series"
                    | "page_marks"
                    | "page_hashes"
            )
        );
        let mut stmt = conn
            .prepare("SELECT name, \"unique\", partial FROM pragma_index_list(?1) ORDER BY name")
            .unwrap();
        let actual = stmt
            .query_map([table], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, bool>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        let mut expected = Vec::new();
        for &(_, name, columns, unique, partial) in indexes.iter().filter(|index| index.0 == table)
        {
            expected.push((name.to_owned(), unique, partial));
            let mut stmt = conn
                .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
                .unwrap();
            let indexed = stmt
                .query_map([name], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
                .join(" ");
            assert_eq!(indexed, columns, "{table}.{name}");
        }
        expected.sort();
        assert_eq!(actual, expected, "{table}");
    }
}

fn integer_pragma(conn: &Connection, name: &str) -> i32 {
    conn.pragma_query_value(None, name, |r| r.get(0)).unwrap()
}

#[test]
fn current_schemas_match_tables_and_indexes() {
    let dir = tempdir().unwrap();
    let lib = LibraryDb::open(dir.path()).unwrap();
    let thumbs = ThumbsDb::open(dir.path()).unwrap();
    lib.read(|conn| {
        check_schema(conn, LIBRARY_TABLES, INDEXES);
        // table_info 能核对主键列，AUTOINCREMENT 需从表定义核对。
        let root_pk: i64 = conn.query_row(
            "SELECT pk FROM pragma_table_info('roots') WHERE name='id'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(root_pk, 1);
        let roots_ddl: String = conn.query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='roots'",
            [],
            |r| r.get(0),
        )?;
        assert!(roots_ddl.contains("INTEGER PRIMARY KEY AUTOINCREMENT"));
        assert_eq!(integer_pragma(conn, "application_id"), 1_113_214_001);
        assert_eq!(integer_pragma(conn, "user_version"), 24);
        assert_eq!(benzi_core::db::repo::suggestions::total(conn)?, 0);
        assert_eq!(integer_pragma(conn, "foreign_keys"), 1);
        assert_eq!(integer_pragma(conn, "query_only"), 1);
        assert_eq!(integer_pragma(conn, "synchronous"), 1);
        assert_eq!(integer_pragma(conn, "busy_timeout"), 5_000);
        assert_eq!(integer_pragma(conn, "mmap_size"), 268_435_456);
        assert_eq!(integer_pragma(conn, "cache_size"), -65_536);
        assert_eq!(integer_pragma(conn, "temp_store"), 2);
        let journal: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        assert_eq!(journal, "wal");
        assert!(conn.execute("DELETE FROM meta", []).is_err());
        let sqlite = rusqlite::version_number();
        assert!(sqlite >= 3_045_000, "{sqlite}");
        Ok(())
    })
    .unwrap();
    thumbs
        .read(|conn| {
            check_schema(
                conn,
                THUMBS_TABLES,
                &[(
                    "page_hashes",
                    "sqlite_autoindex_page_hashes_1",
                    "edition_id page_index",
                    true,
                    false,
                )],
            );
            assert_eq!(integer_pragma(conn, "application_id"), 1_113_216_049);
            assert_eq!(integer_pragma(conn, "user_version"), 4);
            Ok(())
        })
        .unwrap();
    let error = lib.write(|tx| {
        assert_eq!(integer_pragma(tx, "foreign_keys"), 1);
        tx.execute("INSERT INTO roots(volume_id,rel_path,display_name,added_at) VALUES (999,'','test',0)", [])?;
        Ok(())
    }).unwrap_err();
    assert!(
        matches!(&error, benzi_core::error::DbError::Sqlite(rusqlite::Error::SqliteFailure(e, _))
        if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY)
    );
    assert!(!dir.path().join("backups").exists());
}

fn open_v1(data: &Path) -> Connection {
    let mut conn = Connection::open(data.join("library.db")).unwrap();
    conn.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    apply_library(&mut conn, data, &library_migrations()[..1]).unwrap();
    conn
}

fn v2(sql: &'static str) -> Vec<Migration<'static>> {
    let mut migrations = library_migrations()[..1].to_vec();
    migrations.push(Migration {
        version: 2,
        name: "synthetic_v2",
        sql,
    });
    migrations
}

#[test]
fn rejected_migration_preserves_open_wal_on_caller_close() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("library.db");
    let mut db = Connection::open(&path).unwrap();
    db.pragma_update(None, "journal_mode", "WAL").unwrap();
    apply_library(&mut db, tmp.path(), &library_migrations()[..21]).unwrap();
    let protected = tmp.path().join("protected");
    fs::hard_link(&path, &protected).unwrap();
    let before = fs::read(&protected).unwrap();
    let error = apply_library(&mut db, tmp.path(), library_migrations()).unwrap_err();
    assert_eq!(error.code(), ErrorCode::InvalidArgument);
    drop(db);
    assert!(before == fs::read(&protected).unwrap());
    assert!(tmp.path().join("library.db-wal").is_file());
    fs::remove_file(protected).unwrap();
    let reopened = Connection::open(&path).unwrap();
    assert_eq!(integer_pragma(&reopened, "user_version"), 21);
}

#[test]
fn direct_migration_rejects_hardlinked_v21_library() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("synthetic-root");
    fs::create_dir(&root).unwrap();
    let path = tmp.path().join("library.db");
    let mut db = Connection::open(&path).unwrap();
    apply_library(&mut db, tmp.path(), &library_migrations()[..21]).unwrap();
    drop(db);
    let protected = root.join("protected");
    fs::hard_link(&path, &protected).unwrap();
    let before = fs::read(&protected).unwrap();
    assert!(LibraryDb::open(tmp.path()).is_err());
    let mut db = Connection::open(&path).unwrap();
    assert!(apply_library(&mut db, tmp.path(), library_migrations()).is_err());
    assert_eq!(integer_pragma(&db, "user_version"), 21);
    drop(db);
    assert!(before == fs::read(&protected).unwrap());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
}

#[test]
fn search_migration_backs_up_and_backfills_without_changing_identity() {
    let dir = tempdir().unwrap();
    let v1 = open_v1(dir.path());
    v1.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1002)
         INSERT INTO works(id,title,title_norm,created_at,updated_at)
         SELECT i,'ＡＢＣ　カタカナ','abc カタカナ',0,0 FROM n;
         INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
         (1,'personal','カナ','カナ',0),(2,'personal','かな','かな',0);
         INSERT INTO series(id,name,name_norm,source,created_at)
         VALUES (1,'ＡＢＣ　シリーズ','abc シリーズ','folder',0);",
    )
    .unwrap();
    drop(v1);

    let db = LibraryDb::open(dir.path()).unwrap();
    let files = backup_files(dir.path());
    assert_eq!(files.len(), 1);
    let backup = Connection::open(&files[0]).unwrap();
    assert_eq!(integer_pragma(&backup, "user_version"), 1);
    assert!(backup.prepare("SELECT search_key FROM works").is_err());
    db.read(|conn| {
        assert_eq!(integer_pragma(conn, "user_version"), 24);
        for sql in [
            "SELECT count(*) FROM works",
            "SELECT count(*) FROM tags",
            "SELECT count(*) FROM series",
        ] {
            let count = |c: &Connection| c.query_row(sql, [], |row| row.get::<_, i64>(0));
            assert_eq!(count(conn)?, count(&backup)?);
        }
        let history: (String, String) = conn.query_row(
            "SELECT name,checksum FROM schema_migrations WHERE version=2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let sql = include_str!("../migrations/library/0002_search.sql");
        assert_eq!(
            history,
            (
                "search".into(),
                format!(
                    "{:016x}",
                    twox_hash::xxhash3_64::Hasher::oneshot(sql.as_bytes())
                )
            )
        );
        let version: String = conn.query_row(
            "SELECT value FROM meta WHERE key='search_fold_version'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(version, "1");
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM works WHERE search_key='abc かたかな'",
                [],
                |row| row.get::<_, i64>(0)
            )?,
            1002
        );
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM tags WHERE search_key='かな'",
                [],
                |row| row.get::<_, i64>(0)
            )?,
            2
        );
        assert_eq!(
            conn.query_row("SELECT name_norm FROM tags WHERE id=1", [], |row| row
                .get::<_, String>(0))?,
            "カナ"
        );
        assert_eq!(
            conn.query_row("SELECT search_key FROM series WHERE id=1", [], |row| row
                .get::<_, String>(
                0
            ))?,
            "abc しりーず"
        );
        Ok(())
    })
    .unwrap();

    db.write(|tx| {
        tx.execute_batch(
            "UPDATE meta SET value='0' WHERE key='search_fold_version';
                          UPDATE works SET search_key=NULL WHERE id=1002;",
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = LibraryDb::open(dir.path()).unwrap();
    db.read(|conn| {
        let last: String =
            conn.query_row("SELECT search_key FROM works WHERE id=1002", [], |row| {
                row.get(0)
            })?;
        assert_eq!(last, "abc かたかな");
        Ok(())
    })
    .unwrap();
    assert_eq!(backup_files(dir.path()), files);
}

#[test]
fn tag_suggestions_migration_leaves_v3_library_empty() {
    let dir = tempdir().unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut conn, dir.path(), &library_migrations()[..3]).unwrap();
    conn.execute(
        "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES (1,'合成','合成',0,0)",
        [],
    )
    .unwrap();
    assert!(conn.prepare("SELECT id FROM tag_suggestions").is_err());
    drop(conn);
    let db = LibraryDb::open(dir.path()).unwrap();
    db.read(|conn| {
        assert_eq!(integer_pragma(conn, "user_version"), 24);
        assert_eq!(benzi_core::db::repo::suggestions::total(conn)?, 0);
        assert_eq!(
            conn.query_row("SELECT id FROM works", [], |row| row.get::<_, i64>(0))?,
            1
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn favorites_upgrade_from_v5() {
    let dir = tempdir().unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut conn, dir.path(), &library_migrations()[..5]).unwrap();
    drop(conn);
    LibraryDb::open(dir.path())
        .unwrap()
        .read(|conn| {
            check_schema(conn, LIBRARY_TABLES, INDEXES);
            Ok(())
        })
        .unwrap();
}

#[test]
fn tag_aliases_migration_leaves_v4_library_empty() {
    let dir = tempdir().unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut conn, dir.path(), &library_migrations()[..4]).unwrap();
    assert!(conn.prepare("SELECT id FROM tag_aliases").is_err());
    drop(conn);

    let db = LibraryDb::open(dir.path()).unwrap();
    db.read(|conn| {
        assert_eq!(integer_pragma(conn, "user_version"), 24);
        assert!(benzi_core::db::repo::tag_aliases::list(conn)?.is_empty());
        Ok(())
    })
    .unwrap();
}

#[test]
fn reading_sessions_migration_preserves_v2_data_and_backs_up_before_ddl() {
    let dir = tempdir().unwrap();
    let mut v2 = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut v2, dir.path(), &library_migrations()[..2]).unwrap();
    // 复现 v2 正常打开后已完成的搜索回填。
    v2.execute_batch(
        "INSERT INTO meta(key,value) VALUES ('search_fold_version','1');
         INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,17,0);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
         VALUES (1,1,'synthetic','Synthetic',0);
         INSERT INTO works(id,title,title_norm,created_at,updated_at,search_key)
         VALUES (1,'Synthetic','synthetic',0,0,'synthetic');
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                              page_count,added_at,updated_at,seen_scan_id)
         VALUES (1,1,1,'synthetic-book','Synthetic','folder',100,20,10,0,0,1);
         INSERT INTO progress VALUES (1,7,10,23);",
    )
    .unwrap();
    drop(v2);

    let db = LibraryDb::open(dir.path()).unwrap();
    let backups = backup_files(dir.path());
    assert_eq!(backups.len(), 1);
    let snapshot = Connection::open(&backups[0]).unwrap();
    assert_eq!(integer_pragma(&snapshot, "user_version"), 2);
    assert!(snapshot.prepare("SELECT id FROM reading_sessions").is_err());
    db.read(|conn| {
        assert_eq!(integer_pragma(conn, "user_version"), 24);
        for &(table, _) in LIBRARY_TABLES {
            let sql = format!("SELECT count(*) FROM {table}");
            let count = |db: &Connection| db.query_row(&sql, [], |r| r.get::<_, i64>(0));
            match table {
                "smart_collections" => assert_eq!(count(conn)?, 3),
                "ad_signatures" | "page_marks" | "gloss_cache" | "work_online_refs"
                | "online_tags" | "online_tag_prefs" | "duplicate_ignores" | "remote_sessions"
                | "page_favorites" | "reading_sessions" | "tag_suggestions" | "tag_aliases" => {
                    assert_eq!(count(conn)?, 0)
                }
                "reading_policy" | "local_options" => assert_eq!(count(conn)?, 1),
                "reading_choices" | "reading_keys" | "reading_denials" | "reading_block_keys"
                | "reading_blocks" | "reading_targets" | "reading_receipts" => {
                    assert_eq!(count(conn)?, 0)
                }
                "local_scopes" | "local_history" | "local_history_targets" => {
                    assert_eq!(count(conn)?, 0)
                }
                "local_items" | "local_batches" | "local_evidence" | "local_changes" => {
                    assert_eq!(count(conn)?, 0)
                }
                "schema_migrations" => assert_eq!(count(conn)?, count(&snapshot)? + 22),
                _ => assert_eq!(count(conn)?, count(&snapshot)?, "{table}"),
            }
        }
        assert_eq!(settings::get_meta(conn)?, settings::get_meta(&snapshot)?);
        let progress = conn.query_row(
            "SELECT page,page_count,updated_at FROM progress",
            [],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )?;
        assert_eq!(progress, (7, 10, 23));
        Ok(())
    })
    .unwrap();
}

fn backup_files(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir.join("backups"))
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "db"))
        .collect();
    paths.sort();
    paths
}

#[test]
fn injected_upgrade_keeps_a_pre_migration_snapshot_including_wal() {
    let dir = tempdir().unwrap();
    let mut conn = open_v1(dir.path());
    conn.execute(
        "INSERT INTO meta(key,value) VALUES ('synthetic','committed')",
        [],
    )
    .unwrap();
    let uuid = settings::get_meta(&conn).unwrap().db_uuid;
    let migrations = v2("CREATE TABLE synthetic_upgrade(id INTEGER PRIMARY KEY) STRICT;");
    apply_library(&mut conn, dir.path(), &migrations).unwrap();
    assert_eq!(integer_pragma(&conn, "user_version"), 2);
    assert_eq!(settings::get_meta(&conn).unwrap().db_uuid, uuid);
    let count: i64 = conn
        .query_row("SELECT count(*) FROM schema_migrations", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 2);
    let history: (String, String) = conn
        .query_row(
            "SELECT name,checksum FROM schema_migrations WHERE version=2",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        history,
        (
            "synthetic_v2".into(),
            format!(
                "{:016x}",
                twox_hash::xxhash3_64::Hasher::oneshot(migrations[1].sql.as_bytes())
            )
        )
    );
    let files = backup_files(dir.path());
    assert_eq!(files.len(), 1);
    let file = files[0].file_name().unwrap().to_str().unwrap();
    assert!(file.starts_with("library-v1-") && file.ends_with(".db"));
    assert_eq!(file.len(), "library-v1-00000000-000000.db".len());
    let snapshot = Connection::open(&files[0]).unwrap();
    assert_eq!(integer_pragma(&snapshot, "user_version"), 1);
    let value: String = snapshot
        .query_row("SELECT value FROM meta WHERE key='synthetic'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(value, "committed");
    assert!(snapshot.prepare("SELECT * FROM synthetic_upgrade").is_err());
    apply_library(&mut conn, dir.path(), &migrations).unwrap();
    assert_eq!(backup_files(dir.path()), files);
}

#[test]
fn broken_migration_rolls_back_ddl_and_version() {
    let dir = tempdir().unwrap();
    drop(open_v1(dir.path()));
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    let migrations =
        v2("CREATE TABLE synthetic_upgrade(id INTEGER); INSERT INTO nonexistent VALUES (1);");
    let error = apply_library(&mut conn, dir.path(), &migrations).unwrap_err();
    assert_eq!(error.code(), ErrorCode::MigrationFailed);
    assert_eq!(integer_pragma(&conn, "user_version"), 1);
    assert!(conn.prepare("SELECT * FROM synthetic_upgrade").is_err());
    let version = conn
        .query_row(
            "SELECT version FROM schema_migrations WHERE version=2",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .unwrap();
    assert_eq!(version, None);
    assert_eq!(backup_files(dir.path()).len(), 1);
    drop(conn);
    assert!(LibraryDb::open(dir.path()).is_ok());
}

#[test]
fn backup_failure_stops_upgrade() {
    let dir = tempdir().unwrap();
    drop(open_v1(dir.path()));
    fs::write(dir.path().join("backups"), b"synthetic").unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    let error = apply_library(
        &mut conn,
        dir.path(),
        &v2("CREATE TABLE synthetic_upgrade(id INTEGER);"),
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::MigrationFailed);
    assert_eq!(integer_pragma(&conn, "user_version"), 1);
    assert!(conn.prepare("SELECT * FROM synthetic_upgrade").is_err());
}

#[test]
fn redirected_backup_directory_stops_upgrade() {
    let dir = tempdir().unwrap();
    let data = dir.path().join("data");
    let target = dir.path().join("target");
    fs::create_dir(&data).unwrap();
    drop(open_v1(&data));
    fs::create_dir(&target).unwrap();
    #[cfg(windows)]
    {
        // 目录联接可用普通用户权限创建，相对路径限定在本次临时目录内。
        let result = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/j", "backups", r"..\target"])
            .current_dir(&data)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, data.join("backups")).unwrap();
    assert_eq!(
        fs::canonicalize(data.join("backups")).unwrap(),
        fs::canonicalize(&target).unwrap()
    );
    let mut conn = Connection::open(data.join("library.db")).unwrap();
    let error = apply_library(
        &mut conn,
        &data,
        &v2("CREATE TABLE synthetic_upgrade(id INTEGER);"),
    )
    .unwrap_err();
    assert_eq!(error.code(), ErrorCode::MigrationFailed);
    assert_eq!(integer_pragma(&conn, "user_version"), 1);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}

#[test]
fn page_identity_upgrade_keeps_unverified_marks() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempdir()?;
    let mut conn = Connection::open(dir.path().join("library.db"))?;
    apply_library(&mut conn, dir.path(), &library_migrations()[..13])?;
    conn.execute_batch(
        "INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,17,0);
         INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
         VALUES (1,1,'synthetic','Synthetic',0);
         INSERT INTO works(id,title,title_norm,created_at,updated_at,search_key)
         VALUES (1,'Synthetic','synthetic',0,0,'synthetic');
         INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                              page_count,added_at,updated_at,seen_scan_id)
         VALUES (1,1,1,'synthetic-book','Synthetic','folder',100,20,10,0,0,1);
         INSERT INTO page_marks VALUES(1,2,'ad','manual',7,NULL,NULL);",
    )?;
    apply_library(&mut conn, dir.path(), library_migrations())?;
    assert_eq!(integer_pragma(&conn, "user_version"), 24);
    assert!(conn.query_row(
        "SELECT page_name IS NULL AND page_hash IS NULL FROM page_marks
        WHERE edition_id=1 AND page_index=2 AND kind='ad' AND source='manual' AND created_at=7",
        [],
        |row| row.get::<_, bool>(0)
    )?);
    Ok(())
}

#[test]
fn altered_history_newer_version_and_invalid_identity_are_rejected() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("library.db");
    drop(LibraryDb::open(dir.path()).unwrap());
    let conn = Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE schema_migrations SET checksum='bad' WHERE version=14",
        [],
    )
    .unwrap();
    assert_eq!(
        LibraryDb::open(dir.path()).err().unwrap().code(),
        ErrorCode::MigrationFailed
    );
    conn.pragma_update(None, "user_version", 99).unwrap();
    assert_eq!(
        LibraryDb::open(dir.path()).err().unwrap().code(),
        ErrorCode::DbTooNew
    );
    conn.pragma_update(None, "application_id", 42).unwrap();
    assert_eq!(
        LibraryDb::open(dir.path()).err().unwrap().code(),
        ErrorCode::Database
    );
    conn.pragma_update(None, "application_id", 0).unwrap();
    conn.pragma_update(None, "user_version", 0).unwrap();
    assert_eq!(
        LibraryDb::open(dir.path()).err().unwrap().code(),
        ErrorCode::Database
    );
}

#[test]
fn backups_keep_the_five_latest_across_versions() {
    let dir = tempdir().unwrap();
    drop(open_v1(dir.path()));
    let backups = dir.path().join("backups");
    fs::create_dir(&backups).unwrap();
    for (version, year) in [
        (9, 2000),
        (7, 2001),
        (5, 2002),
        (4, 2003),
        (3, 2004),
        (2, 2005),
    ] {
        fs::write(
            backups.join(format!("library-v{version}-{year}0101-123456.db")),
            [],
        )
        .unwrap();
    }
    let unrelated = backups.join("unrelated.db");
    fs::write(&unrelated, []).unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(
        &mut conn,
        dir.path(),
        &v2("CREATE TABLE synthetic_upgrade(id INTEGER);"),
    )
    .unwrap();
    for name in [
        "library-v9-20000101-123456.db",
        "library-v7-20010101-123456.db",
    ] {
        assert!(!backups.join(name).exists());
    }
    assert!(unrelated.exists());
    assert_eq!(backup_files(dir.path()).len(), 6);
}

#[test]
fn clock_rollback_preserves_the_current_pre_migration_backup() {
    let dir = tempdir().unwrap();
    drop(open_v1(dir.path()));
    let backups = dir.path().join("backups");
    fs::create_dir(&backups).unwrap();
    for day in 1..=5 {
        fs::write(
            backups.join(format!("library-v1-9999010{day}-000000.db")),
            [],
        )
        .unwrap();
    }
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(
        &mut conn,
        dir.path(),
        &v2("CREATE TABLE synthetic_upgrade(id INTEGER);"),
    )
    .unwrap();
    let files = backup_files(dir.path());
    assert_eq!(files.len(), 5);
    let fresh = files
        .iter()
        .find(|path| path.metadata().unwrap().len() > 0)
        .unwrap();
    let snapshot = Connection::open(fresh).unwrap();
    assert_eq!(integer_pragma(&snapshot, "user_version"), 1);
    assert_eq!(
        settings::get_meta(&snapshot).unwrap(),
        settings::get_meta(&conn).unwrap()
    );
}

#[test]
fn long_unicode_data_paths_support_both_databases_and_backups() {
    let dir = tempdir().unwrap();
    let component = "合成テスト".repeat(14);
    let data_dir = (0..6).fold(dir.path().to_path_buf(), |path, _| path.join(&component));
    drop(ThumbsDb::open(&data_dir).unwrap());

    let data_dir = fs::canonicalize(data_dir).unwrap();
    let library = data_dir.join("library.db");
    #[cfg(windows)]
    let mut conn = Connection::open_with_flags_and_vfs(
        &library,
        rusqlite::OpenFlags::default(),
        "win32-longpath",
    )
    .unwrap();
    #[cfg(not(windows))]
    let mut conn = Connection::open(&library).unwrap();
    apply_library(&mut conn, &data_dir, &library_migrations()[..1]).unwrap();
    drop(LibraryDb::open(&data_dir).unwrap());
    assert_eq!(integer_pragma(&conn, "user_version"), 24);
    assert_eq!(backup_files(&data_dir).len(), 1);
}

#[test]
fn public_error_codes_match_wire_contract() {
    let expected = "invalid_argument not_found already_exists conflict path_not_allowed library_offline permission_denied io unsupported_format corrupt_file path_not_unicode database db_too_new migration_failed busy cancelled timeout not_implemented network rate_limited parse_failed online_disabled internal";
    for wire in expected.split_whitespace() {
        let code = ErrorCode::parse(wire).unwrap();
        assert_eq!(code.as_str(), wire);
        assert_eq!(
            code.is_retryable(),
            matches!(
                wire,
                "network" | "rate_limited" | "io" | "busy" | "timeout" | "library_offline"
            )
        );
    }
    assert_eq!(ErrorCode::parse("unknown"), None);
}

#[test]
fn gallery_upgrade_preserves_decisions_and_retired_ids() {
    let dir = tempdir().unwrap();
    let mut conn = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut conn, dir.path(), &library_migrations()[..8]).unwrap();
    conn.execute_batch(
        "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'合成','合成',0,0);
    INSERT INTO tag_suggestions VALUES
      (1,1,'author','a','a',0.9,'filename','pending',0,0),
      (2,1,'content','b','b',0.7,'title','rejected',0,0),
      (8,1,'content','c','c',0.7,'title','pending',0,0);
    DELETE FROM tag_suggestions WHERE id=8;",
    )
    .unwrap();
    drop(conn);
    LibraryDb::open(dir.path()).unwrap().write(|tx|{
        assert_eq!(tx.query_row("SELECT count(*) FROM tag_suggestions WHERE (id=1 AND state='pending') OR (id=2 AND state='rejected')",[],|r|r.get::<_,i64>(0))?,2);
        tx.execute("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at)
         VALUES(1,'content','d','d',0.7,'online',1,1)",[])?;
        assert_eq!(tx.last_insert_rowid(),9);
        Ok(())
    }).unwrap()
}

#[test]
fn multi_source_upgrade_preserves_eh() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..14]).unwrap();
    db.execute_batch("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'合成','合成',0,0);
INSERT INTO work_online_refs(work_id,site,gid,token,fetched_at) VALUES(1,'eh',123,'abcdef1234',1);
INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,created_at,updated_at) VALUES(1,'author','a','a',0.9,'online',0,0);").unwrap();
    apply_library(&mut db, dir.path(), library_migrations()).unwrap();
    use benzi_core::{db::repo::WorkId, online};
    let tx = db.transaction().unwrap();
    for p in ["chaika", "hitomi"] {
        online::upsert_work_ref(&tx, WorkId(1), p, "abc", None, 2).unwrap();
    }
    let refs = online::list_work_refs(&tx, WorkId(1)).unwrap();
    assert_eq!(refs.len(), 3);
    assert_eq!(refs[0].provider, "chaika");
    assert_eq!(refs[2].external_id, "123");
    assert_eq!(refs[2].fetched_at, 1);
    assert_eq!(
        online::remembered(&tx, WorkId(1)).unwrap().unwrap().token,
        "abcdef1234"
    );
    online::upsert_work_ref(
        &tx,
        WorkId(1),
        "eh",
        "456",
        Some(r#"{"token":"9876543210"}"#),
        3,
    )
    .unwrap();
    assert_eq!(
        online::remembered(&tx, WorkId(1)).unwrap().unwrap().gid,
        456
    );
    assert_eq!(online::list_work_refs(&tx, WorkId(1)).unwrap().len(), 4);
    assert_eq!(
        benzi_core::db::repo::suggestions::for_work(&tx, WorkId(1)).unwrap()[0]
            .source_provider
            .as_deref(),
        Some("eh")
    );
}

#[test]
fn migrate_work_notes_from_v15_twice() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..15]).unwrap();
    db.execute_batch(
        "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'合成','合成',0,0)",
    )
    .unwrap();
    for _ in 0..2 {
        apply_library(&mut db, dir.path(), library_migrations()).unwrap();
        assert_eq!(integer_pragma(&db, "user_version"), 24);
        assert!(db.query_row("SELECT title='合成' AND notes IS NULL AND notes_updated_at IS NULL FROM works WHERE id=1", [], |r| r.get::<_,bool>(0)).unwrap());
    }
}

#[test]
fn migrate_remote_device_id_from_v17_twice_preserves_sessions() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..17]).unwrap();
    db.execute_batch(
        "INSERT INTO remote_sessions(id,token_hash,device_name,created_at,last_seen_at,expires_at)
         VALUES(1,zeroblob(32),'phone',1,2,3)",
    )
    .unwrap();
    for _ in 0..2 {
        apply_library(&mut db, dir.path(), library_migrations()).unwrap();
        assert_eq!(integer_pragma(&db, "user_version"), 24);
        assert!(db
            .query_row(
                "SELECT role='admin' AND user_id=1 AND device_id IS NULL AND token_hash=zeroblob(32) AND device_name='phone'
             AND created_at=1 AND last_seen_at=2 AND expires_at=3 FROM remote_sessions WHERE id=1",
                [],
                |row| row.get::<_, bool>(0),
            )
            .unwrap());
    }
}

#[test]
fn series_cover_and_presets_once() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..19]).unwrap();
    db.execute(
        "INSERT INTO smart_collections VALUES(1,'3星喜欢','{}',0,0,0)",
        [],
    )
    .unwrap();
    apply_library(&mut db, dir.path(), library_migrations()).unwrap();
    assert_eq!(integer_pragma(&db, "user_version"), 24);
    assert!(db.query_row("SELECT count(*)=3 AND sum(json_extract(query,'$.ratingMin') IS NULL)=1 AND sum(json_extract(query,'$.ratingMin') IN (8,10))=2 FROM smart_collections",[],|r|r.get::<_,bool>(0)).unwrap());
    let positions = db
        .prepare("SELECT position FROM smart_collections ORDER BY position")
        .unwrap()
        .query_map([], |r| r.get::<_, i64>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(positions, [0, 1, 2]);
    db.execute("DELETE FROM smart_collections", []).unwrap();
    apply_library(&mut db, dir.path(), library_migrations()).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM smart_collections", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn integer_ratings_backup_and_restart() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    apply_library(&mut db, dir.path(), &library_migrations()[..20]).unwrap();
    for score in [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(17),
        Some(19),
        Some(20),
    ] {
        db.execute("INSERT INTO works(title,title_norm,rating,rating_source,created_at,updated_at) VALUES('test','test',?1,'manual',1,1)", [score]).unwrap();
    }
    db.execute(
        "INSERT INTO settings VALUES('folders.heart_ratings','[1,17,20]',0)",
        [],
    )
    .unwrap();
    db.execute(
        r#"INSERT INTO smart_collections(name,query,position,created_at,updated_at)
           VALUES('half','{"version":1,"ratingMin":7.5,"ratingMax":8.5,"unrated":false}',99,0,0)"#,
        [],
    )
    .unwrap();
    let scores = |conn: &Connection| {
        conn.query_row(
            "SELECT group_concat(coalesce(rating,'-'),',' ORDER BY id) FROM works",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    let backups = dir.path().join("backups");
    fs::write(&backups, b"blocked").unwrap();
    assert!(apply_library(&mut db, dir.path(), library_migrations()).is_err());
    assert_eq!(integer_pragma(&db, "user_version"), 20);
    assert_eq!(scores(&db), "-,0,1,2,17,19,20");
    fs::remove_file(backups).unwrap();
    for _ in 0..2 {
        db = Connection::open(dir.path().join("library.db")).unwrap();
        apply_library(&mut db, dir.path(), library_migrations()).unwrap();
        assert_eq!(scores(&db), "-,-,1,1,9,10,10");
        assert_eq!(db.query_row("SELECT json_extract(query,'$.ratingMax') FROM smart_collections WHERE name='3星喜欢'",[],|r|r.get::<_, i64>(0)).unwrap(),8);
        assert!(db.query_row("SELECT json_extract(query,'$.ratingMin')=8 AND json_extract(query,'$.ratingMax')=9 AND json_extract(query,'$.unrated')=0 FROM smart_collections WHERE name='half'", [], |r|r.get::<_,bool>(0)).unwrap());
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM works WHERE (rating IS NULL AND rating_source IS NULL) OR (rating IS NOT NULL AND rating_source='manual')",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap(),
            7
        );
        assert_eq!(
            db.query_row(
                "SELECT value FROM settings WHERE key='folders.heart_ratings'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "[1,9,10]"
        );
        for bad in [0.0, 1.5, 11.0] {
            assert!(db.execute("UPDATE works SET rating=?1", [bad]).is_err());
        }
    }
    let files = backup_files(dir.path());
    assert_eq!(files.len(), 1);
    assert_eq!(
        scores(&Connection::open(&files[0]).unwrap()),
        "-,0,1,2,17,19,20"
    );
}
