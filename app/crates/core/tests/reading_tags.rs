//! T-P3-059 只读检查。数据准备和主动修改都在预览调用外完成。
mod scan_support;

use benzi_core::{
    db::{
        repo::{
            tag_aliases,
            tags::{self, TagNamespace as Ns},
            WorkId,
        },
        LibraryDb,
    },
    local_metadata::{
        mapping::{self, Action, Rule},
        Mode, Rules,
    },
    online::Dictionary,
    reading_tags::{inspect, Action as CandidateAction, Context, Snapshot, State},
};
use rusqlite::{Connection, OpenFlags};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Instant, SystemTime},
};
use tempfile::TempDir;

const BOOK: WorkId = WorkId(1);

struct Shelf {
    db: LibraryDb,
    tmp: TempDir,
    context: Context,
    rules: Rules,
    dict: Dictionary,
    offline: Option<u32>,
}

fn tree(root: &Path) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
    let mut files = Vec::new();
    for item in fs::read_dir(root).unwrap() {
        let path = item.unwrap().path();
        let info = fs::metadata(&path).unwrap();
        let bytes = if info.is_dir() {
            files.extend(tree(&path));
            Vec::new()
        } else {
            fs::read(&path).unwrap()
        };
        files.push((path, info.modified().unwrap(), bytes));
    }
    files.sort();
    files
}

fn xml(words: &str) -> String {
    format!("<ComicInfo><Tags>{words}</Tags><PageCount>1</PageCount></ComicInfo>")
}

impl Shelf {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let db = LibraryDb::open(tmp.path().join("db")).unwrap();
        fs::create_dir(tmp.path().join("合成")).unwrap();
        let library_uid = db
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO meta VALUES('data_generation','1');
                 INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,0),(2,22,0),(3,33,0);
                 INSERT INTO roots(id,volume_id,rel_path,display_name,added_at)
                   VALUES(1,1,'合成/1','目录',0),(2,2,'合成/2','压缩',0),(3,3,'合成/3','无关',0);
                 INSERT INTO works(id,title,title_norm,created_at,updated_at)
                   VALUES(1,'甲','甲',0,0),(2,'乙','乙',0,0),(3,'丙','丙',0,0);
                 INSERT INTO jobs(kind,priority,state,resource,created_at,updated_at)
                   VALUES('local_import',1,'queued','db',0,0);",
                )?;
                Ok(tx.query_row("SELECT uid FROM local_options", [], |r| r.get(0))?)
            })
            .unwrap();
        Self {
            db,
            tmp,
            context: Context {
                library_uid,
                generation: 1,
                selection: 1,
                rules_revision: 1,
            },
            rules: Rules {
                archives: true,
                author: Mode::Auto,
                content: Mode::Auto,
                ..Rules::default()
            },
            dict: Dictionary::default(),
            offline: None,
        }
    }

    fn add(&self, work: i64, root: i64, name: &'static str, format: &'static str) -> PathBuf {
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                page_count,added_at,updated_at,seen_scan_id) VALUES(?,?,?,'合成',?,0,1,1,0,0,1)",
                    rusqlite::params![work, root, name, format],
                )?;
                Ok(())
            })
            .unwrap();
        let dir = self.tmp.path().join("合成").join(root.to_string());
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        if format == "folder" {
            fs::create_dir(&path).unwrap();
            fs::write(path.join("001.jpg"), b"page").unwrap();
        }
        path
    }

    fn book(&self, work: i64, words: &str) -> PathBuf {
        let path = self
            .add(
                work,
                1,
                match work {
                    1 => "甲",
                    2 => "乙",
                    _ => "丙",
                },
                "folder",
            )
            .join("ComicInfo.xml");
        fs::write(&path, xml(words)).unwrap();
        path
    }

    fn block(&self, action: Action) {
        mapping::save(
            &self.db,
            &self.context.library_uid,
            vec![Rule {
                raw_tag: "other:摄影".into(),
                action,
                namespace: None,
                name: None,
            }],
        )
        .unwrap();
    }

    fn reader(&self) -> Connection {
        Connection::open_with_flags(self.db.path(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
    }

    fn preview(&self, work: i64) -> Snapshot {
        self.check(&self.reader(), WorkId(work), Some(&self.rules), &[11])
            .0
    }

    // 挂载回调按卷缓存。卷 33 只挂载无关作品，任何越界访问都必须失败。
    fn check(
        &self,
        c: &Connection,
        work: WorkId,
        rules: Option<&Rules>,
        expected: &[u32],
    ) -> (Snapshot, u128) {
        let source = self.tmp.path().join("合成");
        let before = tree(&source);
        let stamp = || {
            let version: i64 = c
                .query_row("PRAGMA data_version", [], |r| r.get(0))
                .unwrap();
            let queued: i64 = c
                .query_row("SELECT count(*) FROM jobs WHERE state='queued'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            (c.total_changes(), version, queued)
        };
        let previous = stamp();
        assert!(previous.2 >= 1);
        let mut mounts = Vec::new();
        let start = Instant::now();
        let result = inspect(c, &self.context, work, rules, &self.dict, |serial| {
            mounts.push(serial);
            assert!(expected.contains(&serial), "意外挂载 {serial}");
            (Some(serial) != self.offline).then(|| self.tmp.path().to_owned())
        });
        let elapsed = start.elapsed().as_micros();
        assert_eq!(before, tree(&source));
        assert_eq!(previous, stamp());
        let view = result.unwrap();
        assert_eq!(mounts, expected);
        assert_eq!(view.work_id, work.0);
        assert_eq!(view.remaining, view.counts.values().sum::<usize>());
        assert_eq!(view.remaining, view.candidates.len());
        assert_eq!(
            view.remaining,
            view.candidates
                .iter()
                .map(|v| &v.id)
                .collect::<BTreeSet<_>>()
                .len()
        );
        (view, elapsed)
    }
}

#[test]
fn bounded_three_versions_share_candidates_and_repeat_with_no_side_effects() {
    let mut shelf = Shelf::new();
    let data = r#"{"gmetadata":[{"gid":17,"filecount":"1","tags":["artist:旅人","other:摄影","other:露营","other:美食"]}]}"#;
    let json = shelf.add(1, 1, "甲", "folder").join("metadata.json");
    fs::write(&json, data).unwrap();
    for (name, format, zip64) in [("乙.zip", "zip", false), ("丙.cbz", "cbz", true)] {
        let path = shelf.add(1, 2, name, format);
        fs::write(
            path,
            scan_support::archive(
                &[
                    (b"book/1.png", b"page"),
                    (b"book/info.json", data.as_bytes()),
                ],
                zip64,
            ),
        )
        .unwrap();
    }
    let other = shelf.add(2, 3, "旁作", "folder");
    fs::write(other.join("ComicInfo.xml"), xml("artist:旁作")).unwrap();
    let mut previous = None;
    for extra in [0, 3000] {
        if extra > 0 {
            shelf.db.write(move |tx|{
                tx.execute("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<?1)
                        INSERT INTO tags(namespace,name,name_norm,created_at)
                          SELECT 'author','无关'||n,'无关'||n,0 FROM seq",[extra])?;
                tx.execute_batch(
                    "INSERT INTO online_tags(namespace,raw,encounters) SELECT 'artist',name,1 FROM tags;
                     INSERT INTO work_tags(work_id,tag_id,source,created_at) SELECT 2,id,'manual',0 FROM tags;
                     INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,counts)
                      SELECT 1,uid,1,'{}','scan','completed',0,'{}' FROM local_options;
                     INSERT INTO local_items(batch,work,state) VALUES(1,2,'done');
                     INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
                      SELECT 1,2,4,'old',1,'xml','artist:'||name,namespace,name_norm FROM tags;"
                )?;
                Ok(())
            }).unwrap();
        }
        let mut first = Vec::new();
        let mut warm = Vec::new();
        for _ in 0..5 {
            let c = shelf.reader();
            let (cold, us) = shelf.check(&c, BOOK, Some(&shelf.rules), &[11, 22]);
            first.push(us);
            let (hot, us) = shelf.check(&c, BOOK, Some(&shelf.rules), &[11, 22]);
            warm.push(us);
            assert_eq!(cold, hot);
            assert_eq!(cold.editions.len(), 3);
            assert!(cold.editions.iter().all(|e| e.status == "ok"
                && !e.revision.is_empty()
                && e.source_revision.is_some()));
            assert_eq!(cold.remaining, 4);
            assert!(cold.candidates.iter().all(|v| v.edition_ids == [1, 2, 3]));
            if let Some(old) = previous.replace(cold) {
                assert_eq!(&old, &hot);
            }
        }
        eprintln!("各 {extra} 条旁作标签、在线词与历史，合成 3 作 4 版本，当前作 3 版本 2 卷 4 词，系统热缓存，单位 μs，新连接首读 {first:?}，同连接复读 {warm:?}");
    }
    shelf.rules.archives = false;
    let folder = shelf.preview(1);
    assert_eq!(folder.remaining, 4);
    assert!(folder.candidates.iter().all(|v| v.edition_ids == [1]));
    assert_eq!(
        folder
            .editions
            .iter()
            .filter(|e| e.reason == "archives_disabled")
            .count(),
        2
    );
    let disabled = shelf.check(&shelf.reader(), BOOK, None, &[]).0;
    assert!(disabled.editions.is_empty());
    assert_eq!(disabled.remaining, 0);
    shelf.rules.archives = true;
    fs::write(&json, data.replace("17", "18")).unwrap();
    let conflict = shelf
        .check(&shelf.reader(), BOOK, Some(&shelf.rules), &[11, 22])
        .0;
    assert!(conflict.editions.iter().all(|e| e.status == "conflict"));
    assert!(conflict
        .candidates
        .iter()
        .all(|v| v.state != State::Eligible));
}

#[test]
fn unavailable_sources_do_not_erase_formal_tags_or_masquerade_as_empty() {
    let mut shelf = Shelf::new();
    let broken = shelf.add(1, 2, "损坏.zip", "zip");
    fs::write(broken, b"broken").unwrap();
    let big = shelf.add(1, 1, "超限", "folder");
    fs::write(big.join("ComicInfo.xml"), vec![0; 1_048_577]).unwrap();
    shelf.add(1, 1, "空", "folder");
    shelf.add(1, 3, "未启用", "folder");
    shelf
        .db
        .write(|tx| {
            tx.execute("UPDATE roots SET enabled=0 WHERE id=3", [])?;
            let tag = tags::get_or_create(tx, Ns::Author, "已录入", 1)?;
            tags::add_manual(tx, BOOK, tag, 1)
        })
        .unwrap();
    for (offline, reason) in [(None, "invalid_archive"), (Some(22), "offline")] {
        shelf.offline = offline;
        let v = shelf
            .check(&shelf.reader(), BOOK, Some(&shelf.rules), &[22, 11])
            .0;
        assert_eq!(v.remaining, 0);
        assert_eq!(v.formal.len(), 1);
        assert_eq!(v.formal[0].name, "已录入");
        let reasons = v
            .editions
            .iter()
            .map(|e| e.reason.as_str())
            .collect::<Vec<_>>();
        assert_eq!(reasons, [reason, "size_limit", "no_metadata", "inactive"]);
        eprintln!("受限检查，4 版本 2 卷，原因 {reasons:?}");
    }
}

#[test]
fn evidence_revisions_include_sidecar_bytes_selection_rules_and_user_edits() {
    let mut shelf = Shelf::new();
    let path = shelf.book(1, "artist:甲");
    let initial = shelf.preview(1);
    fs::write(path.with_file_name("001.jpg"), b"changed-page").unwrap();
    let replaced = shelf.preview(1);
    assert_ne!(initial.revision, replaced.revision);
    assert_ne!(
        initial.editions[0].source_revision,
        replaced.editions[0].source_revision
    );
    assert_eq!(initial.editions[0].revision, replaced.editions[0].revision);
    fs::write(path, xml("artist:乙")).unwrap();
    let changed = shelf.preview(1);
    assert_ne!(replaced.revision, changed.revision);
    assert_ne!(initial.editions[0].revision, changed.editions[0].revision);
    shelf.context.selection += 1;
    let selected = shelf.preview(1);
    assert_ne!(changed.revision, selected.revision);
    shelf.context.rules_revision += 1;
    let revised = shelf.preview(1);
    assert_ne!(selected.revision, revised.revision);
    assert_eq!(revised.candidates[0].state, State::Eligible);
    shelf.rules.author = Mode::Pending;
    let pending = shelf.preview(1);
    assert_ne!(revised.revision, pending.revision);
    assert_eq!(pending.candidates[0].state, State::Manual);
    shelf.rules.author = Mode::Skip;
    assert_eq!(shelf.preview(1).remaining, 0);
    shelf.rules.author = Mode::Pending;
    shelf
        .db
        .write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "乙", 1)?;
            tags::add_manual(tx, BOOK, id, 1)
        })
        .unwrap();
    let joined = shelf.preview(1);
    assert_ne!(pending.revision, joined.revision);
    assert_eq!(joined.remaining, 0);
    assert_eq!(joined.formal.len(), 1);
}

fn names(snapshot: &Snapshot) -> BTreeSet<&str> {
    snapshot
        .candidates
        .iter()
        .map(|v| v.name.as_str())
        .collect()
}

#[test]
fn decisions_apply_only_to_their_book_or_library() {
    let a = Shelf::new();
    let b = Shelf::new();
    let words = "other:旅行,other:摄影,other:露营,other:美食";
    a.book(1, words);
    a.book(2, &format!("{words},other:旅途,other:登山"));
    b.book(1, words);
    let initial = a.preview(1);
    let foreign = b.preview(1);
    assert_ne!(initial.revision, foreign.revision);
    assert_eq!(initial.remaining, 4);
    assert_eq!(
        names(&initial),
        BTreeSet::from(["旅行", "摄影", "露营", "美食"])
    );
    let travel =
        a.db.write(|tx| {
            let tag = tags::get_or_create(tx, Ns::Content, "旅行", 1)?;
            tags::add_manual(tx, BOOK, tag, 1)?;
            tag_aliases::upsert(tx, None, "旅途", Some((Ns::Content, "旅行")), 1)?;
            Ok(tag)
        })
        .unwrap();
    assert_eq!(a.preview(1).remaining, 3);
    a.block(Action::Block);
    a.db.write(|tx|{
        tx.execute("INSERT INTO tag_suggestions(work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
            VALUES(1,'content','露营','露营',1,'local','rejected',1,1)",[])?;
        Ok(())
    }).unwrap();
    assert_eq!(names(&a.preview(1)), BTreeSet::from(["美食"]));
    a.db.write(move |tx| {
        let food = tags::get_or_create(tx, Ns::Content, "美食", 1)?;
        tags::add_manual(tx, BOOK, food, 1)
    })
    .unwrap();
    let done = a.preview(1);
    assert_eq!(done.remaining, 0);
    assert!(done.counts.is_empty());
    assert_eq!(done.formal.len(), 2);
    let second = a.preview(2);
    let row = second
        .candidates
        .iter()
        .find(|v| v.target_id == Some(travel.0))
        .unwrap();
    assert_eq!(row.raw_tags.len(), 2);
    assert_eq!(second.remaining, 4);
    a.db.write(move |tx| {
        tx.execute(
            "INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(2,?1,'plugin',1)",
            [travel],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        names(&a.preview(2)),
        BTreeSet::from(["露营", "美食", "登山"])
    );
    a.db.write(move |tx| {
        assert!(tags::remove(tx, WorkId(2), travel, 2)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        names(&a.preview(2)),
        BTreeSet::from(["露营", "美食", "登山"])
    );
    assert_eq!(foreign, b.preview(1));
    assert_eq!(a.preview(1).remaining, 0);
    assert!(inspect(
        &b.reader(),
        &a.context,
        BOOK,
        Some(&a.rules),
        &a.dict,
        |_| panic!("异库不应读文件")
    )
    .is_err());
    a.block(Action::Clear);
    assert_eq!(names(&a.preview(1)), BTreeSet::from(["摄影"]));
}

#[test]
fn personal_mapping_beats_translation_without_crossing_categories_or_guessing_unknowns() {
    let mut shelf = Shelf::new();
    shelf.book(
        1,
        "artist:same,character:same,other:same,same,陌生原词,artist:chosen,artist:novel",
    );
    shelf.dict = Dictionary::parse(
        r#"{"version":6,"data":[{"namespace":"artist","data":{"chosen":{"name":"外部翻译"}}}]}"#
            .as_bytes(),
    )
    .unwrap();
    shelf
        .db
        .write(|tx| {
            for ns in [Ns::Author, Ns::Character, Ns::Content] {
                tags::get_or_create(tx, ns, "same", 1)?;
            }
            tags::get_or_create(tx, Ns::Author, "chosen", 1)?;
            Ok(())
        })
        .unwrap();
    mapping::save(
        &shelf.db,
        &shelf.context.library_uid,
        vec![Rule {
            raw_tag: "artist:chosen".into(),
            action: Action::Map,
            namespace: Some(Ns::Author),
            name: Some("个人指定".into()),
        }],
    )
    .unwrap();
    let v = shelf.preview(1);
    let find = |raw: &str| {
        v.candidates
            .iter()
            .find(|row| row.raw_tags.iter().any(|s| s == raw))
            .unwrap()
    };
    assert_eq!(find("artist:chosen").name, "个人指定");
    assert_eq!(find("artist:novel").name, "novel");
    for raw in ["same", "陌生原词"] {
        let term = find(raw);
        assert_eq!(term.state, State::Clarify);
        assert_eq!(term.target_id, None);
        assert_eq!(
            term.actions,
            [
                CandidateAction::Clarify,
                CandidateAction::Ignore,
                CandidateAction::Block
            ]
        );
        assert!(!term.key.is_empty());
    }
    let mut ids = BTreeSet::new();
    for (raw, ns) in [
        ("artist:same", "author"),
        ("other:same", "content"),
        ("character:same", "character"),
    ] {
        let term = find(raw);
        assert_eq!(term.namespace, ns);
        assert!(ids.insert(term.target_id.unwrap()));
    }
    assert_eq!(v.remaining, 7);
    let db = shelf.reader();
    let evidence: i64 = db
        .query_row("SELECT count(*) FROM local_evidence", [], |r| r.get(0))
        .unwrap();
    assert_eq!(evidence, 0);
}

#[test]
fn overlapping_pending_keeps_original_id_while_blocked_pending_cannot_resurface() {
    let shelf = Shelf::new();
    let path = shelf.book(1, "other:旅行,other:摄影,other:露营");
    shelf.db.write(|tx|{
        tx.execute_batch("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at) VALUES
        (13,1,'content','旅行','旅行',1,'filename','pending',1,1),
        (14,1,'content','摄影','摄影',1,'local','pending',1,1),
        (15,1,'content','登山','登山',1,'title','pending',1,1),
        (16,1,'content','露营','露营',1,'local','rejected',1,1);")?;
        Ok(())
    }).unwrap();
    shelf.block(Action::Block);
    let v = shelf.preview(1);
    assert_eq!(v.remaining, 1);
    assert_eq!(v.candidates[0].pending_ids, [13]);
    assert_eq!(v.excluded_pending_ids, [13, 14]);
    let pending: i64 = shelf
        .reader()
        .query_row(
            "SELECT count(*) FROM tag_suggestions WHERE state='pending'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pending, 3);
    fs::write(path, xml("other:露营")).unwrap();
    assert_eq!(shelf.preview(1).excluded_pending_ids, [14]);
}

#[test]
fn previous_translation_veto_survives_dictionary_and_case_change() {
    let mut shelf = Shelf::new();
    shelf.book(1, "artist:hanami");
    shelf.dict = Dictionary::parse(
        r#"{"version":6,"data":[{"namespace":"artist","data":{"hanami":{"name":"新译名"}}}]}"#
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(names(&shelf.preview(1)), BTreeSet::from(["新译名"]));
    shelf.db.write(|tx|{
        tx.execute_batch("INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,counts)
            SELECT 1,uid,1,'{}','scan','completed',0,'{}' FROM local_options;
            INSERT INTO local_items(batch,work,state) VALUES(1,1,'done');
            INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
            VALUES(1,1,1,'old',1,'xml','artist:HANAMI','author','旧译名');")?;
        let id=tags::get_or_create(tx,Ns::Author,"旧译名",1)?;
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES(1,?1,'plugin',1)",[id])?;
        tx.execute("INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp) VALUES(1,1,'author','旧译名','auto',?1,1)",[id])?;
        assert!(tags::remove(tx,BOOK,id,2)?);
        Ok(())
    }).unwrap();
    let vetoed = shelf.preview(1);
    assert!(vetoed.formal.is_empty());
    assert_eq!(vetoed.remaining, 0);
}

#[test]
fn over_limit_characters_are_never_eligible_even_in_auto_mode() {
    let mut shelf = Shelf::new();
    shelf.rules.character = Mode::Auto;
    let terms = (0..12)
        .map(|n| format!("character:item{n}"))
        .collect::<Vec<_>>()
        .join(",");
    shelf.book(1, &terms);
    let view = shelf.preview(1);
    assert_eq!(view.counts["character"], 12);
    assert_eq!(
        view.candidates
            .iter()
            .filter(|v| v.state == State::Eligible)
            .count(),
        10
    );
    assert_eq!(
        view.candidates
            .iter()
            .filter(|v| v.single_only && v.state == State::Manual)
            .count(),
        2
    );
}

#[test]
fn missing_work_and_stale_generation_do_not_access_mounts() {
    let mut shelf = Shelf::new();
    shelf.book(1, "artist:甲");
    let reader = shelf.reader();
    for work in [WorkId(999), BOOK] {
        assert!(inspect(
            &reader,
            &shelf.context,
            work,
            Some(&shelf.rules),
            &shelf.dict,
            |_| panic!("失效上下文不应读文件")
        )
        .is_err());
        shelf.context.generation += 1;
    }
}

#[test]
fn changing_the_sidecar_cannot_release_a_blocked_personal_mapping_back_to_pending() {
    let shelf = Shelf::new();
    let path = shelf.book(1, "蓝天");
    shelf.db.write(|tx|{
        tx.execute("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
        VALUES(17,1,'content','天空','天空',1,'title','pending',1,1)",[])?;
        Ok(())
    }).unwrap();
    for action in [Action::Map, Action::Block] {
        let map = action == Action::Map;
        mapping::save(
            &shelf.db,
            &shelf.context.library_uid,
            vec![Rule {
                raw_tag: "蓝天".into(),
                action,
                namespace: map.then_some(Ns::Content),
                name: map.then(|| "天空".into()),
            }],
        )
        .unwrap();
    }
    let hidden = shelf.preview(1);
    assert_eq!(hidden.remaining, 0);
    assert_eq!(hidden.excluded_pending_ids, [17]);
    fs::write(path, xml("artist:甲")).unwrap();
    assert_eq!(shelf.preview(1).excluded_pending_ids, [17]);
}

fn conflicting_editions(shelf: &Shelf, shared: &str) -> Snapshot {
    shelf.book(1, shared);
    let path = shelf.add(1, 2, "另版.cbz", "cbz");
    let sidecar = xml(&format!("{shared},other:camp"));
    fs::write(
        path,
        scan_support::archive(
            &[
                (b"001.jpg", b"page"),
                (b"ComicInfo.xml", sidecar.as_bytes()),
            ],
            false,
        ),
    )
    .unwrap();
    let v = shelf
        .check(&shelf.reader(), BOOK, Some(&shelf.rules), &[11, 22])
        .0;
    assert_eq!(v.editions.len(), 2);
    for edition in &v.editions {
        assert_eq!(edition.status, "conflict");
        assert_eq!(edition.source, "comic_info");
    }
    for item in &v.candidates {
        assert_eq!(item.state, State::Clarify);
        assert_eq!(
            item.actions,
            [
                CandidateAction::Clarify,
                CandidateAction::Ignore,
                CandidateAction::Block
            ]
        );
    }
    v
}

fn assert_conflict_target(pending: bool) {
    let shelf = Shelf::new();
    let words = ["other:journey", "other:travel"];
    let rules = words
        .iter()
        .map(|raw| Rule {
            raw_tag: raw.to_string(),
            action: Action::Map,
            namespace: Some(Ns::Content),
            name: Some("旅行".into()),
        })
        .collect();
    mapping::save(&shelf.db, &shelf.context.library_uid, rules).unwrap();
    let ids = if pending {
        shelf.db.write(|tx|{
            tx.execute(
                "INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
                 VALUES(21,1,'content','旅行','旅行',1,'filename','pending',1,1)",[])?;
            Ok(())
        }).unwrap();
        vec![21]
    } else {
        vec![]
    };
    let v = conflicting_editions(&shelf, &words.join(","));
    assert_eq!(v.excluded_pending_ids, ids);
    assert_eq!(
        v.candidates
            .iter()
            .flat_map(|c| &c.pending_ids)
            .copied()
            .collect::<Vec<_>>(),
        ids
    );
    assert_eq!(v.remaining, 2);
    assert_eq!(v.counts["content"], 2);
    let target = v.candidates.iter().find(|row| row.name == "旅行").unwrap();
    assert_eq!(target.target_id, None);
    assert_eq!(target.raw_tags, words);
    assert_eq!(target.edition_ids, [1, 2]);
    assert_eq!(target.pending_ids, ids);
    let camp = v
        .candidates
        .iter()
        .find(|row| row.raw_tags == ["other:camp"])
        .unwrap();
    assert_eq!(camp.edition_ids, [2]);
}

#[test]
fn conflicting_versions_share_one_uncreated_target() {
    assert_conflict_target(false);
}

#[test]
fn conflicting_versions_share_one_pending_id() {
    assert_conflict_target(true);
}

#[test]
fn conflicting_versions_keep_unknown_sources_and_ambiguous_terms_distinct() {
    let shelf = Shelf::new();
    shelf
        .db
        .write(|tx| {
            for ns in [Ns::Content, Ns::Character] {
                tags::get_or_create(tx, ns, "same", 1)?;
            }
            Ok(())
        })
        .unwrap();
    let shared = ["same", "unknown:same", "unclassified:same"];
    let v = conflicting_editions(&shelf, &shared.join(","));
    assert_eq!(v.remaining, 4);
    for raw in shared {
        let item = v
            .candidates
            .iter()
            .find(|row| row.raw_tags == [raw])
            .unwrap();
        assert_eq!(item.target_id, None);
        assert_eq!(item.edition_ids, [1, 2]);
    }
}
