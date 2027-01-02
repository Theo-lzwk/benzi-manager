//! 桌面已有标签选择和单标签删除，只使用全新合成库与隔离备份。
use benzi_core::db::{
    backup, registration,
    repo::{tags, tags::TagNamespace as Ns, TagId, WorkId},
    LibraryDb,
};
use benzi_core::{
    db::repo::{tags::selection as selections, works},
    error::DbError,
    online::Dictionary,
};
use rusqlite::Connection;

#[path = "tag_safety/deletion.rs"]
mod deletion;
#[path = "tag_safety/selection.rs"]
mod selection;
use std::fs;
use tempfile::{tempdir, TempDir};

struct Fixture {
    db: LibraryDb,
    uid: String,
    tag: TagId,
    dir: TempDir,
}

fn fixture() -> Fixture {
    let dir = tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let uid = db.read(registration::identity).unwrap();
    let tag = db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO meta VALUES('data_generation','1');
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(1,'A','a',1,1),(2,'B','b',2,2);",
            )?;
            let other = tags::get_or_create(tx, Ns::Personal, "旅行", 1)?;
            tags::add_manual(tx, WorkId(1), other, 2)?;
            tags::get_or_create(tx, Ns::Content, "旅行", 3)
        })
        .unwrap();
    Fixture { db, uid, tag, dir }
}

fn target(db: &LibraryDb, tag: TagId) -> (tags::Tag, String) {
    db.read(|c| {
        Ok((
            tags::get(c, tag)?,
            benzi_core::reading_tags::policy::identity(c, tag.0)?,
        ))
    })
    .unwrap()
}

impl Fixture {
    fn sql(&self, sql: &str) {
        let sql = sql.to_owned();
        self.db
            .write(move |tx| Ok(tx.execute_batch(&sql)?))
            .unwrap()
    }

    fn revision(&self) -> String {
        self.db.read(backup::restore_revision).unwrap()
    }

    fn page(
        &self,
        namespace: Option<Ns>,
        query: Option<&str>,
        cursor: Option<selections::Cursor>,
        limit: u32,
    ) -> Result<selections::Page, DbError> {
        self.db.read(|conn| {
            selections::candidates(
                conn,
                selections::Library {
                    uid: self.uid.clone(),
                    generation: 1,
                },
                &Dictionary::default(),
                namespace,
                query.map(str::to_owned),
                cursor,
                limit,
            )
        })
    }

    fn choice(&self) -> selections::Choice {
        self.page(Some(Ns::Content), Some("旅行"), None, 1)
            .unwrap()
            .items
            .remove(0)
            .choice
    }

    fn add(
        &self,
        choice: &selections::Choice,
        ids: &[i64],
    ) -> Result<(tags::Tag, Vec<WorkId>), DbError> {
        let ids = works::WorkSelection::new(ids.iter().copied().map(WorkId).collect())?;
        let choice = choice.clone();
        self.db
            .write(move |tx| works::add_existing_tag(tx, &ids, &choice, &Dictionary::default(), 5))
    }

    fn backup(&self) -> std::path::PathBuf {
        let package = self.dir.path().join("synthetic.bzbak");
        let stage = tempdir().unwrap();
        backup::create(
            &self.db,
            None,
            b"[]",
            b"{}",
            stage.path(),
            &mut fs::File::create_new(&package).unwrap(),
        )
        .unwrap();
        package
    }

    fn restore(&self, package: &std::path::Path) -> (LibraryDb, TempDir) {
        let copy = tempdir().unwrap();
        let manifest = backup::prepare(package, copy.path()).unwrap();
        assert_eq!(manifest.library_uid.as_deref(), Some(self.uid.as_str()));
        let revision = {
            let db = Connection::open(copy.path().join("library.db")).unwrap();
            backup::restore_revision(&db).unwrap()
        };
        backup::finish_restore(copy.path(), &manifest, &revision, &self.uid, 2, "{}").unwrap();
        let restored = LibraryDb::open(copy.path()).unwrap();
        assert_eq!(restored.read(registration::identity).unwrap(), self.uid);
        (restored, copy)
    }
}

#[test]
fn backup_restores_both_tag_identities_and_manual_choice() {
    let f = fixture();
    let package = f.backup();
    let (restored, _copy) = f.restore(&package);
    for tag in [f.tag, TagId(1)] {
        assert_eq!(target(&restored, tag), target(&f.db, tag));
    }
    restored
        .read(|conn| {
            assert!(conn
                .prepare("SELECT 1 FROM reading_choices WHERE work_id=1 AND tag_id=1 AND active=1")?
                .exists([])?);
            assert!(conn
                .prepare("SELECT 1 FROM meta WHERE key='data_generation' AND value='2'")?
                .exists([])?);
            Ok(())
        })
        .unwrap();
}

#[path = "tag_safety/performance.rs"]
mod performance;
