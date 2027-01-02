//! 用真实设置入口切换索引副本。临时对象在写连接上，预检通过不代表能信任提交时的结构。
use super::*;
use benzi_core::db::repo::settings;

fn tracking(f: &Fixture, enabled: bool) {
    f.db.write(move |tx| {
        let mut opts = settings::get(tx)?;
        opts.library_index_copy = enabled;
        settings::set(tx, &opts, 10)
    })
    .unwrap();
}

fn reopen(f: Fixture) -> Fixture {
    let Fixture { db, uid, tag, dir } = f;
    drop(db);
    let db = LibraryDb::open(dir.path()).unwrap();
    Fixture { db, uid, tag, dir }
}

fn temporary(f: &Fixture) -> (Vec<String>, Vec<(i64, i64)>) {
    f.db.write(|tx| {
        let mut schema = tx.prepare(
            "SELECT json_array(type,name,tbl_name,sql) FROM temp.sqlite_schema ORDER BY type,name",
        )?;
        let objects = schema
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let dirty = if objects.is_empty() {
            vec![]
        } else {
            let mut stmt = tx.prepare("SELECT root,changed FROM temp.copy_dirty ORDER BY root")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        Ok((objects, dirty))
    })
    .unwrap()
}

#[test]
fn legal_copy_tracking_on_off_and_restart_keep_other_rows_and_restore_identity() {
    for (toggle, restart, count) in [
        (None, false, 0),
        (Some(true), false, 37),
        (Some(true), true, 37),
        (Some(false), false, 1),
        (Some(false), true, 0),
    ] {
        let mut f = fixture();
        f.sql(ROOT);
        if let Some(enabled) = toggle {
            tracking(&f, true);
            if !enabled {
                tracking(&f, false);
            }
        }
        if restart {
            f = reopen(f);
        }
        let temp = temporary(&f);
        assert_eq!(temp.0.len(), count);
        if toggle == Some(true) {
            assert_eq!(temp.1, [(1, 0)]);
        }
        let before = f.revision();
        let others = f.others();
        let original = target(&f.db, f.tag);
        let package = f.backup();
        let plan = f.preview(f.choice()).unwrap();
        let rollback: Result<(), _> = f.db.write(move |tx| {
            deletion::delete(tx, &Dictionary::default(), plan)?;
            Err(DbError::Conflict("回滚副本设置下的删除"))
        });
        assert!(matches!(
            rollback,
            Err(DbError::Conflict("回滚副本设置下的删除"))
        ));
        assert_eq!(before, f.revision());
        assert_eq!(temp, temporary(&f));
        let previous = f.db.read(policy::revision).unwrap();
        let choice = f.choice();
        f.delete(f.preview(choice.clone()).unwrap()).unwrap();
        assert_eq!(previous + 1, f.db.read(policy::revision).unwrap());
        assert_eq!(temp, temporary(&f));
        assert_eq!(others, f.others());
        assert!(f.db.read(|c| tags::get(c, f.tag)).is_err());
        let (restored, _dir) = f.restore(&package);
        assert_eq!(target(&restored, f.tag), original);
        assert!(restored
            .read(|c| deletion::preview(c, &Dictionary::default(), choice))
            .is_err());
    }
}

#[test]
fn lookalikes_partial_sets_and_additions_to_copy_tracking_never_run() {
    for sql in [
        "DROP TRIGGER temp.copy_tags_DELETE",
        "DROP TRIGGER temp.copy_tags_DELETE;
          CREATE TEMP TRIGGER copy_tags_DELETE AFTER DELETE ON main.tags
          BEGIN DELETE FROM work_tags; END",
        "CREATE TEMP TABLE extra(value INTEGER)",
        "CREATE TEMP TRIGGER extra AFTER DELETE ON main.tags BEGIN DELETE FROM work_tags; END",
        "CREATE INDEX temp.copy_extra ON copy_dirty(changed)",
        "CREATE TEMP VIEW works AS SELECT 2 AS id",
        "ALTER TABLE temp.copy_dirty ADD COLUMN extra INTEGER",
    ] {
        let f = fixture();
        tracking(&f, true);
        let preview = f.preview(f.choice()).unwrap();
        f.sql(sql);
        let before = f.revision();
        let temp = temporary(&f);
        assert!(f.delete(preview).is_err(), "{sql}");
        assert_eq!(before, f.revision());
        assert_eq!(temp, temporary(&f));
    }
    let f = fixture();
    let preview = f.preview(f.choice()).unwrap();
    f.sql("CREATE TEMP TABLE copy_dirty(root, changed)");
    let before = f.revision();
    assert!(f.delete(preview).is_err());
    assert_eq!(before, f.revision());
}
