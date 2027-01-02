//! 从真实 23 结构升级，旁作不挂载，仅在当前库按同分类原词查证。
use benzi_core::{
    db::{
        migrate, registration,
        repo::{
            tag_aliases,
            tags::{self, TagNamespace as Ns},
            TagId, WorkId,
        },
        LibraryDb,
    },
    local_metadata::{
        mapping::{self, Action, Rule},
        Mode, Rules,
    },
    online::Dictionary,
    reading_tags::{inspect, Candidate, Context},
};
use rusqlite::Connection;
use std::{fs, time::Instant};
use tempfile::{tempdir, TempDir};

struct Shelf {
    db: LibraryDb,
    dir: TempDir,
    dict: Dictionary,
    context: Context,
}
impl Shelf {
    fn new() -> Self {
        let dir = tempdir().unwrap();
        let data = dir.path().join("db");
        let current = dir.path().join("root").join("current");
        fs::create_dir_all(&current).unwrap();
        fs::create_dir(&data).unwrap();
        fs::write(
            current.join("ComicInfo.xml"),
            "<ComicInfo><Tags>artist:hanami</Tags><PageCount>1</PageCount></ComicInfo>",
        )
        .unwrap();
        let mut db = Connection::open(data.join("library.db")).unwrap();
        migrate::apply_library(&mut db, &data, &migrate::library_migrations()[..23]).unwrap();
        db.execute_batch("BEGIN;
        INSERT INTO meta VALUES('data_generation','1');
        INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,1),(2,22,1);
        INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'root','甲',1),(2,2,'prior','乙',1);
        INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'甲','甲',1,1),(2,'乙','乙',1,1);
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
          VALUES(1,1,1,'current','甲','folder',1,1,1,1,1,0),(2,2,2,'prior','乙','folder',1,1,1,1,1,0);
        INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
          SELECT 1,uid,1,'{}','full','completed',0,1,'{}' FROM local_options;
        INSERT INTO local_items(batch,work,state) VALUES(1,2,'done');
        INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
          VALUES(1,2,2,'test',1,'xml','Artist:ＨＡＮＡＭＩ','author','旧译名'),
          (1,2,2,'test',1,'xml','group:hanami','circle','其他分类');
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
           (1,'author','旧译名','旧译名',1),(2,'circle','其他分类','其他分类',1);
        INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,1,'manual',0),(2,2,'manual',0);
        COMMIT;").unwrap();
        let library_uid = registration::identity(&db).unwrap();
        drop(db);
        let db = LibraryDb::open(&data).unwrap();
        let dict = Dictionary::parse(
            r#"{"version":6,"data":[{"namespace":"artist","data":{"hanami":{"name":"新译名"}}}]}"#
                .as_bytes(),
        )
        .unwrap();
        let context = Context {
            library_uid,
            generation: 1,
            selection: 1,
            rules_revision: 1,
        };
        Self {
            db,
            dir,
            dict,
            context,
        }
    }
    fn read(&self) -> Candidate {
        self.db
            .read(|c| {
                let changes = c.total_changes();
                let view = inspect(
                    c,
                    &self.context,
                    WorkId(1),
                    Some(&Rules {
                        author: Mode::Auto,
                        ..Rules::default()
                    }),
                    &self.dict,
                    |serial| {
                        assert_eq!(serial, 11);
                        Some(self.dir.path().to_owned())
                    },
                )?;
                assert_eq!(changes, c.total_changes());
                assert!(view.automatic.is_empty());
                assert_eq!(view.remaining, 1);
                Ok(view.candidates.into_iter().next().unwrap())
            })
            .unwrap()
    }
    fn sql(&self, sql: &'static str) {
        self.db.write(move |tx| Ok(tx.execute_batch(sql)?)).unwrap()
    }
}

#[test]
fn verified_prior_translation_only_while_valid() {
    let s = Shelf::new();
    assert_eq!(s.read().target_id, Some(1));
    let alias = s
        .db
        .write(|tx| tag_aliases::upsert(tx, None, "hanami", Some((Ns::Author, "另一个别名")), 2))
        .unwrap();
    assert_eq!(s.read().reason, "ambiguous");
    s.db.write(move |tx| tag_aliases::delete(tx, alias.id, 3))
        .unwrap();
    for (invalidate,restore) in [
 ("UPDATE roots SET enabled=0 WHERE id=2","UPDATE roots SET enabled=1 WHERE id=2"),
 ("UPDATE local_evidence SET active=-1","UPDATE local_evidence SET active=1"),
 ("UPDATE local_evidence SET parser=2","UPDATE local_evidence SET parser=1"),
 ("UPDATE local_evidence SET revision=''","UPDATE local_evidence SET revision='test'"),
 ("UPDATE local_batches SET state='partial_undo'","UPDATE local_batches SET state='completed'"),
 ("INSERT INTO local_history VALUES(1)","DELETE FROM local_history"),
 ("UPDATE local_evidence SET gallery=1;INSERT INTO work_online_refs VALUES(2,'eh','2',NULL,0)","DELETE FROM work_online_refs"),
 ("DELETE FROM work_tags WHERE tag_id=1","INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,1,'manual',0)"),
 ]{
    s.sql(invalidate);
    assert_eq!(s.read().name,"新译名","{invalidate}");
    s.sql(restore);
    assert_eq!(s.read().target_id,Some(1));
 }
    s.db.write(|tx| {
        tags::rename(tx, TagId(1), "另名")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(s.read().name, "新译名");
}

#[test]
fn conflicting_evidence_and_personal_mapping() {
    let s = Shelf::new();
    s.sql("INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(3,'author','重名','重名',1);
 INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,3,'manual',0);
 INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm)
 VALUES(1,2,2,'test',1,'xml','artist:hanami','',json_array('artist:hanami',json_array('author','重名')),'artist','hanami');");
    assert_eq!(s.read().reason, "ambiguous");
    mapping::save(
        &s.db,
        &s.context.library_uid,
        vec![Rule {
            raw_tag: "artist:hanami".into(),
            action: Action::Map,
            namespace: Some(Ns::Author),
            name: Some("重名".into()),
        }],
    )
    .unwrap();
    assert_eq!(s.read().target_id, Some(3));
}

#[test]
fn unrelated_history_is_never_loaded() {
    let s = Shelf::new();
    s.sql(
        "WITH RECURSIVE n(i) AS(VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<20000)
 INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,raw_ns,raw_norm)
 SELECT 1,2,2,'test',1,'xml','artist:x'||i,'','invalid-'||i,'artist','x'||i FROM n;",
    );
    assert_eq!(s.read().name, "旧译名");
    let mut timings = Vec::new();
    for _ in 0..21 {
        let now = Instant::now();
        assert_eq!(s.read().target_id, Some(1));
        timings.push(now.elapsed().as_micros());
    }
    timings.sort();
    eprintln!(
        "reading hot 20k unrelated (us) p50={} p95={} max={}",
        timings[10], timings[19], timings[20]
    );
}

#[test]
fn interrupted_backfill_keeps_old_rows_and_retries_across_pages() {
    let dir = tempdir().unwrap();
    let mut db = Connection::open(dir.path().join("library.db")).unwrap();
    let versions = migrate::library_migrations();
    migrate::apply_library(&mut db, dir.path(), &versions[..23]).unwrap();
    db.execute_batch(
        "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'旧','旧',0,0);
        INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,total,counts)
          SELECT 1,uid,1,'{}','full','completed',0,1,'{}' FROM local_options;
        INSERT INTO local_items(batch,work,state) VALUES(1,1,'done');
        WITH RECURSIVE n(i) AS(VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<1025)
        INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm,active)
        SELECT 1,1,1,'test',1,'xml','Artist:Ｙ'||i,'author','y'||i,i%3-1 FROM n;
        CREATE TRIGGER stop_upgrade BEFORE INSERT ON schema_migrations WHEN NEW.version=24
          BEGIN SELECT RAISE(ABORT,'stop'); END;",
    )
    .unwrap();
    assert!(migrate::apply_library(&mut db, dir.path(), versions).is_err());
    assert_eq!(registration::inspect(&db).unwrap().version, 23);
    assert!(db.prepare("SELECT raw_norm FROM local_evidence").is_err());
    db.execute("DROP TRIGGER stop_upgrade", []).unwrap();
    migrate::apply_library(&mut db, dir.path(), versions).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM local_evidence WHERE raw_ns='artist' AND raw_norm=norm",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1025
    );
}
