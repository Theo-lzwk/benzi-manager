//! S011 §7。真实合成目录、独立数据库和后台写线程，所有业务检查使用公开入口。
use benzi_core::{
    db::{
        repo::{
            tag_aliases,
            tags::{self, TagNamespace as Ns},
            TagId, WorkId,
        },
        LibraryDb,
    },
    error::{DbError, ErrorCode},
    local_import,
    local_metadata::{Mode as Import, Rules},
    online::Dictionary,
    reading_tags::{
        self as reading,
        policy::{Command, Mode, Threshold},
        Access, Action, Answer, Applied, Change, Identity, Operation, Outcome, Role, Snapshot,
        Submission,
    },
};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Instant, SystemTime},
};
use tempfile::TempDir;

struct Shelf {
    db: LibraryDb,
    dir: TempDir,
    mount: PathBuf,
    owner: Access,
    guest: Access,
    phone: Access,
    uid: String,
}

fn session(uid: &str, role: Role) -> Identity {
    Identity {
        library_uid: uid.to_owned(),
        generation: 1,
        selection: if role == Role::Admin { 4 } else { 1 },
        scope: if role == Role::Admin {
            "phone".into()
        } else {
            "desk".into()
        },
        role,
    }
}

const THRESHOLD: Threshold = Threshold {
    works: 2,
    cooldown_ms: 100,
};
fn access(uid: &str, role: Role) -> Access {
    let actor = session(uid, role);
    Access::bind(move || Ok(actor.clone()), THRESHOLD)
        .unwrap()
        .with_clock(|| 100)
}

fn save(path: PathBuf, words: &str) {
    fs::write(
        path,
        format!("<ComicInfo><Tags>{words}</Tags><PageCount>1</PageCount></ComicInfo>"),
    )
    .unwrap();
}

fn request(view: &Snapshot, op: &str, action: Operation) -> Submission {
    Submission {
        operation_id: op.into(),
        revision: view.revision.clone(),
        action,
    }
}

fn select(view: &Snapshot, op: &str, action: Action, names: &[&str]) -> Submission {
    let ids = names
        .iter()
        .map(|name| {
            view.candidates
                .iter()
                .find(|c| c.name == *name)
                .unwrap_or_else(|| panic!("没有 {name}"))
                .id
                .clone()
        })
        .collect();
    request(view, op, Operation::Select { action, ids })
}

impl Shelf {
    fn new(words: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = LibraryDb::open(dir.path().join("db")).unwrap();
        let count = words.len() as i64;
        let uid=db.write(move|tx|{
            tx.execute_batch("INSERT INTO meta VALUES('data_generation','1');
            INSERT INTO volumes(id,serial,last_seen_at) VALUES(1,11,0);
            INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES(1,1,'合成','合成',0);")?;
            for id in 1..=count{
                tx.execute("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(?1,?1,?1,0,0)",[id])?;
                tx.execute("INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
                 VALUES(?1,1,?1,'合成','folder',0,1,1,0,0,1)",[id])?;
            }
            tag_aliases::upsert(tx,None,"旅游",Some((Ns::Content,"旅行")),1)?;
            Ok(tx.query_row("SELECT uid FROM local_options",[],|r|r.get::<_,String>(0))?)
        }).unwrap();
        let shelf = Self {
            mount: dir.path().to_owned(),
            db,
            dir,
            owner: access(&uid, Role::Desktop),
            guest: access(&uid, Role::Reader),
            phone: access(&uid, Role::Admin),
            uid,
        };
        for (n, words) in words.iter().enumerate() {
            let path = shelf.path(n as i64 + 1);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path.with_file_name("001.jpg"), b"synthetic").unwrap();
            save(path, words);
        }
        shelf.rules(Import::Auto, false);
        shelf
    }
    fn path(&self, id: i64) -> PathBuf {
        self.dir
            .path()
            .join("合成")
            .join(id.to_string())
            .join("ComicInfo.xml")
    }
    fn tree(&self) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.dir.path().join("合成")).unwrap() {
            for file in fs::read_dir(entry.unwrap().path()).unwrap() {
                let path = file.unwrap().path();
                out.push((
                    path.clone(),
                    fs::metadata(&path).unwrap().modified().unwrap(),
                    fs::read(path).unwrap(),
                ));
            }
        }
        out.sort();
        out
    }
    fn rules(&self, content: Import, archives: bool) {
        local_import::save(
            &self.db,
            &self.uid,
            true,
            false,
            Rules {
                content,
                archives,
                ..Rules::default()
            },
            true,
        )
        .unwrap();
    }
    fn settings(&self) -> reading::Settings {
        self.db
            .read(|c| reading::management(c, &self.owner))
            .unwrap()
    }
    fn configure(&self, id: &str, command: Command) {
        let revision = self.settings().revision;
        for role in [&self.phone, &self.guest] {
            assert!(
                matches!(reading::configure(&self.db,role,Change{operation_id:id.into(),revision:revision.clone(),command:command.clone()}),Err(e) if e.code()==ErrorCode::PermissionDenied)
            );
        }
        reading::configure(
            &self.db,
            &self.owner,
            Change {
                operation_id: id.into(),
                revision,
                command,
            },
        )
        .unwrap();
    }
    fn mode(&self, id: &str, mode: Mode) {
        self.configure(
            id,
            Command::Configure {
                mode,
                authorized: if mode == Mode::Manual {
                    vec![]
                } else {
                    vec!["content".into()]
                },
            },
        );
    }
    fn read(&self, actor: &Access, id: i64) -> Snapshot {
        self.db
            .read(|c| {
                reading::read(c, actor, WorkId(id), &Dictionary::default(), |_| {
                    Some(self.mount.clone())
                })
            })
            .unwrap()
    }
    fn view(&self, id: i64) -> Snapshot {
        self.read(&self.owner, id)
    }
    fn run(&self, actor: &Access, id: i64, req: Submission) -> Result<Outcome, DbError> {
        let mount = self.mount.clone();
        reading::submit(
            &self.db,
            actor,
            WorkId(id),
            req,
            Arc::default(),
            move |_| Some(mount.clone()),
        )
    }
    fn send(&self, id: i64, req: Submission) -> Outcome {
        assert_eq!(
            self.run(&self.guest, id, req.clone()).unwrap_err().code(),
            ErrorCode::PermissionDenied
        );
        let result = self.run(&self.owner, id, req).unwrap();
        assert_eq!(result.snapshot, self.view(id));
        assert_eq!(
            result.snapshot.counts.values().sum::<usize>(),
            result.snapshot.remaining
        );
        result
    }
    fn act(&self, id: i64, op: &str, action: Action, names: &[&str]) -> Outcome {
        self.send(id, select(&self.view(id), op, action, names))
    }
    fn remove(&self, id: i64, tag: i64) {
        self.db
            .write(move |tx| {
                assert!(tags::remove(tx, WorkId(id), TagId(tag), 123)?);
                Ok(())
            })
            .unwrap();
    }
    fn scalar(&self, sql: &str) -> i64 {
        self.db
            .read(|c| Ok(c.query_row(sql, [], |r| r.get(0))?))
            .unwrap()
    }
}

const FOUR: &str = "other:旅行,other:摄影,other:露营,other:美食";
#[test]
fn two_libraries_learning_reopen_auto_aliases_and_denials() {
    let mut a = Shelf::new(&[
        FOUR,
        "other:旅行,other:旅游,other:摄影,other:露营,other:美食,other:登山",
        FOUR,
    ]);
    let b = Shelf::new(&[FOUR]);
    let before = (a.tree(), b.tree());
    let start = Instant::now();
    assert_eq!(a.view(1).remaining, 4);
    let first = start.elapsed();
    let again = Instant::now();
    assert_eq!(a.view(1).remaining, 4);
    eprintln!("三作单目录，初读 {:?}，复读 {:?}", first, again.elapsed());
    a.mode("on", Mode::Learning);
    let first = a.act(1, "trip", Action::AddAndFavorite, &["旅行"]);
    assert_eq!(first.snapshot.remaining, 3);
    let trip = first.snapshot.formal[0].id;
    assert_eq!(
        a.act(1, "block", Action::Block, &["摄影"])
            .snapshot
            .remaining,
        2
    );
    assert_eq!(
        a.act(1, "ignore", Action::Ignore, &["露营"])
            .snapshot
            .remaining,
        1
    );
    assert_eq!(a.scalar("SELECT count(*) FROM tags"), 1);
    let last = a.act(1, "food", Action::Add, &["美食"]);
    assert_eq!(last.snapshot.remaining, 0);
    assert!(last.prompts.is_empty());
    drop(a.db);
    a.db = LibraryDb::open(a.dir.path().join("db")).unwrap();
    assert_eq!(a.view(1), last.snapshot);
    let two = a.view(2);
    assert_eq!((two.remaining, two.automatic.len()), (4, 1));
    let auto = request(&two, "auto2", Operation::Automatic);
    let result = a.send(2, auto.clone());
    assert_eq!(result.snapshot.remaining, 3);
    assert_eq!(result.snapshot.formal.len(), 1);
    assert_eq!(result.snapshot.formal[0].source, "rule");
    assert_eq!(
        a.scalar("SELECT count(*) FROM reading_choices WHERE active=1"),
        2
    );
    let selected = a.act(2, "batch", Action::Add, &["露营", "美食", "登山"]);
    assert_eq!(selected.snapshot.remaining, 0);
    assert_eq!(selected.prompts.len(), 1);
    let food = selected.prompts[0];
    a.send(
        2,
        request(
            &selected.snapshot,
            "later",
            Operation::Respond {
                original: "batch".into(),
                tag: food,
                answer: Answer::Later,
            },
        ),
    );
    let settings = a.settings().state;
    assert_eq!(
        settings
            .targets
            .iter()
            .find(|t| t.tag == food)
            .unwrap()
            .next_prompt,
        200
    );
    assert_eq!(settings.blocks.len(), 1);
    a.configure(
        "allow",
        Command::Unblock {
            id: settings.blocks[0].id,
        },
    );
    assert_eq!(a.view(2).remaining, 1);
    a.remove(2, trip);
    save(a.path(2), "other:旅游,other:摄影");
    assert_eq!(a.view(2).remaining, 1);
    assert!(a.view(2).automatic.is_empty());
    assert_eq!(a.send(2, auto).applied, Applied::Replay);
    assert_eq!(a.view(2).formal.len(), 3);
    save(
        a.path(2),
        "other:旅行,other:旅游,other:摄影,other:露营,other:美食,other:登山",
    );
    let three = a.send(3, request(&a.view(3), "auto3", Operation::Automatic));
    assert_eq!(three.snapshot.formal[0].id, trip);
    assert!(a.act(3, "food3", Action::Add, &["美食"]).prompts.is_empty());
    assert_eq!(b.view(1).remaining, 4);
    assert!(b.settings().state.targets.is_empty());
    assert!(b.settings().state.policy.authorized.is_empty());
    b.act(1, "trip", Action::AddAndFavorite, &["摄影"]);
    assert_eq!(b.view(1).formal[0].name, "摄影");
    assert_eq!(a.view(1).remaining, 1);
    a.configure(
        "unset",
        Command::Favorite {
            tag: trip,
            value: false,
        },
    );
    assert_eq!(a.view(3).formal.len(), 2);
    assert_eq!(a.view(1).formal.len(), 2);
    assert_eq!(before.1, b.tree());
    assert_eq!(
        before.0.iter().map(|x| &x.2).collect::<Vec<_>>(),
        a.tree().iter().map(|x| &x.2).collect::<Vec<_>>()
    );
}

#[test]
fn concurrency_replay_expired_revision_and_revoke_during_transaction() {
    let a = Shelf::new(&[FOUR]);
    let before = a.tree();
    let guest = a.read(&a.guest, 1);
    assert!(guest.automatic.is_empty() && guest.candidates.iter().all(|c| c.actions.is_empty()));
    assert!(a.db.read(|c| reading::management(c, &a.guest)).is_err());
    let desktop = select(&a.view(1), "desk", Action::Add, &["旅行"]);
    let phone = select(&a.read(&a.phone, 1), "phone", Action::Add, &["旅行"]);
    assert!(a.run(&a.phone, 1, desktop.clone()).is_err());
    let (first, second) = std::thread::scope(|threads| {
        let first = threads.spawn(|| a.run(&a.owner, 1, desktop.clone()).unwrap());
        let second = threads.spawn(|| a.run(&a.phone, 1, phone.clone()).unwrap());
        (first.join().unwrap(), second.join().unwrap())
    });
    assert!(matches!(
        (first.applied, second.applied),
        (Applied::AlreadyAdded, Applied::Committed) | (Applied::Committed, Applied::AlreadyAdded)
    ));
    assert_eq!(first.snapshot.formal, second.snapshot.formal);
    assert_eq!(a.send(1, desktop.clone()).applied, Applied::Replay);
    assert_eq!(a.scalar("SELECT count(*) FROM reading_choices"), 1);
    assert!(a
        .run(
            &a.owner,
            1,
            select(&a.view(1), "desk", Action::Block, &["美食"])
        )
        .is_err());
    let stale = select(&a.view(1), "stale", Action::Add, &["露营"]);
    a.remove(1, first.snapshot.formal[0].id);
    assert!(a.run(&a.owner, 1, stale).is_err());
    assert!(a.send(1, desktop).snapshot.formal.is_empty());
    assert_eq!(a.scalar("SELECT count(*) FROM reading_choices"), 0);
    assert_eq!(a.view(1).remaining, 3);

    // 守卫绑定、权限检查、取文件、事务开始、提交前。最后一次才撤权，必须回滚已经写入的整批记录。
    let n = std::sync::atomic::AtomicUsize::new(0);
    let actor = session(&a.uid, Role::Desktop);
    let revoked = Access::bind(
        move || {
            let mut actor = actor.clone();
            if n.fetch_add(1, Ordering::SeqCst) >= 4 {
                actor.role = Role::Reader
            }
            Ok(actor)
        },
        THRESHOLD,
    )
    .unwrap();
    let command = select(&a.view(1), "retry", Action::Add, &["露营", "摄影"]);
    assert!(a.run(&revoked, 1, command.clone()).is_err());
    assert_eq!(a.scalar("SELECT count(*) FROM work_tags"), 0);
    assert_eq!(
        a.scalar("SELECT count(*) FROM reading_receipts WHERE operation='retry'"),
        0
    );
    assert_eq!(a.send(1, command).snapshot.formal.len(), 2);
    assert_eq!(before, a.tree());
}

#[test]
fn rejects_stale_sidecar_invalid_batches_and_rolls_back_real_sql_failure() {
    let a = Shelf::new(&[FOUR]);
    let first = select(
        &a.view(1),
        "batch",
        Action::AddAndFavorite,
        &["旅行", "美食"],
    );
    save(a.path(1), "other:旅行,other:摄影,other:露营,other:海景");
    let changed = a.tree();
    assert!(a.run(&a.owner, 1, first).is_err());
    assert_eq!(a.tree(), changed);
    save(a.path(1), FOUR);
    let before = a.tree();
    let view = a.view(1);
    let cmd = select(&view, "batch", Action::AddAndFavorite, &["旅行", "美食"]);
    assert!(a
        .run(
            &a.owner,
            1,
            select(&view, "dup", Action::Add, &["旅行", "旅行"])
        )
        .is_err());
    a.db.write(|tx|{
      tx.execute_batch("CREATE TEMP TRIGGER fail_second AFTER INSERT ON work_tags WHEN (SELECT count(*) FROM work_tags)>1 BEGIN SELECT RAISE(ABORT,'second'); END;")?;
      Ok(())
    }).unwrap();
    assert!(matches!(
        a.run(&a.owner, 1, cmd.clone()),
        Err(DbError::Sqlite(_))
    ));
    assert_eq!(a.view(1), view);
    assert_eq!(a.scalar("SELECT count(*) FROM tags"), 0);
    assert_eq!(a.scalar("SELECT count(*) FROM reading_receipts"), 0);
    a.db.write(|tx| {
        tx.execute_batch("DROP TRIGGER fail_second")?;
        Ok(())
    })
    .unwrap();
    let saved = a.send(1, cmd);
    assert_eq!(saved.snapshot.remaining, 2);
    assert_eq!(
        a.settings()
            .state
            .targets
            .iter()
            .filter(|t| t.favorite)
            .count(),
        2
    );
    assert_eq!(a.tree(), before);
}

#[test]
fn manual_curated_pending_skip_and_options_expansion_never_inherit_grants() {
    let a = Shelf::new(&["other:旅行", "other:旅行", "other:旅行"]);
    let before = a.tree();
    a.act(1, "trip", Action::AddAndFavorite, &["旅行"]);
    assert!(a.view(2).automatic.is_empty());
    assert!(a
        .run(
            &a.owner,
            2,
            request(&a.view(2), "auto", Operation::Automatic)
        )
        .is_err());
    a.mode("yes", Mode::Learning);
    let old = request(&a.view(2), "auto", Operation::Automatic);
    a.mode("manual", Mode::Manual);
    assert!(a.view(2).automatic.is_empty());
    assert!(a.run(&a.owner, 2, old).is_err());
    a.mode("curated", Mode::Curated);
    assert_eq!(a.view(2).automatic.len(), 1);
    a.rules(Import::Auto, true);
    assert!(a.settings().state.policy.authorized.is_empty());
    assert!(a.view(2).automatic.is_empty());
    a.rules(Import::Skip, true);
    assert_eq!(a.view(2).remaining, 0);
    a.rules(Import::Pending, true);
    assert_eq!(a.view(2).remaining, 1);
    assert!(a.view(2).automatic.is_empty());
    let bad = Change {
        operation_id: "bad".into(),
        revision: a.settings().revision,
        command: Command::Configure {
            mode: Mode::Learning,
            authorized: vec!["content".into()],
        },
    };
    assert!(reading::configure(&a.db, &a.owner, bad).is_err());
    assert_eq!(
        a.act(2, "manual2", Action::Add, &["旅行"])
            .snapshot
            .formal
            .len(),
        1
    );
    a.rules(Import::Auto, true);
    a.mode("curated2", Mode::Curated);
    let three = a.send(3, request(&a.view(3), "third", Operation::Automatic));
    assert_eq!(three.snapshot.formal.len(), 1);
    assert!(three.prompts.is_empty());
    assert_eq!(before, a.tree());
}

#[test]
fn prompt_requires_issued_selection_success_and_current_identity() {
    for answer in [Answer::Never, Answer::Favorite] {
        let a = Shelf::new(&["other:美食", "other:美食", "other:美食"]);
        let before = a.tree();
        let one = a.act(1, "one", Action::Add, &["美食"]);
        assert!(one.prompts.is_empty());
        let command = select(&a.view(2), "two", Action::Add, &["美食"]);
        let two = a.send(2, command.clone());
        let tag = two.prompts[0];
        assert!(a.send(2, command).prompts.is_empty());
        let respond = |origin: &str| {
            request(
                &two.snapshot,
                "answer",
                Operation::Respond {
                    original: origin.into(),
                    tag,
                    answer: answer.clone(),
                },
            )
        };
        assert!(a.run(&a.owner, 2, respond("one")).is_err());
        let other = request(
            &a.read(&a.phone, 2),
            "other",
            Operation::Respond {
                original: "two".into(),
                tag,
                answer: answer.clone(),
            },
        );
        assert!(a.run(&a.phone, 2, other).is_err());
        assert!(reading::configure(
            &a.db,
            &a.owner,
            Change {
                operation_id: "skip".into(),
                revision: a.settings().revision,
                command: Command::Never { tag }
            }
        )
        .is_err());
        a.send(2, respond("two"));
        assert_eq!(a.send(2, respond("two")).applied, Applied::Replay);
        assert!(a.act(3, "third", Action::Add, &["美食"]).prompts.is_empty());
        let state = &a.settings().state.targets[0];
        assert_eq!(state.works, 3);
        assert_eq!(state.silenced, matches!(answer, Answer::Never));
        assert_eq!(state.favorite, matches!(answer, Answer::Favorite));
        a.remove(2, tag);
        assert_eq!(a.settings().state.targets[0].works, 2);
        assert_eq!(before, a.tree());
    }
}

#[test]
fn pending_and_uncertain_do_not_allow_implicit_add_or_duplicate_suggestion() {
    let a = Shelf::new(&["other:旅行", "other:旅行,unfamiliar", "other:旅行"]);
    let before = a.tree();
    a.mode("learn", Mode::Learning);
    a.act(1, "trip", Action::AddAndFavorite, &["旅行"]);
    a.db.write(|tx|{
        tx.execute_batch("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
         VALUES(77,2,'content','旅行','旅行',1,'local','pending',0,0);
         INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,counts)
          SELECT 1,uid,1,'{}','scan','completed',0,'{}' FROM local_options;
         INSERT INTO local_items(batch,work,state) VALUES(1,2,'done');
         INSERT INTO local_changes(batch,work,ns,norm,kind,target,stamp)
          VALUES(1,2,'content','旅行','pending',77,0);")?;
        Ok(())
    }).unwrap();
    let view = a.view(2);
    assert_eq!(view.remaining, 2);
    assert_eq!(view.excluded_pending_ids, [77]);
    assert_eq!(view.visible_pending.len(), 1);
    assert_eq!(view.visible_pending[0].id, 77);
    assert!(view.automatic.is_empty());
    assert!(a
        .run(
            &a.owner,
            2,
            select(&view, "uncertain", Action::Add, &["unfamiliar"])
        )
        .is_err());
    let new = a.act(2, "accept", Action::Add, &["旅行"]);
    assert_eq!(new.snapshot.remaining, 1);
    assert!(new.snapshot.visible_pending.is_empty());
    assert_eq!(view.visible_pending[0].name, "旅行");
    let undo = local_import::undo(&a.db, &a.uid, 1, true).unwrap();
    assert_eq!((undo.protected, undo.removable), (1, 0));
    assert_eq!(a.view(2).formal, new.snapshot.formal);
    assert_eq!(a.scalar("SELECT count(*) FROM tag_suggestions"), 0);
    assert_eq!(
        a.scalar("SELECT count(*) FROM reading_choices WHERE active=1"),
        2
    );
    assert_eq!(
        a.act(2, "unknown", Action::Ignore, &["unfamiliar"])
            .snapshot
            .remaining,
        0
    );
    assert_eq!(a.scalar("SELECT count(*) FROM tags"), 1);
    assert_eq!(before, a.tree());
}

#[cfg(windows)]
#[test]
fn rescan_and_import_cannot_reintroduce_removed_alias_or_block() {
    use benzi_core::{
        db::repo::RootId,
        scan::{run_scan, ScanMode, ScanRequest},
    };
    let a = Shelf::new(&["other:旅行,other:摄影"]);
    let tag = a
        .act(1, "trip", Action::AddAndFavorite, &["旅行"])
        .snapshot
        .formal[0]
        .id;
    a.act(1, "camera", Action::Block, &["摄影"]);
    a.remove(1, tag);
    save(a.path(1), "other:旅游,other:摄影");
    let before = a.tree();
    let root = a.dir.path().join("合成");
    let serial = benzi_platform::volume_of(&root).unwrap().serial;
    let (mount, relative) = benzi_platform::split_volume_path(&root).unwrap();
    a.db.write(move |tx| {
        tx.execute("UPDATE volumes SET serial=? WHERE id=1", [serial])?;
        tx.execute("UPDATE roots SET rel_path=? WHERE id=1", [relative])?;
        Ok(())
    })
    .unwrap();
    run_scan(
        &a.db,
        &ScanRequest {
            root_id: RootId(1),
            root_path: root,
            mode: ScanMode::Full,
            threads: 1,
            subtree: None,
            expected_serial: Some(serial),
        },
        &AtomicBool::new(false),
        &|_| {},
    )
    .unwrap();
    let view =
        a.db.read(|c| {
            reading::read(c, &a.owner, WorkId(1), &Dictionary::default(), |_| {
                Some(mount.clone())
            })
        })
        .unwrap();
    assert_eq!(view.editions[0].status, "ok");
    assert_eq!(view.remaining, 0);
    assert!(view.formal.is_empty());
    let sample = local_import::preview(&a.db, &a.uid, None, &Dictionary::default()).unwrap();
    assert_eq!(sample.counts.blocked, 2);
    assert_eq!(before, a.tree());
}

#[test]
fn switch_management_replay_reuse_and_disabled_input() {
    let a = Shelf::new(&[FOUR]);
    let before = a.tree();
    let revision = a.settings().revision;
    let operation = |mode| Change {
        operation_id: "change".into(),
        revision: revision.clone(),
        command: Command::Configure {
            mode,
            authorized: vec![],
        },
    };
    assert!(
        !reading::configure(&a.db, &a.owner, operation(Mode::Manual))
            .unwrap()
            .replay
    );
    assert!(
        reading::configure(&a.db, &a.owner, operation(Mode::Manual))
            .unwrap()
            .replay
    );
    assert!(reading::configure(&a.db, &a.owner, operation(Mode::Learning)).is_err());
    let mut outdated = operation(Mode::Learning);
    outdated.operation_id = "next".into();
    assert!(reading::configure(&a.db, &a.owner, outdated).is_err());
    let selected = Arc::new(AtomicBool::new(true));
    let state = selected.clone();
    let mut old = session(&a.uid, Role::Desktop);
    old.selection += 1;
    let current = session(&a.uid, Role::Desktop);
    let guard = Access::bind(
        move || {
            Ok(if state.load(Ordering::SeqCst) {
                current.clone()
            } else {
                old.clone()
            })
        },
        THRESHOLD,
    )
    .unwrap();
    let mount = a.dir.path().to_owned();
    let caller = std::thread::current().id();
    let op = select(&a.view(1), "switch", Action::Add, &["旅行"]);
    assert!(
        reading::submit(&a.db, &guard, WorkId(1), op, Arc::default(), move |_| {
            assert_eq!(std::thread::current().id(), caller, "文件复核不占用写线程");
            selected.store(false, Ordering::SeqCst);
            Some(mount.clone())
        })
        .is_err()
    );
    assert_eq!(a.scalar("SELECT count(*) FROM work_tags"), 0);
    local_import::save(&a.db, &a.uid, false, false, Rules::default(), false).unwrap();
    a.db.write(|tx| {
        tx.execute_batch("INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
         VALUES(78,1,'content','旅行','旅行',1,'title','pending',0,0);")?;
        Ok(())
    }).unwrap();
    let disabled =
        a.db.read(|c| {
            reading::read(c, &a.owner, WorkId(1), &Dictionary::default(), |_| {
                panic!("禁用后不读取")
            })
        })
        .unwrap();
    assert_eq!(disabled.remaining, 0);
    assert_eq!(disabled.visible_pending.len(), 1);
    assert_eq!(disabled.visible_pending[0].id, 78);
    assert_eq!(before, a.tree());
}

#[cfg(windows)]
mod pending_remap {
    use super::*;
    use benzi_core::{
        db::repo::{suggestions as old, VolumeId},
        jobs::{
            Job, JobContext, JobError, JobHandler, JobOutcome, Scheduler, SchedulerConfig,
            VolumeState,
        },
        local_metadata::mapping,
    };
    use std::time::Duration;
    struct Handler(Arc<LibraryDb>);
    impl JobHandler for Handler {
        fn kind(&self) -> &'static str {
            "local_import"
        }
        fn run(&self, j: &Job, ctx: &JobContext) -> Result<JobOutcome, JobError> {
            local_import::run(&self.0, j, ctx, Arc::default(), |_| {})
        }
    }
    impl VolumeState for Handler {
        fn is_online(&self, _: VolumeId) -> bool {
            true
        }
        fn generation(&self, _: VolumeId) -> u64 {
            1
        }
        fn io_limit(&self, _: VolumeId) -> usize {
            1
        }
    }
    fn map(s: &Shelf, raw: &str, name: &str) {
        mapping::save(
            &s.db,
            &s.uid,
            vec![mapping::Rule {
                raw_tag: raw.into(),
                action: mapping::Action::Map,
                namespace: Some(Ns::Content),
                name: Some(name.into()),
            }],
        )
        .unwrap();
    }
    fn imported() -> Shelf {
        let mut s = Shelf::new(&["other:demo", "", "artist:demo"]);
        s.rules(Import::Pending, false);
        map(&s, "other:demo", "旧译");
        map(&s, "artist:demo", "旧译");
        let root = s.dir.path().join("合成");
        let (mount, relative) = benzi_platform::split_volume_path(&root).unwrap();
        let serial = benzi_platform::volume_of(&root).unwrap().serial;
        s.mount = mount;
        let db = Arc::new(s.db);
        db.write(move |tx| {
            tx.execute("UPDATE volumes SET serial=? WHERE id=1", [serial])?;
            tx.execute("UPDATE roots SET rel_path=? WHERE id=1", [relative])?;
            Ok(())
        })
        .unwrap();
        let dict = Dictionary::default();
        let sample = local_import::preview(&db, &s.uid, None, &dict).unwrap();
        assert_eq!(sample.counts.pending, 2);
        let id = local_import::start(&db, &s.uid, None, &sample.token, false, &dict).unwrap();
        let handler = Arc::new(Handler(db.clone()));
        let jobs = Scheduler::start(
            db.clone(),
            vec![handler.clone()],
            handler,
            SchedulerConfig::default(),
            Box::new(|_| {}),
        )
        .unwrap();
        jobs.wake();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let status = local_import::status(&db).unwrap();
            let batch = status.batches.iter().find(|b| b.id == id).unwrap();
            if batch.state == "completed" {
                assert_eq!(batch.counts.pending, 2);
                break;
            }
            assert!(
                matches!(batch.state.as_str(), "queued" | "running") && Instant::now() < deadline,
                "{batch:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        jobs.shutdown(Duration::from_secs(3)).unwrap();
        drop(db);
        s.db = LibraryDb::open(s.dir.path().join("db")).unwrap();
        assert_eq!(s.scalar("SELECT count(*) FROM local_evidence WHERE active=1 AND raw_norm='demo' AND norm='旧译'"),2);
        save(s.path(2), "other:demo");
        map(&s, "other:demo", "新译");
        s
    }
    fn pending(s: &Shelf, work: i64) -> Vec<i64> {
        s.db.read(|c| {
            Ok(old::for_work(c, WorkId(work))?
                .into_iter()
                .map(|v| v.id)
                .collect())
        })
        .unwrap()
    }
    fn filter() -> old::Filter {
        old::Filter {
            namespace: Some(Ns::Content),
            high_only: false,
        }
    }
    #[test]
    fn work_only_decisions_do_not_spread_after_a_mapping_change() {
        for action in [Action::Ignore, Action::Add] {
            let a = imported();
            let before = a.tree();
            let id = pending(&a, 1)[0];
            let other = pending(&a, 3);
            let result = a.act(1, "one", action, &["旧译"]);
            if action == Action::Add {
                let tag = result.snapshot.formal[0].id;
                a.remove(1, tag);
            }
            assert!(pending(&a, 1).is_empty());
            assert_eq!(a.view(1).remaining, 0);
            assert_eq!(pending(&a, 3), other);
            assert_eq!(a.view(2).candidates[0].name, "新译");
            assert_eq!(a.db.read(old::summary).unwrap().total, 1);
            assert_eq!(
                a.db.write(move |tx| old::accept(tx, &[id], 3))
                    .unwrap()
                    .count,
                0
            );
            assert!(a.view(1).formal.is_empty());
            assert_eq!(
                a.db.write(|tx| old::accept_where(tx, filter(), 4))
                    .unwrap()
                    .works,
                [WorkId(3)]
            );
            assert_eq!(a.view(1).remaining, 0);
            assert_eq!(before, a.tree());
        }
    }

    #[test]
    fn reading_block_covers_old_local_ids_counts_and_both_acceptance_paths() {
        let a = imported();
        let b = imported();
        let before = (a.tree(), b.tree());
        let id = pending(&a, 1)[0];
        let other = pending(&a, 3);
        assert_eq!(other.len(), 1);
        assert_eq!(pending(&b, 1), [id]);
        a.act(2, "block", Action::Block, &["新译"]);
        assert_eq!(a.view(1).remaining, 0);
        assert_eq!(pending(&b, 1), [id]);
        assert_eq!(b.db.read(old::summary).unwrap().total, 2);
        assert_eq!(
            b.db.write(move |tx| old::accept(tx, &[id], 3))
                .unwrap()
                .works,
            [WorkId(1)]
        );
        assert_eq!(pending(&a, 3), other);
        // 旧页面保留的失效编号也不能把屏蔽项永久改成本作拒绝。
        assert_eq!(a.db.write(move |tx| old::reject(tx, &[id], 1)).unwrap(), 0);
        let visible = pending(&a, 1);
        let summary = a.db.read(old::summary).unwrap();
        let total = a.db.read(old::total).unwrap();
        let page = a.db.read(|c| old::list(c, filter(), None, 10)).unwrap();
        // 同一初态分别走两个写入口，保存点隔离第一次验证。
        let (explicit, batch) =
            a.db.write(move |tx| {
                tx.execute_batch("SAVEPOINT probe")?;
                let explicit = old::accept(tx, &[id], 1)?;
                tx.execute_batch("ROLLBACK TO probe; RELEASE probe")?;
                let batch = old::accept_where(tx, filter(), 2)?;
                Ok((explicit.count, batch.works))
            })
            .unwrap();
        assert_eq!(
            (
                visible,
                summary.total,
                summary.works,
                total,
                page.works.len(),
                explicit,
                batch
            ),
            (vec![], 1, 1, 1, 1, 0, vec![WorkId(3)])
        );
        assert!(a.view(1).formal.is_empty());
        assert_eq!(
            a.scalar("SELECT count(*) FROM tag_suggestions WHERE work_id=1 AND state='pending'"),
            1
        );
        // 另有无关的旧来源跳过时，仍须执行相同的阅读保护。
        a.db.write(|tx| benzi_core::online::set(tx, "cosplayer", "unrelated", "skip", None, 4))
            .unwrap();
        assert!(pending(&a, 1).is_empty());
        assert_eq!(a.db.read(old::summary).unwrap().total, 0);
        let block = a.settings().state.blocks[0].id;
        a.configure("unblock", Command::Unblock { id: block });
        assert_eq!(pending(&a, 1), [id]);
        assert_eq!(a.db.read(old::summary).unwrap().total, 1);
        assert!(a.view(1).formal.is_empty());
        assert_eq!(
            a.db.write(move |tx| old::accept(tx, &[id], 3))
                .unwrap()
                .works,
            [WorkId(1)]
        );
        assert_eq!(a.view(1).formal[0].name, "旧译");
        assert_eq!(before, (a.tree(), b.tree()));
    }
}
