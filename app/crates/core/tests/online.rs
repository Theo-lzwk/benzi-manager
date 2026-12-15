use benzi_core::{
    db::{
        repo::{
            tag_aliases,
            tags::{self, TagNamespace as Ns},
        },
        LibraryDb,
    },
    online::*,
};
const DATA: &[u8] = include_bytes!("online.json");
#[test]
fn dictionary_validation() {
    let d = Dictionary::parse(DATA).unwrap();
    assert_eq!(d.zh("artist", "synthetic green"), Some("合成绿"));
    assert_eq!(d.zh(" artist ", " synthetic green "), Some("合成绿"));
    assert_eq!(d.zh("rows", "synthetic row"), None);
    assert_eq!(d.search("合成行").count(), 0);
    assert_eq!(d.zh("female", "lolicon"), Some("合成项"));
    assert_eq!(d.zh("artist", "synthetic blue"), Some("合成蓝"));
    assert_eq!(d.search("合成蓝").count(), 1);
    assert_eq!(d.search("loli").count(), 1);
    let json = std::str::from_utf8(DATA).unwrap();
    for bad in [
        "{".to_owned(),
        json.replace("6", "99"),
        json.replace("\"name\"", "\"absent\""),
        json.replace("namespace", "absent"),
        json.replace("data", "absent"),
    ] {
        assert!(Dictionary::parse(bad.as_bytes()).is_err());
    }
}
#[test]
fn namespaces_and_content_variants() {
    for (ns, to) in [
        ("parody", Ns::Ip),
        ("character", Ns::Character),
        ("artist", Ns::Author),
        ("group", Ns::Circle),
        ("language", Ns::Language),
        ("female", Ns::Content),
        ("male", Ns::Content),
        ("mixed", Ns::Content),
        ("other", Ns::Content),
    ] {
        assert_eq!(namespace(ns, "synthetic"), Some(to));
    }
    for (ns, to) in [
        ("cosplayer", Ns::Author),
        ("location", Ns::Content),
        ("temp", Ns::Content),
        ("reclass", Ns::Attribute),
    ] {
        assert_eq!(namespace(ns, "anything"), Some(to));
    }
    assert_eq!(namespace("unknown", "anything"), None);
    assert_eq!(namespace("rows", "synthetic row"), None);
    assert_eq!(namespace("female", "lolicon"), Some(Ns::Content));
    assert_eq!(namespace("artist", ""), None);
    assert_eq!(namespace("artist", " \t　"), None);
    assert_eq!(namespace(" language ", " translated "), Some(Ns::Attribute));
    for raw in ["speechless", "text cleaned", "translated", "rewrite"] {
        assert_eq!(namespace("language", raw), Some(Ns::Attribute))
    }
    assert_eq!(namespace("parody", "original"), Some(Ns::Attribute));
    // 服装、青梅竹马等不是未成年标签，照常导入。
    for raw in [
        "schoolgirl uniform",
        "schoolboy uniform",
        "gothic lolita",
        "babydoll",
        "childhood friend",
    ] {
        assert!(namespace("female", raw).is_some(), "{raw}");
    }
    for raw in [
        "lolicon",
        "Shotacon",
        "toddlercon",
        "LOLI",
        "shota-con",
        "under age",
    ] {
        assert_eq!(namespace("other", raw), Some(Ns::Content))
    }
}
#[test]
fn trimmed_keys_and_rejection_messages() {
    use benzi_core::error::DbError;
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(move |tx| {
        let dict = Dictionary::parse(DATA)?;
        record(tx, " artist ", " synthetic green ", true)?;
        set(tx, " artist ", " synthetic green ", "favorite", None, 1)?;
        let c = Classifier::load(tx, &dict)?;
        let entry = &c.entries[&("artist".into(), "synthetic green".into())];
        assert_eq!(entry.encounters, 1);
        assert_eq!(entry.pref.as_deref(), Some("favorite"));
        assert_eq!(
            c.classify(" artist ", " synthetic green ").target,
            Target::New {
                namespace: Ns::Author,
                name: "合成绿".into(),
                alias: "synthetic green".into(),
            }
        );
        assert_eq!(
            c.classify("rows", "sample").target,
            Target::Skip("不支持该标签")
        );
        assert_eq!(
            c.classify("female", "lolicon").target,
            Target::New {
                namespace: Ns::Content,
                name: "合成项".into(),
                alias: "lolicon".into()
            }
        );
        assert!(matches!(
            set(tx, "rows", "sample", "add", None, 1),
            Err(DbError::InvalidArgument("不支持该标签"))
        ));
        set(tx, "female", "lolicon", "add", None, 1)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn normalized_manual_alias_reuse() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(move |tx| {
        let dict = Dictionary::default();
        let target = Some((Ns::Circle, "合成社团"));
        let alias = tag_aliases::upsert(tx, None, "Synthetic Mint", target, 1)?;
        for raw in [" synthetic mint ", "SYNTHETIC MINT", "synthetic mint"] {
            set(tx, " artist ", raw, "map", target, 2)?;
        }
        let aliases = tag_aliases::list(tx)?;
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].id, alias.id);
        let id = tags::get_or_create(tx, Ns::Circle, "合成社团", 2)?;
        let classify = || -> Result<_, benzi_core::error::DbError> {
            Ok(Classifier::load(tx, &dict)?
                .classify(" artist ", " SYNTHETIC MINT ")
                .target)
        };
        assert_eq!(classify()?, Target::Existing(id));
        tag_aliases::upsert(tx, Some(alias.id), "renamed mint", target, 3)?;
        assert!(matches!(classify()?, Target::New { .. }));
        Ok(())
    })
    .unwrap();
}

#[test]
fn classification_priority_settings_and_prefs() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(check_priority).unwrap();
}

fn check_priority(tx: &rusqlite::Transaction<'_>) -> Result<(), benzi_core::error::DbError> {
    let d = Dictionary::parse(DATA)?;
    let mut s = settings(tx)?;
    assert!(!s.enabled);
    assert_eq!(s.content_limit, 10);
    assert_eq!(s.new_tag_name, "zh");
    let empty = Dictionary::default();
    assert!(
        matches!(Classifier::load(tx,&empty)?.classify("artist","synthetic blue").target,Target::New{name,..} if name=="synthetic blue")
    );
    assert!(
        matches!(Classifier::load(tx,&d)?.classify("parody","original").target,Target::New{namespace:Ns::Attribute,name,..} if name=="原创")
    );
    record(tx, "female", "lolicon", true)?;
    let c = Classifier::load(tx, &d)?;
    assert_eq!(
        c.entries[&("female".into(), "lolicon".into())].encounters,
        1
    );
    assert!(matches!(
        c.classify("female", "lolicon").target,
        Target::New {
            namespace: Ns::Content,
            ..
        }
    ));
    assert_eq!(
        c.classify("artist", "synthetic blue").target,
        Target::New {
            namespace: Ns::Author,
            name: "合成蓝".into(),
            alias: "synthetic blue".into()
        }
    );
    assert!(matches!(c.classify("female","elf").target,Target::New{name,..} if name=="精灵"));
    assert!(
        matches!(c.classify("parody","明日方舟").target,Target::New{name,..} if name=="Arknights")
    );
    s.new_tag_name = "raw".into();
    s.enabled = true;
    s.content_limit = 0;
    save_settings(tx, &s, 1)?;
    assert_eq!(settings(tx)?.content_limit, 0);
    assert!(
        matches!(Classifier::load(tx,&d)?.classify("artist","unlisted").target,Target::New{name,..} if name=="unlisted")
    );
    let direct = tags::get_or_create(tx, Ns::Circle, "Blue", 1)?;
    assert_eq!(
        Classifier::load(tx, &d)?
            .classify("group", "ＢＬＵＥ")
            .target,
        Target::Existing(direct)
    );
    let a = tags::get_or_create(tx, Ns::Author, "作者甲", 1)?;
    tag_aliases::upsert(tx, None, "合成蓝", Some((Ns::Author, "作者甲")), 1)?;
    let b = tags::get_or_create(tx, Ns::Content, "合成译名", 1)?;
    let c = Classifier::load(tx, &d)?;
    assert_eq!(
        c.classify("artist", "synthetic blue").target,
        Target::Existing(a)
    );
    assert_eq!(c.classify("female", "elf").target, Target::Existing(b));
    set(
        tx,
        "artist",
        "synthetic blue",
        "map",
        Some((Ns::Author, "作者乙")),
        2,
    )?;
    let id = tags::get_or_create(tx, Ns::Author, "作者乙", 2)?;
    record(tx, "artist", "synthetic blue", true)?;
    set(tx, "artist", "synthetic blue", "favorite", None, 3)?;
    let c = Classifier::load(tx, &d)?;
    let entry = &c.entries[&("artist".into(), "synthetic blue".into())];
    assert_eq!(entry.encounters, 1);
    assert_eq!(entry.pref.as_deref(), Some("favorite"));
    assert_eq!(
        c.classify("artist", "synthetic blue").target,
        Target::Existing(id)
    );
    set(tx, "artist", "synthetic blue", "skip", None, 4)?;
    assert!(matches!(
        Classifier::load(tx, &d)?
            .classify("artist", "synthetic blue")
            .target,
        Target::Skip(_)
    ));
    set(tx, "artist", "synthetic blue", "clear", None, 5)?;
    assert_eq!(
        Classifier::load(tx, &d)?
            .classify("artist", "synthetic blue")
            .target,
        Target::Existing(id)
    );
    Ok(())
}

#[test]
fn gallery_links_are_strict() {
    for host in ["e-hentai.org", "exhentai.org"] {
        assert_eq!(
            Gallery::parse(&format!("https://{host}/g/4000000001/abcde00001/"))
                .unwrap()
                .gid,
            4000000001
        );
    }
    for url in [
        "https://e-hentai.org.example/g/4000000001/abcde00001/",
        "http://e-hentai.org/g/4000000001/abcde00001/",
        "https://exhentai.org/g/0/abcde00001/",
        "https://exhentai.org/g/4000000001/abcde00001/?bad",
        "https://e-hentai.org/g/4000000001/invalid/",
    ] {
        assert!(Gallery::parse(url).is_none())
    }
}

#[test]
fn normalized_duplicates_do_not_consume_content_limit() {
    use benzi_core::db::repo::{suggestions, WorkId};
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(move |tx| {
        tx.execute(
            "INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'合成','合成',0,0)",
            [],
        )?;
        let mut opts = settings(tx)?;
        opts.enabled = true;
        opts.content_limit = 5;
        save_settings(tx, &opts, 1)?;
        let gallery = Gallery::parse("https://exhentai.org/g/4000000001/abcde00001/").unwrap();
        // NFKC 将间隔浊点分解为空格和组合浊点。去重必须在截取前完成。
        let raw = [
            "\u{309b}synthetic",
            "\u{3099}synthetic",
            "synthetic two",
            "synthetic three",
            "synthetic four",
            "synthetic five",
        ]
        .map(String::from);
        import(tx, WorkId(1), &gallery, &raw, &Dictionary::default(), 1)?;
        let items = suggestions::for_work(tx, WorkId(1))?;
        assert_eq!(items.len(), 5);
        assert!(items.iter().any(|item| item.name == "synthetic five"));
        Ok(())
    })
    .unwrap();
}

#[test]
fn ranked_gallery_import_and_acceptance() {
    use benzi_core::db::repo::{settings as general, suggestions, WorkId};
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx|{
        let dict=Dictionary::parse(DATA)?;
        let g=Gallery::parse("https://exhentai.org/g/4000000001/abcde00001/").unwrap();
        tx.execute_batch("WITH RECURSIVE ids(id) AS (SELECT 1 UNION ALL SELECT id+1 FROM ids WHERE id<8)
        INSERT INTO works(id,title,title_norm,created_at,updated_at) SELECT id,'合成','合成',0,0 FROM ids")?;
        let mut opts=settings(tx)?;
        opts.enabled=true;
        save_settings(tx,&opts,1)?;
        let bare = [" synthetic amber ", " temp : synthetic amber ", "temp: ", "  ", "rows:unsupported"].map(String::from);
        import(tx,WorkId(8),&g,&bare,&dict,1)?;
        let amber = suggestions::for_work(tx, WorkId(8))?;
        assert_eq!(amber.len(), 1);
        assert_eq!(amber[0].namespace, Ns::Content);
        assert_eq!(amber[0].name, "synthetic amber");
        let classifier = Classifier::load(tx,&dict)?;
        assert_eq!(classifier.entries.len(), 1);
        assert_eq!(classifier.entries[&("temp".into(),"synthetic amber".into())].encounters, 2);
        assert_eq!(tx.query_row("SELECT count(*) FROM online_tags",[],|r|r.get::<_,i64>(0))?,1);
        for (name,count) in [("rare",1),("often",2)]{
            let id=tags::get_or_create(tx,Ns::Content,name,1)?;
            for n in 1..=count{tags::add_manual(tx,WorkId(n),id,1)?}
        }
        set(tx,"other","ignored","skip",None,1)?;
        set(tx,"other","star","favorite",None,1)?;
        let mut raw:Vec<_>=(0..12).map(|i|format!("other:custom{i}")).collect();
        raw.extend((0..12).map(|i|format!("character:person{i}")));
        raw.extend(["artist:synthetic blue","language:japanese","other:ignored","female:lolicon","other:elf","other:rare","other:often","other:star"].map(String::from));
        for (id,limit,expected) in [(3,5,5),(4,10,10),(5,0,17)]{
            let work=WorkId(id);
            opts.content_limit=limit;
            save_settings(tx,&opts,1)?;
            assert!(remembered(tx,work)?.is_none());
            import(tx,work,&g,&raw,&dict,2)?;
            assert_eq!(remembered(tx,work)?,Some(g.clone()));
            let items=suggestions::for_work(tx,work)?;
            assert_eq!(items.len(),expected+12);
            assert!(items.iter().all(|i|i.origin.as_str()=="online"&&i.confidence==if i.namespace==Ns::Content{0.7}else{0.9}));
            let mut contents:Vec<_>=items.iter().filter(|i|i.namespace==Ns::Content).collect();
            contents.sort_by_key(|i|i.id);
            assert_eq!(contents[..5].iter().map(|i|i.name.as_str()).collect::<Vec<_>>(),["star","often","rare","精灵","custom0"]);
            assert!(!items.iter().any(|i|matches!(i.name.as_str(),"ignored"|"person10")));
            assert_eq!(items.iter().any(|i|i.name=="合成项"),limit==0);
        }
        assert_eq!(tx.query_row("SELECT encounters FROM online_tags WHERE raw='custom11'",[],|r|r.get::<_,i64>(0))?,3);
        assert_eq!(tx.query_row("SELECT encounters FROM online_tags WHERE raw='lolicon'",[],|r|r.get::<_,i64>(0))?,3);
        // 取消内置排除后，用户仍可不导入同一个标签。
        set(tx," female "," lolicon ","skip",None,3)?;
        import(tx,WorkId(7),&g,&["female:lolicon".into()],&dict,3)?;
        assert!(suggestions::for_work(tx,WorkId(7))?.is_empty());
        assert_eq!(tx.query_row("SELECT encounters FROM online_tags WHERE raw='lolicon'",[],|r|r.get::<_,i64>(0))?,4);
        let mut prefs=general::get(tx)?;
        prefs.suggest_auto_accept=vec![Ns::Author];
        general::set(tx,&prefs,3)?;
        let work=WorkId(6);
        let pair=["artist:synthetic blue".into(),"other:star".into()];
        assert_eq!(import(tx,work,&g,&pair,&dict,3)?.count,1);
        let pending=suggestions::for_work(tx,work)?;
        assert_eq!(pending.len(),1);
        assert_eq!(tag_aliases::list(tx)?[0].pattern,"synthetic blue");
        suggestions::reject(tx,&[pending[0].id],4)?;
        assert_eq!(import(tx,work,&g,&pair,&dict,4)?.count,0);
        assert!(suggestions::for_work(tx,work)?.is_empty());
        Ok(())
    }).unwrap();
    benzi_core::suggestions::generate(&db, &[WorkId(3)], || false, |_| {}).unwrap();
    db.read(|c| {
        assert_eq!(suggestions::for_work(c, WorkId(3))?.len(), 17);
        Ok(())
    })
    .unwrap();
}

#[test]
fn legacy_whitespace_keys_preserve_skip_and_encounters() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    let dict = Dictionary::default();
    db.write(move |tx| {
        tx.execute(
            "INSERT INTO online_tags(namespace,raw,encounters) VALUES('female',' legacy ',7)",
            [],
        )?;
        tx.execute(
            "INSERT INTO online_tag_prefs(namespace,raw,pref) VALUES('female',' legacy ','skip')",
            [],
        )?;
        record(tx, "female", "legacy", true)?;
        let classifier = Classifier::load(tx, &dict)?;
        let entry = &classifier.entries[&("female".into(), "legacy".into())];
        assert_eq!(entry.encounters, 8);
        assert_eq!(entry.pref.as_deref(), Some("skip"));
        assert!(matches!(
            classifier.classify("female", "legacy").target,
            Target::Skip("不导入")
        ));
        set(tx, "female", "legacy", "clear", None, 1)?;
        let cleared = Classifier::load(tx, &dict)?;
        assert_eq!(
            cleared.entries[&("female".into(), "legacy".into())].pref,
            None
        );
        Ok(())
    })
    .unwrap();
}
