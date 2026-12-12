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
    assert_eq!(d.zh("artist", "synthetic blue"), Some("合成蓝"));
    assert_eq!(d.search("合成蓝").count(), 1);
    assert_eq!(d.search("loli").count(), 0);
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
fn namespaces_and_exclusions() {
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
    for ns in ["cosplayer", "location", "reclass", "temp", "unknown"] {
        assert_eq!(namespace(ns, "anything"), None)
    }
    for raw in ["speechless", "text cleaned"] {
        assert_eq!(namespace("language", raw), Some(Ns::Attribute))
    }
    for raw in ["translated", "rewrite"] {
        assert_eq!(namespace("language", raw), None)
    }
    assert_eq!(namespace("parody", "original"), None);
    for raw in [
        "lolicon",
        "Shotacon",
        "toddlercon",
        "LOLI",
        "shota-con",
        "under age",
    ] {
        assert_eq!(namespace("other", raw), None)
    }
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
    record(tx, "female", "lolicon", true)?;
    let c = Classifier::load(tx, &d)?;
    assert!(c.entries.is_empty());
    assert!(matches!(
        c.classify("female", "lolicon").target,
        Target::Skip(_)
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
