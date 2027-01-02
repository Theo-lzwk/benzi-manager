//! 通过真实预览、源快照、两侧裁剪、核验和重开检查人工关系。
use benzi_core::db::{
    backup,
    partition::{self, Binding, Choice, Decision, Preview},
    registration,
    repo::{
        collections,
        duplicates::{self, Kind},
        editions::{self, Fingerprint},
        recycle, tags, EditionId, SeriesId, WorkId,
    },
    LibraryDb, ThumbsDb,
};
use benzi_platform::recycle::Recycle;
use rusqlite::{Connection, OpenFlags};
use std::{fs, io, path::Path};
use tempfile::TempDir;

struct Fixture {
    src: Connection,
    binding: Binding,
    data: TempDir,
    _source: TempDir,
}

impl Fixture {
    fn new() -> Self {
        let source = tempfile::tempdir().unwrap();
        drop(LibraryDb::open(source.path()).unwrap());
        let src = Connection::open(source.path().join("library.db")).unwrap();
        src.execute_batch(
            "PRAGMA foreign_keys=ON;
             INSERT OR REPLACE INTO meta VALUES('data_generation','1');
             INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,5,1);
             INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
             VALUES(1,1,'A','甲',1),(2,1,'B','乙',1);
             INSERT INTO works(id,title,title_norm,created_at,updated_at)
             VALUES(10,'共享','共享',1,2),(11,'甲作','甲作',1,2),(22,'乙作','乙作',1,2);
             INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,
                                  added_at,updated_at,seen_scan_id)
             VALUES(101,10,1,'a','a','zip',10,0,4,1,1,0),(102,10,1,'b','b','zip',10,0,4,1,1,0),
                   (201,10,2,'c','c','zip',10,0,4,1,1,0),(202,10,2,'d','d','zip',10,0,4,1,1,0),
                   (111,11,1,'e','e','zip',20,0,4,1,1,0),(222,22,2,'f','f','zip',20,0,4,1,1,0);",
        ).unwrap();
        let uid = registration::identity(&src).unwrap();
        Self {
            src,
            binding: Binding {
                uid,
                generation: 1,
                registry_revision: 2,
            },
            data: tempfile::tempdir().unwrap(),
            _source: source,
        }
    }

    fn sql(&self, sql: &str) {
        self.src.execute_batch(sql).unwrap();
    }

    fn preview(&self) -> Preview {
        partition::preview(&self.src, &self.binding, &[2]).unwrap()
    }

    fn decisions(preview: &Preview, custom: &[(&str, Choice)]) -> Vec<Decision> {
        preview
            .details()
            .conflicts
            .iter()
            .map(|conflict| {
                let choice = custom
                    .iter()
                    .find(|(k, _)| *k == conflict.key)
                    .map(|(_, v)| *v)
                    .unwrap_or_else(|| *conflict.allowed.last().unwrap());
                Decision {
                    key: conflict.key.clone(),
                    choice,
                }
            })
            .collect()
    }

    fn split(&self, preview: &Preview, custom: &[(&str, Choice)]) -> [Connection; 2] {
        let decisions = Self::decisions(preview, custom);
        partition::stage(
            &self.src,
            &self.binding,
            preview,
            &decisions,
            self.data.path(),
        )
        .unwrap();
        ["retained", "moved"].map(|name| {
            let path = self
                .data
                .path()
                .join(&preview.details().operation_id)
                .join(name)
                .join("library.db");
            Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
        })
    }

    fn refuses(&self) {
        assert!(partition::preview(&self.src, &self.binding, &[2]).is_err());
        assert_eq!(self.data.path().read_dir().unwrap().count(), 0);
    }
}

fn ids(db: &Connection, sql: &str) -> Vec<i64> {
    db.prepare(sql)
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn exists(db: &Connection, sql: &str) -> bool {
    db.prepare(sql).unwrap().exists([]).unwrap()
}

const PERSONAL: &str = r#"
    UPDATE works SET rating=9,rating_source='manual',notes='跨根笔记',notes_updated_at=3,acquired_at=42 WHERE id=10;
    UPDATE works SET rating=7,rating_source='folder',notes='本侧笔记',notes_updated_at=8 WHERE id=22;
    INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES
     (1,'content','共','共',1),(2,'ip','否','否',1),(3,'content','甲','甲',1),(4,'content','乙','乙',1),
     (5,'personal','闲','闲',1),(6,'group','组','组',1),(7,'ip','目标','目标',1),(8,'ip','新名','新名',1);
    INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at)
     VALUES(10,1,'manual',1,1),(11,3,'manual',1,1),(22,4,'manual',1,1),(22,7,'rule',0,1),(22,8,'manual',1,1);
    INSERT INTO tag_vetoes VALUES(10,2,1);
    INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
     VALUES(10,'content','待','待',0.8,'filename','pending',5,5),(10,'content','拒','拒',0.5,'title','rejected',6,6);
    INSERT INTO tag_aliases VALUES(1,'样例','样例','ip','目标',1,2),(2,'忽略','忽略',NULL,NULL,1,1);
    INSERT INTO online_tags VALUES('parody','样例',1,3);
    INSERT INTO settings VALUES('local.renamed.["ip","旧名"]','8',5);
    INSERT INTO folder_rules VALUES(1,1,'a','personal_tag','甲类','manual',2),(2,2,'b','series','乙类','manual',2);
    INSERT INTO ad_signatures(id,hash,group_tag_id,sample_edition_id,sample_page,created_at) VALUES(51,10,6,222,0,1);
"#;

#[test]
fn shared_fields_and_linked_objections_follow_explicit_decisions() {
    let f = Fixture::new();
    f.sql(PERSONAL);
    let preview = f.preview();
    let tags = preview
        .details()
        .conflicts
        .iter()
        .find(|c| c.key == "work:10:tags")
        .unwrap();
    assert_eq!(tags.count, 4);
    assert!(
        tags.label.contains("否决 1")
            && tags.label.contains("待选 1")
            && tags.label.contains("已拒绝 1")
    );
    assert!(preview
        .details()
        .conflicts
        .iter()
        .all(|c| !c.label.contains("跨根笔记")));
    let [left, right] = f.split(
        &preview,
        &[
            ("work:10:rating", Choice::Both),
            ("work:10:notes", Choice::Retained),
            ("work:10:tags", Choice::Moved),
            ("work:10:acquired", Choice::Moved),
        ],
    );
    assert!(exists(
        &left,
        "SELECT 1 FROM works WHERE id=10 AND rating=9 AND rating_source='manual'
        AND notes='跨根笔记' AND notes_updated_at=3 AND acquired_at IS NULL"
    ));
    assert!(exists(
        &right,
        "SELECT 1 FROM works WHERE id=10 AND rating=9 AND rating_source='manual'
        AND notes IS NULL AND notes_updated_at IS NULL AND acquired_at=42"
    ));
    assert!(exists(&right, "SELECT 1 FROM works WHERE id=22 AND notes='本侧笔记' AND rating=7 AND rating_source='folder'"));
    assert_eq!(ids(&left, "SELECT id FROM tags ORDER BY id"), [3, 5, 7, 8]);
    assert_eq!(
        ids(&right, "SELECT id FROM tags ORDER BY id"),
        [1, 2, 4, 6, 7, 8]
    );
    assert_eq!(ids(&left, "SELECT tag_id FROM work_tags"), [3]);
    assert_eq!(
        ids(&right, "SELECT tag_id FROM work_tags ORDER BY tag_id"),
        [1, 4, 7, 8]
    );
    assert_eq!(ids(&right, "SELECT tag_id FROM tag_vetoes"), [2]);
    assert_eq!(ids(&right, "SELECT count(*) FROM tag_suggestions"), [2]);
    assert!(exists(
        &right,
        "SELECT 1 FROM tag_suggestions WHERE state='rejected' AND name='拒'"
    ));
    assert!(!exists(
        &left,
        "SELECT 1 FROM tag_suggestions UNION ALL SELECT 1 FROM tag_vetoes"
    ));
    assert_eq!(ids(&left, "SELECT id FROM tag_aliases ORDER BY id"), [1, 2]);
    assert!(exists(&left, "SELECT 1 FROM online_tags WHERE alias_id=1"));
    assert!(exists(
        &left,
        "SELECT 1 FROM settings WHERE key GLOB 'local.renamed.*' AND value='8'"
    ));
    assert!(!exists(&right, "SELECT 1 FROM tag_aliases UNION ALL SELECT 1 FROM settings WHERE key GLOB 'local.renamed.*'"));
    assert_eq!(ids(&left, "SELECT id FROM folder_rules"), [1]);
    assert_eq!(ids(&right, "SELECT id FROM folder_rules"), [2]);
    assert_eq!(ids(&right, "SELECT group_tag_id FROM ad_signatures"), [6]);
    assert_eq!(
        f.preview().details().source_revision,
        preview.details().source_revision
    );
}

const SERIES: &str = "
    INSERT INTO series(id,name,name_norm,source,created_at,cover_edition_id) VALUES
     (71,'共享系列','共享系列','manual',1,201),(72,'留','留','manual',1,111),
     (73,'迁','迁','manual',1,222),(74,'空','空','manual',1,NULL);
    INSERT INTO work_series VALUES (10,71,1.5,'manual'),(11,71,1,'manual'),(22,71,2,'folder'),
      (11,72,1,'manual'),(22,73,1,'manual');
";

#[test]
fn covers_follow_editions_collections_keep_filters_tombstones_order_and_watermark() {
    let f = Fixture::new();
    f.sql(PERSONAL);
    f.sql(SERIES);
    f.sql(r#"
        DELETE FROM smart_collections WHERE name='4星喜欢';
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(9,'content','旧词','旧词',1);
        INSERT INTO smart_collections VALUES
        (41,'完整筛选','{"version":2,"seriesId":71,"rootId":2,"includeTags":[3],"excludeTags":[4,9],"tagNames":{"3":"甲","4":"乙","9":"旧词"}}',4,1,2),
        (42,'两侧选择','{"version":2,"seriesId":71,"ratingMin":7}',5,1,2),
        (43,'原库限定','{"version":2,"rootId":1}',6,1,2),
        (700,'删除','{"version":2}',7,1,1);
        DELETE FROM tags WHERE id=9;
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(9,'ip','复用','复用',3);
        INSERT INTO work_tags(work_id,tag_id,source,confirmed,created_at) VALUES(11,9,'manual',1,5);
        DELETE FROM smart_collections WHERE id=700;
    "#);
    let preview = f.preview();
    let rule = preview
        .details()
        .conflicts
        .iter()
        .find(|c| c.key == "series:71")
        .unwrap();
    assert_eq!(rule.allowed, [Choice::Moved, Choice::Both]);
    assert_eq!(rule.count, 3);
    assert!(rule.label.contains("封面在新库"));
    let [left, right] = f.split(
        &preview,
        &[
            ("series:71", Choice::Both),
            ("collection:42", Choice::Retained),
        ],
    );
    assert_eq!(
        ids(&left, "SELECT id FROM series ORDER BY id"),
        [71, 72, 74]
    );
    assert_eq!(ids(&right, "SELECT id FROM series ORDER BY id"), [71, 73]);
    assert!(exists(
        &left,
        "SELECT 1 FROM series WHERE id=71 AND cover_edition_id IS NULL"
    ));
    assert!(exists(
        &right,
        "SELECT 1 FROM series WHERE id=71 AND cover_edition_id=201"
    ));
    assert_eq!(
        tags::series_members(&left, SeriesId(71)).unwrap(),
        [WorkId(11), WorkId(10)]
    );
    assert_eq!(
        tags::series_members(&right, SeriesId(71)).unwrap(),
        [WorkId(10), WorkId(22)]
    );
    assert!(exists(
        &right,
        "SELECT 1 FROM work_series WHERE work_id=10 AND ordinal=1.5 AND source='manual'"
    ));
    assert_eq!(
        ids(&left, "SELECT id FROM smart_collections ORDER BY position"),
        [1, 3, 42, 43]
    );
    assert_eq!(
        ids(&right, "SELECT id FROM smart_collections ORDER BY position"),
        [1, 3, 41]
    );
    assert_eq!(
        ids(
            &right,
            "SELECT position FROM smart_collections ORDER BY position"
        ),
        [0, 1, 2]
    );
    for db in [&left, &right] {
        assert_eq!(
            ids(
                db,
                "SELECT seq FROM sqlite_sequence WHERE name='smart_collections'"
            ),
            [700]
        );
    }
    let rows = collections::list(&right).unwrap();
    let item = &rows[2];
    assert_eq!(item.query["rootId"], 2);
    assert_eq!(item.query["seriesId"], 71);
    assert_eq!(item.query["includeTags"], serde_json::json!([3]));
    assert_eq!(item.query["excludeTags"], serde_json::json!([4]));
    assert_eq!(item.missing_tags, ["旧词"]);
    assert!(exists(
        &right,
        "SELECT 1 FROM smart_collections WHERE id=41 AND json_extract(query,'$.deletedTags.9')=1"
    ));
    assert!(!exists(&right, "SELECT 1 FROM tags WHERE id=9"));
    assert!(!exists(&right, "SELECT 1 FROM work_tags WHERE tag_id=3"));
}

#[test]
fn contradictory_choices_rejected_before_creating_any_staged_output() {
    let f = Fixture::new();
    f.sql(SERIES);
    f.sql(r#"INSERT INTO smart_collections VALUES(40,'共享合集','{"version":2,"seriesId":71}',5,1,1)"#);
    let p = f.preview();
    let decisions = Fixture::decisions(
        &p,
        &[
            ("series:71", Choice::Retained),
            ("collection:40", Choice::Both),
        ],
    );
    assert!(partition::stage(&f.src, &f.binding, &p, &decisions, f.data.path()).is_err());
    assert_eq!(f.data.path().read_dir().unwrap().count(), 0);
    let [left, right] = f.split(
        &p,
        &[
            ("series:71", Choice::Retained),
            ("collection:40", Choice::Retained),
        ],
    );
    assert!(exists(
        &left,
        "SELECT 1 FROM series WHERE id=71 AND cover_edition_id IS NULL"
    ));
    assert!(!exists(
        &right,
        "SELECT 1 FROM series WHERE id=71 UNION ALL SELECT 1 FROM work_series WHERE series_id=71"
    ));
}

#[test]
fn invalid_references_do_not_silently_relax_collection_filters() {
    let f = Fixture::new();
    f.sql(SERIES);
    for query in [
        r#"{"version":2,"rootId":42}"#,
        r#"{"version":2,"seriesId":999}"#,
        r#"{"version":2,"rootId":1,"seriesId":73}"#,
        r#"{"version":2,"seriesId":"71"}"#,
        r#"{"version":2,"rootId":1,"rootId":2}"#,
        r#"{"version":2,"includeTags":[1],"tagNames":{"1":"孤立"}}"#,
        r#"{"version":2,"excludeTags":[1],"tagNames":{"1":"孤立"},"deletedTags":{"1":0}}"#,
        r#"{"version":2,"excludeTags":[1],"deletedTags":{"1":1}}"#,
        r#"{"version":2,"tagNames":{"1":"无来源快照"}}"#,
        r#"{"version":2,"deletedTags":{"1":1}}"#,
        r#"{"version":2,"futureIds":[1]}"#,
        r#"{"version":2,"text":{"workId":22}}"#,
        r#"{"version":2,"formats":["zip",{"rootId":2}]}"#,
        r#"{"version":2,"expandAliases":"false"}"#,
        r#"{"version":2,"sort":"new_sort"}"#,
        r#"{"version":1}"#,
        "{",
    ] {
        f.src
            .execute(
                "INSERT INTO smart_collections VALUES(42,'异常',?,5,1,1)",
                [query],
            )
            .unwrap();
        f.refuses();
        f.sql("DELETE FROM smart_collections WHERE id=42");
    }
    let _ = f.preview();
    f.sql("UPDATE series SET cover_edition_id=111 WHERE id=73");
    f.refuses();
    f.sql("UPDATE series SET cover_edition_id=222 WHERE id=73; UPDATE editions SET status='missing' WHERE id=222");
    f.refuses();
    f.sql("UPDATE series SET cover_edition_id=NULL WHERE id=73");
    let _ = f.preview();
    f.sql(r#"INSERT INTO settings VALUES('local.renamed.["ip","缺失"]','222',1)"#);
    f.refuses();
}

#[test]
fn duplicate_groups_follow_their_own_kind_key_and_member_snapshot() {
    let f = Fixture::new();
    f.sql(
        "UPDATE editions SET fp=zeroblob(16), fp_algo=1 WHERE work_id=10;
        INSERT INTO duplicate_ignores VALUES
        ('versions','10','[101,102,201,202]',7),
        ('exact','zip:1:00000000000000000000000000000000','[101,102,201,202]',8),
        ('suspected','101','[101,111,201,222]',9),
        ('suspected','102','[102,202]',10),
        ('suspected','111','[111,201,202]',11);",
    );
    let p = f.preview();
    let choices: Vec<_> = p
        .details()
        .conflicts
        .iter()
        .filter(|c| c.key.starts_with("duplicates:"))
        .collect();
    assert_eq!(choices.len(), 5);
    assert_eq!(choices[2].allowed, [Choice::AcknowledgeLoss]);
    assert!(choices[2].label.contains("两侧忽略记录都失效"));
    let wrong = Fixture::decisions(&p, &[(choices[2].key.as_str(), Choice::Both)]);
    assert!(p.check_decisions(&wrong).is_err());
    assert_eq!(choices[3].allowed, [Choice::Moved]);
    // 两条疑似组在新库都映射到 201，不能合并或覆盖任何一条。
    let all = Fixture::decisions(&p, &[]);
    assert!(partition::stage(&f.src, &f.binding, &p, &all, f.data.path()).is_err());
    assert_eq!(f.data.path().read_dir().unwrap().count(), 0);
    let [left, right] = f.split(
        &p,
        &[
            (choices[1].key.as_str(), Choice::Retained),
            (choices[0].key.as_str(), Choice::Moved),
        ],
    );
    assert!(exists(&left, "SELECT 1 FROM duplicate_ignores WHERE kind='versions' AND key='10' AND members='[101,102]'"));
    assert!(exists(&right, "SELECT 1 FROM duplicate_ignores WHERE kind='versions' AND key='10' AND members='[201,202]'"));
    assert!(!exists(
        &left,
        "SELECT 1 FROM duplicate_ignores WHERE kind='exact'"
    ));
    assert!(exists(&right,"SELECT 1 FROM duplicate_ignores WHERE kind='exact' AND members='[201,202]' AND created_at=8"));
    assert!(exists(&left,"SELECT 1 FROM duplicate_ignores WHERE kind='suspected' AND key='101' AND members='[101,111]' AND created_at=9"));
    assert!(exists(&right,"SELECT 1 FROM duplicate_ignores WHERE kind='suspected' AND key='201' AND members='[201,202]' AND created_at=11"));
    assert_eq!(ids(&left, "SELECT count(*) FROM duplicate_ignores"), [2]);
    assert_eq!(ids(&right, "SELECT count(*) FROM duplicate_ignores"), [3]);
    assert_eq!(ids(&f.src, "SELECT count(*) FROM duplicate_ignores"), [5]);
}

#[test]
fn invalid_duplicate_kind_key_or_edition_members_block_preview() {
    let f = Fixture::new();
    for (kind, key, members) in [
        ("versions", "23", "[101,102]"),
        ("versions", "010", "[101,102]"),
        ("versions", "0", "[101,102]"),
        ("versions", "10", "[0,101]"),
        ("versions", "10", "[-1,101]"),
        ("versions", "10", "[101,223]"),
        ("versions", "10", "[101,101]"),
        ("suspected", "223", "[101,102]"),
        ("suspected", "01", "[101,102]"),
        ("suspected", "101", "[101,999]"),
        ("suspected", "101", "[102,101]"),
        ("suspected", "private", "[101,102]"),
        ("suspected", "101", "[101]"),
        ("suspected", "101", "[101,\"102\"]"),
        ("exact", "zip:1:00", "[101,102]"),
        (
            "exact",
            "zip:1:0000000000000000000000000000000A",
            "[101,102]",
        ),
        (
            "exact",
            "zip:01:00000000000000000000000000000000",
            "[101,102]",
        ),
        (
            "exact",
            "zip:0:00000000000000000000000000000000",
            "[101,102]",
        ),
        (
            "exact",
            "zip:1:00000000000000000000000000000000:extra",
            "[101,102]",
        ),
        (
            "exact",
            "other:1:00000000000000000000000000000000",
            "[101,102]",
        ),
        ("other", "10", "[101,102]"),
    ] {
        f.src
            .execute(
                "INSERT INTO duplicate_ignores VALUES(?,?,?,1)",
                (kind, key, members),
            )
            .unwrap();
        f.refuses();
        f.sql("DELETE FROM duplicate_ignores");
    }
    let _ = f.preview();
}

#[test]
fn shared_suggestions_only_require_a_decision_and_duplicate_or_stale_choices_fail() {
    let f = Fixture::new();
    f.sql("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
           VALUES(10,'content','独立','独立',0.9,'filename','pending',1,1)");
    let p = f.preview();
    let choices = Fixture::decisions(&p, &[("work:10:tags", Choice::Retained)]);
    let tag = choices.iter().find(|c| c.key == "work:10:tags").unwrap();
    assert!(p.check_decisions(std::slice::from_ref(tag)).is_err());
    let mut duplicate = choices.clone();
    duplicate.push(tag.clone());
    assert!(p.check_decisions(&duplicate).is_err());
    let mut excess = choices.clone();
    excess.push(Decision {
        key: "work:11:tags".into(),
        choice: Choice::Both,
    });
    assert!(p.check_decisions(&excess).is_err());
    f.sql("UPDATE tag_suggestions SET state='rejected'");
    assert!(partition::stage(&f.src, &f.binding, &p, &choices, f.data.path()).is_err());
    assert_eq!(f.data.path().read_dir().unwrap().count(), 0);
    let [left, right] = f.split(&f.preview(), &[("work:10:tags", Choice::Retained)]);
    assert!(exists(
        &left,
        "SELECT 1 FROM tag_suggestions WHERE state='rejected'"
    ));
    assert!(!exists(&right, "SELECT 1 FROM tag_suggestions"));
}

#[test]
fn no_shared_data_needs_no_choices_and_deleted_defaults_stay_deleted() {
    let f = Fixture::new();
    f.sql(
        "DELETE FROM editions WHERE root_id=2 AND work_id=10;
           DELETE FROM smart_collections;
           INSERT INTO duplicate_ignores VALUES('versions','10','[101,102]',1)",
    );
    let p = f.preview();
    assert!(p.details().conflicts.is_empty());
    let [left, right] = f.split(&p, &[]);
    assert!(collections::list(&left).unwrap().is_empty());
    assert!(collections::list(&right).unwrap().is_empty());
    assert_eq!(ids(&left, "SELECT count(*) FROM duplicate_ignores"), [1]);
    assert_eq!(ids(&right, "SELECT count(*) FROM duplicate_ignores"), [0]);
}

fn duplicate(preview: &Preview, kind: &str) -> partition::Conflict {
    preview
        .details()
        .conflicts
        .iter()
        .find(|c| c.key.starts_with(&format!("duplicates:{kind}:")))
        .unwrap()
        .clone()
}

struct Bin;
impl Recycle for Bin {
    fn recycle(&self, path: &Path) -> io::Result<()> {
        // 仅替代系统回收动作。保留合成文件，核验拆分也不碰它。
        assert_eq!(fs::read(path)?, b"temporary");
        Ok(())
    }
}

#[test]
fn pruned_and_recycled_members_require_confirmation_without_expanding_a_live_subset() {
    let f = Fixture::new();
    let volume = tempfile::tempdir().unwrap();
    let sample = volume.path().join("A").join("b");
    fs::create_dir(volume.path().join("A")).unwrap();
    fs::write(&sample, b"temporary").unwrap();
    let tx = f.src.unchecked_transaction().unwrap();
    duplicates::ignore(&tx, Kind::Versions, "10", vec![101, 102, 201, 202], 1).unwrap();
    duplicates::ignore(&tx, Kind::Suspected, "101", vec![101, 102, 111], 2).unwrap();
    tx.execute("UPDATE editions SET status='missing' WHERE id=101", [])
        .unwrap();
    assert_eq!(editions::prune_missing(&tx, None).unwrap(), (1, 0));
    assert_eq!(
        recycle::trash(
            &tx,
            EditionId(102),
            |_| Some(volume.path().to_owned()),
            &Bin
        )
        .unwrap(),
        (WorkId(10), false)
    );
    tx.commit().unwrap();
    let p = f.preview();
    let survivors = duplicate(&p, "versions");
    let lost = duplicate(&p, "suspected");
    assert_eq!(survivors.allowed, [Choice::Moved]);
    assert!(survivors.label.contains("已删除 2") && survivors.label.contains("有效子集"));
    assert_eq!(lost.allowed, [Choice::AcknowledgeLoss]);
    let decisions = Fixture::decisions(&p, &[]);
    for key in [&survivors.key, &lost.key] {
        let mut incomplete = decisions.clone();
        incomplete.retain(|item| &item.key != key);
        assert!(partition::stage(&f.src, &f.binding, &p, &incomplete, f.data.path()).is_err());
        assert_eq!(f.data.path().read_dir().unwrap().count(), 0);
    }
    let staged = partition::stage(&f.src, &f.binding, &p, &decisions, f.data.path()).unwrap();
    partition::verify(&f.src, &f.binding, &p, &decisions, f.data.path(), &staged).unwrap();
    let base = f.data.path().join(&p.details().operation_id);
    let left = Connection::open_with_flags(
        base.join("retained/library.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert!(!exists(&left, "SELECT 1 FROM duplicate_ignores"));
    let moved = LibraryDb::open(base.join("moved")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let thumbs = ThumbsDb::open(cache.path()).unwrap();
    let list = || duplicates::list(&moved, &thumbs, Some(Kind::Versions), true).unwrap();
    let groups = list();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].member_ids, [201, 202]);
    assert!(groups[0].ignored);
    moved.write(|tx| {
        tx.execute("INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                    VALUES(10,2,'later','later','zip',1,1,2,4,4,0)",[])?;
        Ok(())
    }).unwrap();
    assert!(!list()[0].ignored);
    assert!(exists(
        &f.src,
        "SELECT 1 FROM duplicate_ignores WHERE members='[101,102,201,202]'"
    ));
    assert_eq!(fs::read(sample).unwrap(), b"temporary");
}

#[test]
fn changed_fingerprints_or_work_members_are_never_retargeted() {
    let f = Fixture::new();
    let key = "zip:1:00000000000000000000000000000000";
    f.sql("UPDATE editions SET fp=zeroblob(16),fp_algo=1 WHERE id IN (101,102,111,201);");
    let tx = f.src.unchecked_transaction().unwrap();
    duplicates::ignore(&tx, Kind::Exact, key, vec![101, 102, 111, 201], 1).unwrap();
    duplicates::ignore(&tx, Kind::Versions, "10", vec![101, 102, 201, 202], 2).unwrap();
    // 使用扫描入库时的真实指纹更新入口，模拟重扫和读取失败。
    editions::set_fingerprint(
        &tx,
        EditionId(111),
        Some(Fingerprint {
            bytes: [9; 16],
            algorithm: 1,
        }),
        3,
    )
    .unwrap();
    editions::set_fingerprint(&tx, EditionId(201), None, 4).unwrap();
    tx.execute("UPDATE editions SET work_id=22 WHERE id=201", [])
        .unwrap();
    tx.commit().unwrap();
    let p = f.preview();
    let exact = duplicate(&p, "exact");
    let versions = duplicate(&p, "versions");
    assert_eq!(exact.allowed, [Choice::Retained]);
    assert_eq!(versions.allowed, [Choice::Retained]);
    assert!(exact.label.contains("格式或指纹变化 2"));
    assert!(versions.label.contains("作品归属变化 1"));
    let [left, right] = f.split(&p, &[]);
    assert_eq!(
        ids(
            &left,
            "SELECT count(*) FROM duplicate_ignores WHERE members='[101,102]'"
        ),
        [2]
    );
    assert!(!exists(&right, "SELECT 1 FROM duplicate_ignores"));
    // 索引副本归并时，旧作品被整个归并且删除。其旧快照不能转给新作品。
    f.sql("UPDATE editions SET work_id=11 WHERE work_id=10; DELETE FROM works WHERE id=10;");
    let p = f.preview();
    assert_eq!(duplicate(&p, "versions").allowed, [Choice::AcknowledgeLoss]);
    let [left, right] = f.split(&p, &[]);
    for db in [&left, &right] {
        assert!(!exists(
            db,
            "SELECT 1 FROM duplicate_ignores WHERE kind='versions'"
        ));
    }
}

#[test]
fn offline_members_keep_identity_and_an_unignored_suspected_key_is_rebuilt_locally() {
    let f = Fixture::new();
    let tx = f.src.unchecked_transaction().unwrap();
    duplicates::ignore(&tx, Kind::Versions, "10", vec![101, 102], 1).unwrap();
    duplicates::ignore(&tx, Kind::Suspected, "101", vec![101, 102, 201, 222], 2).unwrap();
    duplicates::unignore(&tx, Kind::Suspected, "101", &[101, 102]).unwrap();
    tx.execute_batch(
        "UPDATE editions SET status='missing' WHERE id=101;
                      UPDATE editions SET status='unreadable' WHERE id=102;",
    )
    .unwrap();
    tx.commit().unwrap();
    let p = f.preview();
    let suspect = duplicate(&p, "suspected");
    assert_eq!(suspect.allowed, [Choice::Moved]);
    assert!(suspect.label.contains("原键已不在成员中"));
    let [left, right] = f.split(&p, &[]);
    assert!(exists(&left,"SELECT 1 FROM duplicate_ignores WHERE kind='versions' AND members='[101,102]' AND key='10'"));
    assert!(exists(&right,"SELECT 1 FROM duplicate_ignores WHERE kind='suspected' AND members='[201,222]' AND key='201'"));
}

#[test]
fn save_as_requires_a_history_notice_but_does_not_partition_the_original_snapshot() {
    let f = Fixture::new();
    f.sql("INSERT INTO duplicate_ignores VALUES('versions','10','[101,102,201]',1),('suspected','111','[111,222]',2);
        UPDATE editions SET status='missing' WHERE id IN (101,111)");
    let tx = f.src.unchecked_transaction().unwrap();
    assert_eq!(editions::prune_missing(&tx, None).unwrap(), (2, 1));
    tx.commit().unwrap();
    let stage = tempfile::tempdir().unwrap();
    let archive = f.data.path().join("synthetic.bzbak");
    let library = LibraryDb::open(f._source.path()).unwrap();
    backup::create(
        &library,
        None,
        b"[]",
        br#"{"entries":[]}"#,
        stage.path(),
        &mut fs::File::create_new(&archive).unwrap(),
    )
    .unwrap();
    drop(library);
    let prepared = tempfile::tempdir().unwrap();
    let manifest = backup::prepare(&archive, prepared.path()).unwrap();
    let db = Connection::open_with_flags(
        prepared.path().join("library.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let p = partition::preview_copy(&db, &manifest).unwrap();
    assert!(p
        .impacts
        .iter()
        .any(|i| i.label.contains("已删除的版本编号") && i.count == 2));
    let dest = f.data.path().join("confirmed");
    assert!(partition::prepare_copy(&db, &dest).is_err());
    assert!(!dest.exists());
    let mut stale = p.clone();
    stale.impacts.clear();
    assert!(partition::prepare_confirmed_copy(&db, &manifest, &stale, &dest).is_err());
    assert!(!dest.exists());
    let candidate = partition::prepare_confirmed_copy(&db, &manifest, &p, &dest).unwrap();
    partition::verify_candidate(&dest, &candidate).unwrap();
    let copied =
        Connection::open_with_flags(dest.join("library.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert!(exists(
        &copied,
        "SELECT 1 FROM duplicate_ignores WHERE members='[101,102,201]' AND key='10'"
    ));
    assert!(exists(
        &copied,
        "SELECT 1 FROM duplicate_ignores WHERE members='[111,222]' AND key='111'"
    ));
    assert_eq!(
        ids(
            &copied,
            "SELECT seq FROM sqlite_sequence WHERE name='editions'"
        ),
        [222]
    );
    assert_ne!(registration::identity(&copied).unwrap(), f.binding.uid);
    f.sql("INSERT INTO duplicate_ignores VALUES('suspected','223','[222,223]',9)");
    assert!(partition::preview_copy(&f.src, &manifest).is_err());
}

#[test]
fn edited_presets_and_alias_search_require_their_own_confirmation() {
    let f = Fixture::new();
    f.sql(r#"
        UPDATE smart_collections SET query='{"version":2,"ratingMin":6,"ratingMax":8}' WHERE id=1;
        UPDATE smart_collections SET query='{"version":2,"ratingMin":8,"ratingMax":9,"includeTags":[],"excludeTags":[],"tagNames":{}}' WHERE id=2;
        INSERT INTO smart_collections VALUES(44,'文本搜索',
           '{"version":2,"text":"别名","rootId":2,"formats":["zip","cbz"],"sort":"last_read","status":"ok","expandAliases":true}',3,2,2);
        INSERT INTO tag_aliases VALUES(1,'别名','别名','ip','目标名',1,2);
    "#);
    let p = f.preview();
    assert!(p
        .details()
        .conflicts
        .iter()
        .all(|c| c.key != "collection:1"));
    let text = p
        .details()
        .conflicts
        .iter()
        .find(|c| c.key == "collection:44")
        .unwrap();
    assert_eq!(text.allowed, [Choice::Moved]);
    assert!(text.label.contains("个人别名"));
    let [left, right] = f.split(&p, &[("collection:2", Choice::Retained)]);
    assert_eq!(
        ids(&left, "SELECT id FROM smart_collections ORDER BY position"),
        [1, 2, 3]
    );
    assert_eq!(
        ids(&right, "SELECT id FROM smart_collections ORDER BY position"),
        [1, 3, 44]
    );
    assert!(exists(
        &right,
        "SELECT 1 FROM smart_collections WHERE id=1 AND json_extract(query,'$.ratingMax')=8"
    ));
    let rows = collections::list(&right).unwrap();
    assert_eq!(rows[2].query["text"], "别名");
    assert_eq!(rows[2].query["expandAliases"], true);
    assert!(!exists(&right, "SELECT 1 FROM tag_aliases"));
}

#[test]
fn keeping_shared_tags_on_both_sides_preserves_vetoes_and_personal_rules_stay_local() {
    let f = Fixture::new();
    f.sql(PERSONAL);
    f.sql(
        r#"
        INSERT INTO settings VALUES('local.mapping.["parody","另名"]',
              '{"rawTag":"parody:另名","action":"map","namespace":"content","name":"乙"}',1);
        UPDATE editions SET status='missing' WHERE id=202;
    "#,
    );
    let p = f.preview();
    let [left, right] = f.split(
        &p,
        &[
            ("work:10:tags", Choice::Both),
            ("work:10:rating", Choice::Moved),
        ],
    );
    for db in [&left, &right] {
        assert!(exists(
            db,
            "SELECT 1 FROM work_tags WHERE work_id=10 AND tag_id=1 AND confirmed=1"
        ));
        assert!(exists(
            db,
            "SELECT 1 FROM tag_vetoes WHERE work_id=10 AND tag_id=2"
        ));
        assert!(exists(
            db,
            "SELECT 1 FROM tag_suggestions WHERE work_id=10 AND state='rejected'"
        ));
    }
    assert!(exists(
        &left,
        "SELECT 1 FROM works WHERE id=10 AND rating IS NULL AND rating_source IS NULL"
    ));
    assert!(exists(&left, "SELECT 1 FROM tags WHERE id=4"));
    assert!(!exists(&left, "SELECT 1 FROM work_tags WHERE tag_id=4"));
    assert!(exists(
        &left,
        "SELECT 1 FROM settings WHERE key GLOB 'local.mapping.*'"
    ));
    assert!(!exists(
        &right,
        "SELECT 1 FROM settings WHERE key GLOB 'local.mapping.*'"
    ));
    assert!(exists(
        &right,
        "SELECT 1 FROM editions WHERE id=202 AND status='missing'"
    ));
}
