//! v1 合成输入及期望。不读取用户配置、机上库或网络。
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
    local_metadata::{inspect_with_mount, preview, Inspection, Mode, Preview, Rules},
    online::{self, Dictionary},
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tempfile::TempDir;

const XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<ComicInfo xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <Title>PrivateTitle</Title><Writer>ignored</Writer>
  <Web>https://example.invalid/secret</Web>
  <Tags>artist:作者甲, artist:作者甲, group:合成 &amp; 工房, language:chinese, unknown:未知, 一般</Tags>
  <PageCount>1</PageCount><Pages><Page Image="0" /></Pages>
</ComicInfo>"#;
const HATH:&str="Title: Title\r\nUpload Time: Date\r\nUploaded By: Name\r\nDownloaded: Date\r\nTags: artist:one, language:chinese\r\n\r\nTags: artist:ignored";
const JSON: &str = r#"{"gmetadata":[{"gid":45,"token":"secret","tags":["language:chinese","artist:one"],"filecount":"1"}]}"#;
const WORK: WorkId = WorkId(1);

struct Fixture {
    db: LibraryDb,
    tmp: TempDir,
    root: PathBuf,
    rules: Rules,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("测试源");
        fs::create_dir(&root).unwrap();
        let db = LibraryDb::open(tmp.path().join("db")).unwrap();
        db.write(|tx| {
            tx.execute_batch("INSERT INTO volumes(id,serial,last_seen_at) VALUES (1,2,0);
              INSERT INTO roots(id,volume_id,rel_path,display_name,added_at) VALUES (1,1,'测试源','测试',0);
              INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES(1,'测试','测试',0,0);")?;
            Ok(())
        }).unwrap();
        let rules = Rules {
            archives: true,
            author: Mode::Auto,
            language: Mode::Skip,
            ..Rules::default()
        };
        Self {
            db,
            tmp,
            root,
            rules,
        }
    }

    fn add(&self, path: &'static str, format: &'static str) -> PathBuf {
        self.db.write(move|tx|{
            tx.execute("INSERT INTO editions(work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,
                      page_count,added_at,updated_at,seen_scan_id) VALUES (1,1,?,'合成',?,0,1,1,0,0,1)",[path,format])?;
            Ok(())
        }).unwrap();
        let target = self.root.join(path);
        if format == "folder" {
            fs::create_dir(&target).unwrap();
            fs::write(target.join("001.jpg"), b"page").unwrap();
        }
        target
    }

    fn inspect(&self) -> Inspection {
        self.db
            .read(|conn| {
                inspect_with_mount(conn, WORK, &self.rules, |serial| {
                    (serial == 2).then(|| self.tmp.path().to_owned())
                })
            })
            .unwrap()
    }

    fn preview(&self) -> Preview {
        let files = self.inspect();
        self.db
            .read(|conn| {
                let before = conn.total_changes();
                let result = preview(conn, &files, &self.rules, &Dictionary::default())?;
                assert_eq!(before, conn.total_changes());
                Ok(result)
            })
            .unwrap()
    }
}

fn snapshot(path: &Path) -> Vec<(PathBuf, SystemTime, Vec<u8>)> {
    let mut files = Vec::new();
    for entry in path.read_dir().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let bytes = if path.is_dir() {
            files.extend(snapshot(&path));
            Vec::new()
        } else {
            fs::read(&path).unwrap()
        };
        // NTFS 目录枚举可能返回创建时缓存的时间，直接查询条目获取当前修改时间。
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        files.push((path, modified, bytes));
    }
    files.sort();
    files
}

#[test]
fn comic_info_supported_fields_only_rules_and_revision() {
    let mut f = Fixture::new();
    let path = f.add("合成　作品", "folder").join("ComicInfo.xml");
    fs::write(&path, XML).unwrap();
    let before = snapshot(&f.root);
    let result = f.preview();
    assert_eq!(result.editions[0].status, "ok");
    let json = serde_json::to_string(&result).unwrap();
    for secret in [
        "secret",
        "PrivateTitle",
        "ignored",
        "测试源",
        "example.invalid",
    ] {
        assert!(!json.contains(secret));
    }
    assert_eq!(result.tags.len(), 5);
    assert_eq!(
        result.tags.iter().filter(|t| t.action == "skipped").count(),
        3
    );
    assert!(result
        .tags
        .iter()
        .any(|t| t.name == "作者甲" && t.namespace == "author" && t.action == "auto"));
    assert!(result
        .tags
        .iter()
        .any(|t| t.name == "合成 & 工房" && t.action == "pending"));
    assert_eq!(before, snapshot(&f.root));
    assert_eq!(f.preview(), result);
    f.rules.author = Mode::Pending;
    assert!(f.preview().tags.iter().all(|t| t.action != "auto"));
    fs::write(&path, XML.replace('甲', "乙")).unwrap();
    assert_ne!(
        f.inspect().editions[0].revision,
        result.editions[0].revision
    );
}

#[test]
fn zip64_single_root_and_folder_coalesce_same_evidence() {
    let mut f = Fixture::new();
    let book = f.add("目录", "folder");
    fs::write(book.join("GalleryInfo.txt"), HATH).unwrap();
    fs::write(book.join("metadata.json"), JSON).unwrap();
    let archive = f.add("单层.cbz", "cbz");
    fs::write(
        &archive,
        scan_support::archive(
            &[
                ("下一级/1.png".as_bytes(), b"x"),
                ("下一级/galleryinfo.json".as_bytes(), JSON.as_bytes()),
            ],
            true,
        ),
    )
    .unwrap();
    let before = snapshot(&f.root);
    let result = f.preview();
    assert_eq!(result.tags.len(), 2);
    assert!(result
        .editions
        .iter()
        .all(|e| e.status == "ok" && e.gallery_id == Some(45)));
    assert!(result.tags.iter().all(|d| d.edition_ids == [1, 2]));
    assert!(!serde_json::to_string(&result).unwrap().contains("secret"));
    assert_eq!(snapshot(&f.root), before);
    f.rules.archives = false;
    assert_eq!(f.inspect().editions[1].reason, "archives_disabled");
    f.rules.archives = true;
    fs::write(book.join("metadata.json"), JSON.replace("45", "46")).unwrap();
    let conflict = f.preview();
    assert!(conflict.tags.iter().all(|d| d.action == "conflict"));
    assert!(conflict.editions.iter().all(|e| e.status == "conflict"));
}

#[test]
fn stale_assignment_and_ambiguous_page_counts_cannot_be_applied() {
    let f = Fixture::new();
    let book = f.add("作品", "folder");
    let path = book.join("metadata.json");
    fs::write(&path, JSON.replace("\"1\"", "\"2\"")).unwrap();
    assert_eq!(f.preview().editions[0].reason, "page_count");
    fs::write(&path, JSON).unwrap();
    fs::write(book.join("2.png"), b"x").unwrap();
    assert_eq!(f.preview().editions[0].reason, "page_count");
    let old = f.inspect();
    f.db.write(|tx| {
        tx.execute("UPDATE editions SET rel_path='变动'", [])?;
        Ok(())
    })
    .unwrap();
    assert!(f
        .db
        .read(|conn| preview(conn, &old, &f.rules, &Dictionary::default()))
        .is_err());
}

#[test]
fn blocked_alias_veto_existing_and_limits_survive_preview() {
    let f = Fixture::new();
    let book = f.add("作品", "folder");
    let chars = (0..12)
        .map(|n| format!("character:item{n}"))
        .collect::<Vec<_>>()
        .join(", ");
    fs::write(
        book.join("galleryinfo.txt"),
        HATH.replace(
            "artist:one, language:chinese",
            &format!("artist:synth, group:skip, parody:test, {chars}"),
        ),
    )
    .unwrap();
    let data = f.inspect();
    f.db.write(move |tx| {
        let id = tags::get_or_create(tx, Ns::Author, "target", 1)?;
        tags::add(
            tx,
            tags::WorkTag {
                work_id: WORK,
                tag_id: id,
                source: tags::TagSource::Rule,
                confidence: 1.0,
                confirmed: true,
                created_at: 1,
            },
        )?;
        tags::remove(tx, WORK, id, 2)?;
        tag_aliases::upsert(tx, None, "synth", Some((Ns::Author, "target")), 3)?;
        online::set(tx, "group", "skip", "skip", None, 4)?;
        let existing = tags::get_or_create(tx, Ns::Ip, "test", 5)?;
        tags::add_manual(tx, WORK, existing, 5)?;
        let rules = Rules {
            author: Mode::Auto,
            circle: Mode::Auto,
            ..Rules::default()
        };
        let result = preview(tx, &data, &rules, &Dictionary::default())?;
        assert_eq!(
            result.tags.iter().filter(|d| d.action == "blocked").count(),
            2
        );
        assert_eq!(
            result
                .tags
                .iter()
                .filter(|d| d.action == "existing")
                .count(),
            1
        );
        assert_eq!(
            result.tags.iter().filter(|d| d.action == "pending").count(),
            10
        );
        assert_eq!(
            result
                .tags
                .iter()
                .filter(|d| d.reason == "tag_limit")
                .count(),
            2
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn malformed_or_unverified_does_not_interrupt_sibling() {
    let f = Fixture::new();
    let first = f.add("甲", "folder");
    let second = f.add("乙", "folder");
    fs::write(second.join("galleryinfo.txt"), HATH).unwrap();
    fs::write(f.root.join("metadata.json"), JSON).unwrap();
    fs::write(first.join("ignored.json"), JSON).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "no_metadata");
    let file = first.join("ComicInfo.xml");
    for bad in [
        XML.replace("UTF-8", "gbk").replace("utf-8", "gbk"),
        XML.replace(
            "<ComicInfo ",
            "<!DOCTYPE ComicInfo [<!ENTITY x SYSTEM 'file:///not-read'>]><ComicInfo ",
        ),
        XML.replace("</Tags>", "&x;</Tags>"),
        XML.replace("</Tags>", "<Child/></Tags>"),
        XML.replace("</Tags>", "</Tags><Tags>artist:xx</Tags>"),
        XML.replace("<PageCount>1</PageCount>", ""),
        XML.replace("作者甲", &"a".repeat(300)),
        XML.replace("作者甲", &"artist:x,".repeat(513)),
        XML.repeat(2),
    ] {
        fs::write(&file, bad).unwrap();
        let result = f.preview();
        assert_eq!(result.editions[0].status, "failed");
        assert_eq!(result.editions[1].status, "ok");
        assert_eq!(result.tags.len(), 2);
    }
    fs::write(&file, [0xff, 0xfe, 0x33]).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "encoding");
    fs::write(&file, vec![0; (1 << 20) + 1]).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "size_limit");
}

#[test]
fn zip_unsafe_nested_ambiguous_and_corrupt() {
    let f = Fixture::new();
    let path = f.add("测试.zip", "zip");
    for (extra, reason) in [
        ("../outside.png", "unsafe_path"),
        ("nested.cbz", "nested_archive"),
        ("more/2.jpg", "ambiguous_root"),
        ("a/b/c/d/e/f/g/h/i.png", "unsafe_path"),
    ] {
        let zip = scan_support::archive(
            &[
                (b"1.png", b"x"),
                (b"ComicInfo.xml", XML.as_bytes()),
                (extra.as_bytes(), b"y"),
            ],
            false,
        );
        fs::write(&path, zip).unwrap();
        let out = f.preview();
        assert_eq!(out.editions[0].reason, reason);
        assert!(out.tags.is_empty());
    }
    let zip = scan_support::archive(
        &[(b"1.png", b"x"), (b"metadata.json", JSON.as_bytes())],
        false,
    );
    let central = zip.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    let raw = zip.windows(4).rposition(|w| w == b"PK\x03\x04").unwrap();
    for offset in [central + 41, central + 8, raw + 6, raw + 30 + 13] {
        let mut bad = zip.clone();
        bad[offset] = if offset == central + 41 { 0xA0 } else { 1 };
        fs::write(&path, bad).unwrap();
        assert_eq!(f.inspect().editions[0].reason, "invalid_archive");
    }
}

// 复用 store 夹具，仅替换首条旁文件的压缩方法、CRC 和未压缩长度。
fn deflated(text: &[u8], declared: u32) -> Vec<u8> {
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(text).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut zip = scan_support::archive(
        &[(b"ComicInfo.xml", &compressed), (b"page.jpg", b"a")],
        false,
    );
    let central = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for (method, crc, size) in [(8, 14, 22), (central + 10, central + 16, central + 24)] {
        zip[method] = 8;
        zip[crc..crc + 4].copy_from_slice(&crc32fast::hash(text).to_le_bytes());
        zip[size..size + 4].copy_from_slice(&declared.to_le_bytes());
    }
    zip
}

#[test]
fn zip_deflate_checks_ratio_and_actual_bytes() {
    let f = Fixture::new();
    let path = f.add("有限读取.zip", "zip");
    fs::write(&path, deflated(XML.as_bytes(), XML.len() as u32)).unwrap();
    assert_eq!(f.preview().tags.len(), 5);
    let text = vec![b'x'; 100_000];
    fs::write(&path, deflated(&text, text.len() as u32)).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "size_limit");
    fs::write(&path, deflated(&text, 200)).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "invalid_archive");
}

#[test]
fn format_allowlist_and_source_conflicts() {
    let f = Fixture::new();
    let path = f.add("样例", "folder");
    let file = path.join("metadata.json");
    for malformed in [
        JSON.replace("gmetadata", "unknown"),
        JSON.replace("gid", "id"),
        JSON.replace("}]", "},{}]"),
        JSON.replace("artist:one", "artist:https://example.invalid/secret"),
    ] {
        fs::write(&file, malformed).unwrap();
        let result = f.preview();
        assert_eq!(result.editions[0].status, "failed");
        assert!(result.tags.is_empty());
    }
    fs::write(&file, JSON).unwrap();
    fs::write(
        path.join("galleryinfo.txt"),
        HATH.replace("artist:one", "artist:two"),
    )
    .unwrap();
    let result = f.preview();
    assert_eq!(result.editions[0].reason, "source_conflict");
    assert!(result.tags.iter().all(|d| d.action == "conflict"));
    fs::write(path.join("galleryinfo.txt"), HATH).unwrap();
    f.db.write(|tx| {
        online::upsert_work_ref(tx, WORK, "eh", "77", None, 1)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(f.preview().editions[0].reason, "gallery_conflict");
}

#[test]
fn inactive_roots_and_invalid_paths_never_read() {
    let f = Fixture::new();
    f.add("资料", "folder");
    f.db.write(|tx| {
        tx.execute("UPDATE roots SET enabled=0", [])?;
        Ok(())
    })
    .unwrap();
    let inactive =
        f.db.read(|conn| inspect_with_mount(conn, WORK, &f.rules, |_| panic!("disabled")))
            .unwrap();
    assert_eq!(inactive.editions[0].reason, "inactive");
    f.db.write(|tx| {
        tx.execute("UPDATE roots SET enabled=1", [])?;
        tx.execute("UPDATE editions SET rel_path='../outside'", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(f.inspect().editions[0].reason, "unsafe_path");
}

#[test]
fn info_json_accepts_one_gallery_only_with_strict_page_count() {
    let f = Fixture::new();
    let archive = f.add("info.cbz", "cbz");
    let check = |info: &str| {
        fs::write(
            &archive,
            scan_support::archive(
                &[(b"1.jpg", b"page"), (b"info.json", info.as_bytes())],
                false,
            ),
        )
        .unwrap();
        f.preview()
    };
    let direct = r#"{"gid":45,"filecount":1,"tags":["artist:one","language:chinese"]}"#;
    let wrapped = check(JSON);
    assert_eq!(wrapped.editions[0].status, "ok");
    assert_eq!(check(direct).tags, wrapped.tags);
    assert_eq!(check(&direct.replace(":1,", ":\"1\",")).tags, wrapped.tags);
    assert_eq!(
        check(&direct.replace(":1,", ":2,")).editions[0].reason,
        "page_count"
    );
    for bad in [
        direct.replace(":45", ":0"),
        direct.replace(":1,", ":-1,"),
        direct.replace(":1,", ":1.5,"),
        direct.replace(":1,", ":\"01.0\","),
        JSON.replace("{\"gmetadata\"", "{\"gid\":99,\"gmetadata\""),
        JSON.replace("}]", "},{}]"),
        direct.replace("\"artist:one\",", &"\"artist:one\",".repeat(514)),
    ] {
        let result = check(&bad);
        assert!(result.tags.is_empty());
        assert_eq!(result.editions[0].status, "failed");
    }
}

#[test]
fn eze_lite_and_full_require_consistent_namespaces_and_gallery() {
    let f = Fixture::new();
    let path = f.add("示例", "folder").join("info.json");
    let lite = serde_json::json!({"gallery_info":{"source":{"site":"website","gid":42,"token":"secret"},"tags":{"artist":["a","b"],"language":["cn"],"group":[],"misc":["x"]}}});
    fs::write(&path, lite.to_string()).unwrap();
    let first = f.preview();
    assert_eq!(first.editions[0].gallery_id, Some(42));
    assert_eq!(first.tags.iter().filter(|d| d.action == "auto").count(), 2);
    assert!(first
        .tags
        .iter()
        .any(|d| d.raw_tag == "misc:x" && d.action == "skipped"));
    let mut full = lite;
    full["gallery_info"]["source"]["site"] = "exhentai".into();
    full["gallery_info_full"] = serde_json::json!({"gallery":{"gid":42,"token":"secret"},"image_count":1,"tags":{"misc":["x"],"artist":["b","a"],"language":["cn"]}});
    fs::write(&path, full.to_string()).unwrap();
    let second = f.preview();
    assert_eq!(first.tags, second.tags);
    assert!(!serde_json::to_string(&second).unwrap().contains("secret"));
    for (key, new_value) in [
        ("gallery", serde_json::json!({"gid":43})),
        ("image_count", 2.into()),
        ("tags", serde_json::json!({"artist":["other"]})),
    ] {
        let mut bad = full.clone();
        bad["gallery_info_full"][key] = new_value;
        fs::write(&path, bad.to_string()).unwrap();
        let diff = f.preview();
        assert_eq!(diff.editions[0].status, "conflict");
        if key == "image_count" {
            assert_eq!(diff.tags.len(), 4);
            for term in diff.tags {
                assert_eq!(
                    term.action,
                    if term.raw_tag == "misc:x" {
                        "skipped"
                    } else {
                        "conflict"
                    }
                );
            }
        } else {
            // 文件内部的两个数据段相互矛盾，不选取任何一段作证据。
            assert!(diff.tags.is_empty());
        }
    }
}

#[test]
fn ehdl_parses_only_bounded_tag_section() {
    let f = Fixture::new();
    let path = f.add("样例", "folder").join("info.txt");
    let text="Synthetic\n\nhttps://e-hentai.org/g/34/synthetic/\n\nCategory: Test\nUploader: Noname\nPosted: Date\nParent: None\nVisible: Yes\nLanguage: Japanese\nFile Size: 5\nLength: 1 pages\nFavorited: 0\nRating: 0\n\nTags:\n> artist: one, 二\n> group: a | b\n\n> artist: ignored";
    fs::write(&path, text).unwrap();
    let result = f.preview();
    assert_eq!(result.editions[0].gallery_id, Some(34));
    assert_eq!(result.tags.len(), 3);
    assert!(result.tags.iter().any(|d| d.raw_tag == "group:a | b"));
    assert!(result.tags.iter().all(|d| !d.raw_tag.contains("ignored")));
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("synthetic"));
    for bad in [
        text.replace("e-hentai.org", "example.invalid"),
        text.replace("Tags:", "Notes:"),
        text.replace("Length:", "Missing:"),
    ] {
        fs::write(&path, bad).unwrap();
        assert_eq!(f.preview().editions[0].status, "failed");
    }
}

#[test]
fn local_rules_block_normalized_source_and_ignored_fields_before_writes() {
    let mut f = Fixture::new();
    let path = f.add("映射", "folder").join("galleryinfo.txt");
    f.rules.circle = Mode::Auto;
    f.rules.content = Mode::Auto;
    fs::write(
        &path,
        HATH.replace(
            "artist:one, language:chinese",
            "artist:ＳＫＩＰ, group:skip, artist:Ｉｇｎｏｒｅ, other:ignore, artist:ignore me",
        ),
    )
    .unwrap();
    let input = f.inspect();
    assert!(f.preview().tags.iter().all(|d| d.action == "auto"));
    let rules = f.rules.clone();
    let result =
        f.db.write(move |tx| {
            online::set(tx, "artist", "skip", "skip", None, 1)?;
            tag_aliases::upsert(tx, None, "ignore", None, 1)?;
            // 读取后更改规则，再于写事务内根据同份证据复核。
            preview(tx, &input, &rules, &Dictionary::default())
        })
        .unwrap();
    assert_eq!(result, f.preview());
    for (raw, action) in [
        ("artist:ＳＫＩＰ", "blocked"),
        ("group:skip", "auto"),
        ("artist:Ｉｇｎｏｒｅ", "blocked"),
        ("other:ignore", "auto"),
        ("artist:ignore me", "auto"),
    ] {
        let term = result.tags.iter().find(|d| d.raw_tag == raw).unwrap();
        assert_eq!(term.action, action, "{raw}");
    }
    for spelling in ["skip", "SKIP", "ｓＫｉＰ"] {
        fs::write(
            &path,
            HATH.replace("artist:one", &format!("artist:{spelling}")),
        )
        .unwrap();
        assert!(f
            .preview()
            .tags
            .iter()
            .any(|d| d.key == "skip" && d.action == "blocked"));
    }
    f.db.write(|tx| online::set(tx, "artist", "skip", "clear", None, 2))
        .unwrap();
    assert!(f
        .preview()
        .tags
        .iter()
        .any(|d| d.key == "skip" && d.action == "auto"));
}

#[test]
fn local_mapping_uses_only_unique_local_names_and_manual_overrides() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let mut f = Fixture::new();
    f.rules.content = Mode::Auto;
    f.rules.language = Mode::Auto;
    let path = f.add("合成", "folder").join("ComicInfo.xml");
    let terms="ＳＫＹ, other:branch, branch, authorword, two, aliasword, preexisting, 漢化, OriginalWord, mixedCase, uncommon:word, alternate, artist:Chosen, parody:original, 文本处理";
    fs::write(
        &path,
        format!("<ComicInfo><Tags>{terms}</Tags><PageCount>1</PageCount></ComicInfo>"),
    )
    .unwrap();
    let dict=Dictionary::parse(serde_json::json!({"version":6,"data":[
        {"namespace":"other","data":{"sky":{"name":"天空"},"branch":{"name":"分支"},"preexisting":{"name":"新译名"},"aliasword":{"name":"低优先级"},"alternate":{"name":"天空"},"mixedcase":{"name":"甲"},"MixedCase":{"name":"乙"}}},
        {"namespace":"parody","data":{"original":{"name":"非标准"}}},
        {"namespace":"language","data":{"text cleaned":{"name":"文本处理"}}},
        {"namespace":"artist","data":{"branch":{"name":"同名作者"},"authorword":{"name":"合成作者"},"Chosen":{"name":"原译名"}}}
    ]}).to_string().as_bytes()).unwrap();
    f.db.write(|tx| {
        online::set(
            tx,
            "artist",
            "chosen",
            "map",
            Some((Ns::Circle, "指定社团")),
            1,
        )?;
        online::save_settings(
            tx,
            &online::Settings {
                enabled: false,
                new_tag_name: "raw".into(),
                content_limit: 10,
            },
            1,
        )?;
        tag_aliases::upsert(tx, None, "aliasword", Some((Ns::Content, "手工别名")), 1)?;
        for ns in [Ns::Author, Ns::Content] {
            tags::get_or_create(tx, ns, "two", 1)?;
        }
        tags::get_or_create(tx, Ns::Content, "PreExisting", 1)?;
        Ok(())
    })
    .unwrap();
    let input = f.inspect();
    let inspect = || {
        f.db.read(|c| {
            let before = c.total_changes();
            let result = preview(c, &input, &f.rules, &dict)?;
            assert_eq!(before, c.total_changes());
            Ok(result.tags)
        })
        .unwrap()
    };
    let tags = inspect();
    let find = |raw: &str| tags.iter().find(|t| t.raw_tag == raw).unwrap();
    assert_eq!(
        tags.iter()
            .filter(|d| d.name == "天空" && d.action == "auto")
            .count(),
        1
    );
    assert_eq!(
        tags.iter()
            .filter(|d| d.name == "天空" && d.reason == "synonym")
            .count(),
        1
    );
    assert_eq!(find("artist:Chosen").name, "指定社团");
    assert_eq!(find("parody:original").name, "原创");
    assert_eq!(find("文本处理").namespace, "attribute");
    assert_eq!(find("other:branch").name, "分支");
    for raw in ["branch", "two", "mixedCase"] {
        assert_eq!(find(raw).reason, "ambiguous");
        assert_eq!(find(raw).action, "skipped");
    }
    assert_eq!(find("authorword").name, "合成作者");
    assert_eq!(find("authorword").reason, "needs_mapping");
    assert_eq!(find("漢化").name, "中文");
    assert_eq!(find("aliasword").name, "手工别名");
    assert_eq!(find("preexisting").name, "PreExisting");
    assert_eq!(find("OriginalWord").reason, "unknown_namespace");
    assert_eq!(find("uncommon:word").reason, "unknown_namespace");
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    let map = |raw: &str| Rule {
        raw_tag: raw.into(),
        action: Action::Map,
        namespace: Some(Ns::Character),
        name: Some("指定角色".into()),
    };
    let change = |raw: &str, action| Rule {
        raw_tag: raw.into(),
        action,
        namespace: None,
        name: None,
    };
    let rules = vec![
        map("BRANCH"),
        change("other:BRANCH", Action::Block),
        change("two", Action::Block),
    ];
    assert!(mapping::save(&f.db, "foreign", rules.clone()).is_err());
    assert!(mapping::list(&f.db, "foreign").is_err());
    assert!(mapping::save(
        &f.db,
        &uid,
        vec![map("branch"), change("ＢＲＡＮＣＨ", Action::Block)]
    )
    .is_err());
    assert!(mapping::list(&f.db, &uid).unwrap().is_empty());
    let saved = mapping::save(&f.db, &uid, rules).unwrap();
    assert_eq!(saved.len(), 3);
    assert_eq!(mapping::list(&f.db, &uid).unwrap(), saved);
    let applied = inspect();
    assert!(applied
        .iter()
        .any(|t| t.raw_tag == "branch" && t.name == "指定角色" && t.action == "pending"));
    assert_eq!(applied.iter().filter(|t| t.action == "blocked").count(), 2);
    let clear = saved
        .iter()
        .map(|r| change(&r.raw_tag, Action::Clear))
        .collect();
    assert!(mapping::save(&f.db, &uid, clear).unwrap().is_empty());
    assert_eq!(inspect(), tags);
}

#[test]
fn local_mapping_plain_existing_author_and_circle_still_require_explicit_choice() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let mut f = Fixture::new();
    f.rules.circle = Mode::Auto;
    let path = f.add("合成", "folder").join("ComicInfo.xml");
    fs::write(
        &path,
        "<ComicInfo><Tags>authorword, circleword</Tags><PageCount>1</PageCount></ComicInfo>",
    )
    .unwrap();
    f.db.write(|tx| {
        tags::get_or_create(tx, Ns::Author, "authorword", 1)?;
        tags::get_or_create(tx, Ns::Circle, "circleword", 1)?;
        Ok(())
    })
    .unwrap();
    let before = f.preview();
    assert_eq!(before.tags.len(), 2);
    assert!(before
        .tags
        .iter()
        .all(|t| t.action == "skipped" && t.reason == "needs_mapping"));
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    let rule = Rule {
        raw_tag: "authorword".into(),
        action: Action::Map,
        namespace: Some(Ns::Author),
        name: Some("authorword".into()),
    };
    mapping::save(&f.db, &uid, vec![rule]).unwrap();
    f.db.write(|tx| {
        tag_aliases::upsert(tx, None, "circleword", Some((Ns::Circle, "circleword")), 2)?;
        Ok(())
    })
    .unwrap();
    let after = f.preview();
    assert_eq!(after.tags.len(), 2);
    assert!(after.tags.iter().all(|t| t.action == "auto"));
}

#[test]
fn local_mapping_follows_renamed_target_and_honors_veto() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = Fixture::new();
    let path = f.add("合成", "folder").join("ComicInfo.xml");
    fs::write(
        path,
        "<ComicInfo><Tags>plain</Tags><PageCount>1</PageCount></ComicInfo>",
    )
    .unwrap();
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    let rule = Rule {
        raw_tag: "plain".into(),
        action: Action::Map,
        namespace: Some(Ns::Author),
        name: Some("旧名".into()),
    };
    mapping::save(&f.db, &uid, vec![rule]).unwrap();
    let id =
        f.db.write(|tx| {
            let id = tags::get_or_create(tx, Ns::Author, "旧名", 1)?;
            let (tag, _) = tags::rename(tx, id, "改名后")?;
            Ok(tag.id)
        })
        .unwrap();
    let preview = f.preview();
    assert_eq!(preview.tags[0].name, "改名后");
    assert_eq!(preview.tags[0].action, "auto");
    f.db.write(move |tx| {
        tags::add(
            tx,
            tags::WorkTag {
                work_id: WORK,
                tag_id: id,
                source: tags::TagSource::Rule,
                confidence: 1.0,
                confirmed: true,
                created_at: 2,
            },
        )?;
        assert!(tags::remove(tx, WORK, id, 3)?);
        assert!(tags::is_vetoed(tx, WORK, id)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(f.preview().tags[0].reason, "rejected");
}

#[test]
fn local_mapping_source_specific_block_survives_reopen_and_rolls_back_as_a_batch() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = Fixture::new();
    let path = f.add("合成", "folder").join("ComicInfo.xml");
    fs::write(path,"<ComicInfo><Tags>artist:test, group:test, test, other:test</Tags><PageCount>1</PageCount></ComicInfo>").unwrap();
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    let map = Rule {
        raw_tag: "test".into(),
        action: Action::Map,
        namespace: Some(Ns::Language),
        name: Some("语种".into()),
    };
    let block = Rule {
        raw_tag: "artist:TEST".into(),
        action: Action::Block,
        namespace: None,
        name: None,
    };
    f.db.write(|tx|{
        tx.execute_batch("CREATE TRIGGER fail_batch BEFORE INSERT ON online_tag_prefs BEGIN SELECT RAISE(ABORT,'synthetic'); END")?;
        Ok(())
    }).unwrap();
    assert!(mapping::save(&f.db, &uid, vec![map.clone(), block.clone()]).is_err());
    assert!(mapping::list(&f.db, &uid).unwrap().is_empty());
    f.db.write(|tx| {
        tx.execute_batch("DROP TRIGGER fail_batch")?;
        Ok(())
    })
    .unwrap();
    let saved = mapping::save(&f.db, &uid, vec![block, map]).unwrap();
    let result = f.preview();
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "test" && d.name == "语种"));
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "artist:test" && d.action == "blocked"));
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "group:test" && d.action == "pending"));
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "other:test" && d.action == "pending"));
    drop(f.db);
    let reopened = LibraryDb::open(f.tmp.path().join("db")).unwrap();
    assert_eq!(mapping::list(&reopened, &uid).unwrap(), saved);
}

#[test]
fn local_rules_empty_companion_still_checks_pages_id_and_validity() {
    let f = Fixture::new();
    let book = f.add("双来源", "folder");
    let xml = book.join("ComicInfo.xml");
    let json = book.join("info.json");
    let template = "<ComicInfo><PageCount>1</PageCount></ComicInfo>";
    fs::write(&xml, template).unwrap();
    assert_eq!(f.inspect().editions[0].reason, "no_tags");
    fs::write(&json, JSON).unwrap();
    fs::write(&xml, "<ComicInfo><Title>synthetic</Title></ComicInfo>").unwrap();
    assert_eq!(f.preview().tags.len(), 2);
    for empty in ["", "<Tags/>", "<Tags>  </Tags>"] {
        fs::write(
            &xml,
            template.replace("</ComicInfo>", &format!("{empty}</ComicInfo>")),
        )
        .unwrap();
        let diff = f.preview();
        assert_eq!(diff.editions[0].status, "ok");
        assert_eq!(diff.editions[0].source, "eh_json");
        assert_eq!(diff.tags.len(), 2);
        assert!(diff
            .tags
            .iter()
            .any(|d| d.raw_tag == "artist:one" && d.action == "auto"));
    }
    fs::write(&xml, template.replace(">1<", ">2<")).unwrap();
    assert_eq!(f.preview().editions[0].reason, "page_count");
    fs::write(
        &xml,
        template.replace("</ComicInfo>", "<Tags>artist:two</Tags></ComicInfo>"),
    )
    .unwrap();
    assert_eq!(f.preview().editions[0].reason, "source_conflict");
    fs::write(
        &xml,
        template.replace("</ComicInfo>", "<Tags>artist:</Tags></ComicInfo>"),
    )
    .unwrap();
    assert_eq!(f.preview().editions[0].status, "failed");
    fs::write(&xml, template).unwrap();
    let blank = JSON.replace("[\"language:chinese\",\"artist:one\"]", "[]");
    fs::write(book.join("metadata.json"), &blank).unwrap();
    assert_eq!(f.preview().tags.len(), 2);
    fs::write(book.join("metadata.json"), blank.replace("45", "46")).unwrap();
    assert_eq!(f.preview().editions[0].reason, "gallery_conflict");
}

#[test]
fn blocking_keeps_explicit_and_dictionary_names_across_sources_and_restart() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = Fixture::new();
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    let dir = f.add("rules", "folder");
    fs::write(dir.join("ComicInfo.xml"),"<ComicInfo><Tags>artist:blue, group:blue, plain, artist:green</Tags><PageCount>1</PageCount></ComicInfo>").unwrap();
    let rule = |raw: &str, action: Action| Rule {
        raw_tag: raw.into(),
        action,
        namespace: None,
        name: None,
    };
    let map = |raw: &str| Rule {
        namespace: Some(Ns::Author),
        name: Some("自定".into()),
        ..rule(raw, Action::Map)
    };
    let original = mapping::save(&f.db, &uid, vec![map("artist:blue"), map("plain")]).unwrap();
    let changes = |action: Action| {
        ["artist:blue", "plain", "artist:green"]
            .iter()
            .map(|s| rule(s, action.clone()))
            .collect()
    };
    mapping::save(&f.db, &uid, changes(Action::Block)).unwrap();
    assert!(mapping::save(&f.db, &uid, vec![map("artist:blue")]).is_err());
    let dict = Dictionary::parse(
        r#"{"version":6,"data":[{"namespace":"artist","data":{"green":{"name":"合成绿"}}}]}"#
            .as_bytes(),
    )
    .unwrap();
    let input = f.inspect();
    drop(f.db);
    let db = LibraryDb::open(f.tmp.path().join("db")).unwrap();
    let result = db
        .read(|c| {
            assert!(matches!(
                online::Classifier::load(c, &dict)?
                    .classify("artist", "ＢＬＵＥ")
                    .target,
                online::Target::Skip(_)
            ));
            preview(c, &input, &f.rules, &dict)
        })
        .unwrap();
    let diff = |raw: &str| result.tags.iter().find(|d| d.raw_tag == raw).unwrap();
    for raw in ["artist:blue", "plain", "artist:green"] {
        assert_eq!(diff(raw).action, "blocked");
    }
    assert_eq!(diff("plain").name, "自定");
    assert_eq!(diff("artist:blue").name, "自定");
    assert_eq!(diff("artist:green").name, "合成绿");
    assert_ne!(diff("group:blue").action, "blocked");
    assert_eq!(
        mapping::save(&db, &uid, changes(Action::Clear)).unwrap(),
        original
    );
}

#[test]
fn same_name_in_different_namespaces_keeps_independent_old_keys() {
    let f = Fixture::new();
    let folder = f.add("names", "folder");
    fs::write(
        folder.join("ComicInfo.xml"),
        "<ComicInfo><Tags>artist:dawn, other:dawn, dawn</Tags><PageCount>1</PageCount></ComicInfo>",
    )
    .unwrap();
    f.db.write(|tx| {
        let artist = tags::get_or_create(tx, Ns::Author, "dawn", 1)?;
        let content = tags::get_or_create(tx, Ns::Content, "dawn", 1)?;
        tags::rename(tx, content, "黎明")?;
        tags::rename(tx, artist, "作者甲")?;
        Ok(())
    })
    .unwrap();
    let result = f.preview();
    let diff = |raw: &str| result.tags.iter().find(|d| d.raw_tag == raw).unwrap();
    assert_eq!(diff("artist:dawn").name, "作者甲");
    assert_eq!(diff("other:dawn").name, "黎明");
    assert_eq!(diff("dawn").reason, "ambiguous");
}

#[test]
fn online_manual_target_survives_local_override_reset() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let f = Fixture::new();
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    f.db.write(|tx| {
        online::set(
            tx,
            "artist",
            "blue",
            "map",
            Some((Ns::Author, "在线对照")),
            1,
        )
    })
    .unwrap();
    let rule = |action: Action| Rule {
        raw_tag: "artist:blue".into(),
        action,
        namespace: None,
        name: None,
    };
    let check = |name: &str, can_reset: bool| {
        let view =
            serde_json::to_value(mapping::vocabulary(&f.db, &uid, &Dictionary::default()).unwrap())
                .unwrap();
        let row = &view["rows"][0];
        assert_eq!(row["name"], name);
        assert_eq!(row["status"], "mapped");
        assert_eq!(row["canReset"], can_reset);
    };
    check("在线对照", false);
    mapping::save(
        &f.db,
        &uid,
        vec![Rule {
            namespace: Some(Ns::Author),
            name: Some("本地覆盖".into()),
            ..rule(Action::Map)
        }],
    )
    .unwrap();
    check("本地覆盖", true);
    mapping::save(&f.db, &uid, vec![rule(Action::Clear)]).unwrap();
    check("在线对照", false);
}

#[test]
fn translated_old_content_name_cannot_authorize_new_credit_for_plain_words() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    use std::sync::Arc;
    let dict = Arc::new(
        Dictionary::parse(
            r#"{"version":6,"data":[{"namespace":"other","data":{"sunrise":{"name":"黎明"}}}]}"#
                .as_bytes(),
        )
        .unwrap(),
    );
    for ns in [Ns::Author, Ns::Circle] {
        let mut f = Fixture::new();
        f.rules.circle = Mode::Auto;
        let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
        let id =
            f.db.write(|tx| tags::get_or_create(tx, Ns::Content, "黎明", 1))
                .unwrap();
        let change = |token: serde_json::Value| {
            let args = serde_json::json!({"libraryUid":uid,"tagId":id.0,"oldName":"黎明","oldNamespace":"content","name":"合成署名","namespace":ns,"token":token});
            mapping::change(&f.db, serde_json::from_value(args).unwrap(), dict.clone())
                .unwrap()
                .0
        };
        let plan = serde_json::to_value(change(serde_json::Value::Null)).unwrap();
        change(plan["token"].clone());
        let folder = f.add("credit", "folder");
        fs::write(
            folder.join("ComicInfo.xml"),
            "<ComicInfo><Tags>sunrise</Tags><PageCount>1</PageCount></ComicInfo>",
        )
        .unwrap();
        let data = f.inspect();
        let inspect = || f.db.read(|c| preview(c, &data, &f.rules, &dict)).unwrap();
        let before = inspect();
        assert_eq!(before.tags.len(), 1);
        assert_eq!(before.tags[0].namespace, ns.as_str());
        assert_eq!(before.tags[0].name, "合成署名");
        assert_eq!(before.tags[0].action, "skipped");
        assert_eq!(before.tags[0].reason, "needs_mapping");
        mapping::save(
            &f.db,
            &uid,
            vec![Rule {
                raw_tag: "sunrise".into(),
                action: Action::Map,
                namespace: Some(ns),
                name: Some("合成署名".into()),
            }],
        )
        .unwrap();
        assert_eq!(inspect().tags[0].action, "auto");
    }
}

#[test]
fn local_chinese_synonyms_use_the_existing_language_before_external_names() {
    use benzi_core::local_metadata::mapping::{self, Action, Rule};
    let mut f = Fixture::new();
    f.rules.language = Mode::Auto;
    let path = f.add("language", "folder").join("ComicInfo.xml");
    fs::write(path,"<ComicInfo><Tags>language:chinese, Chinese, 汉语, 中文, 中国語</Tags><PageCount>1</PageCount></ComicInfo>").unwrap();
    let input = f.inspect();
    let dict = Dictionary::parse(
        r#"{"version":6,"data":[{"namespace":"language","data":{"chinese":{"name":"另一译名"}}}]}"#
            .as_bytes(),
    )
    .unwrap();
    let read = || {
        f.db.read(|c| preview(c, &input, &f.rules, &dict))
            .unwrap()
            .tags
    };
    let lang =
        f.db.write(|tx| {
            tags::get_or_create(tx, Ns::Content, "另一译名", 1)?;
            tags::get_or_create(tx, Ns::Language, "中文", 1)
        })
        .unwrap();
    let tags = read();
    assert_eq!(tags.len(), 5);
    assert!(tags
        .iter()
        .all(|t| t.namespace == "language" && t.name == "中文"));
    assert_eq!(tags.iter().filter(|t| t.action == "auto").count(), 1);
    assert_eq!(tags.iter().filter(|t| t.reason == "synonym").count(), 4);
    f.db.write(move |tx| {
        tx.execute(
            "INSERT INTO tag_vetoes(work_id,tag_id,created_at) VALUES(1,?1,1)",
            [lang],
        )?;
        Ok(())
    })
    .unwrap();
    let veto = read();
    assert!(!veto.iter().any(|t| t.action == "auto"));
    assert!(veto.iter().any(|t| t.reason == "rejected"));
    let uid = benzi_core::local_import::status(&f.db).unwrap().library_uid;
    mapping::save(
        &f.db,
        &uid,
        vec![
            Rule {
                raw_tag: "Chinese".into(),
                action: Action::Block,
                namespace: None,
                name: None,
            },
            Rule {
                raw_tag: "language:chinese".into(),
                action: Action::Map,
                namespace: Some(Ns::Language),
                name: Some("指定译名".into()),
            },
        ],
    )
    .unwrap();
    let changed = read();
    assert!(changed
        .iter()
        .any(|t| t.raw_tag == "Chinese" && t.action == "blocked"));
    assert!(changed
        .iter()
        .any(|t| t.raw_tag == "language:chinese" && t.name == "指定译名"));
}

#[test]
fn verified_prior_translation_reuses_current_tag_for_new_work_only_while_valid() {
    let f = Fixture::new();
    let path = f.add("new", "folder").join("ComicInfo.xml");
    fs::write(
        path,
        "<ComicInfo><Tags>artist:hanami</Tags><PageCount>1</PageCount></ComicInfo>",
    )
    .unwrap();
    let input = f.inspect();
    let dict = Dictionary::parse(
        r#"{"version":6,"data":[{"namespace":"artist","data":{"hanami":{"name":"新译名"}}}]}"#
            .as_bytes(),
    )
    .unwrap();
    let read = || {
        f.db.read(|c| preview(c, &input, &f.rules, &dict))
            .unwrap()
            .tags
            .remove(0)
    };
    f.db.write(|tx| {
        tx.execute_batch("INSERT INTO works(id,title,title_norm,created_at,updated_at) VALUES (2,'旧','旧',0,0);
        INSERT INTO editions(id,work_id,root_id,rel_path,name,format,size_bytes,mtime_ns,page_count,added_at,updated_at,seen_scan_id)
        VALUES(2,2,1,'prior','旧','folder',0,1,1,0,0,1);
        INSERT INTO local_batches(id,uid,revision,rules,scope,state,created_at,counts)
        SELECT 1,uid,1,'{}','scan','completed',0,'{}' FROM local_options;
        INSERT INTO local_items(batch,work,state) VALUES(1,2,'done');
        INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm)
        VALUES(1,2,2,'test',1,'xml','artist:HANAMI','author','旧译名');")?;
        let tag=tags::get_or_create(tx,Ns::Author,"旧译名",1)?;
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES (2,?1,'manual',0)",[tag])?;
        Ok(())
    }).unwrap();
    assert_eq!(read().name, "旧译名");
    let alias =
        f.db.write(|tx| tag_aliases::upsert(tx, None, "hanami", Some((Ns::Author, "手工别名")), 2))
            .unwrap();
    assert_eq!(read().reason, "ambiguous");
    let uid: String =
        f.db.read(|c| Ok(c.query_row("SELECT uid FROM local_options", [], |r| r.get(0))?))
            .unwrap();
    let view = serde_json::to_value(
        benzi_core::local_metadata::mapping::vocabulary(&f.db, &uid, &dict).unwrap(),
    )
    .unwrap();
    assert_eq!(view["rows"][0]["status"], "ambiguous");
    assert!(view["rows"][0]["target"].is_null());
    f.db.write(move |tx| tag_aliases::delete(tx, alias.id, 3))
        .unwrap();
    assert_eq!(read().name, "旧译名");
    f.db.write(|tx| {
        tx.execute("INSERT INTO local_evidence(batch,work,edition,revision,parser,source,raw,ns,norm) VALUES(1,2,2,'test',1,'xml','artist:hanami','author','重名')",[])?;
        let tag=tags::get_or_create(tx,Ns::Author,"重名",1)?;
        tx.execute("INSERT INTO work_tags(work_id,tag_id,source,created_at) VALUES (2,?1,'manual',0)",[tag])?;
        Ok(())
    }).unwrap();
    assert_eq!(read().reason, "ambiguous");
    f.db.write(|tx| {
        tx.execute("UPDATE local_evidence SET active=-1", [])?;
        Ok(())
    })
    .unwrap();
    assert_eq!(read().name, "新译名");
}

#[test]
fn sibling_standard_names_reuse_one_existing_tag_and_require_choice_for_two() {
    let mut f = Fixture::new();
    f.rules.language = Mode::Auto;
    let path = f.add("variants", "folder").join("ComicInfo.xml");
    fs::write(path,"<ComicInfo><Tags>language:chinese, other:dark elf</Tags><PageCount>1</PageCount></ComicInfo>").unwrap();
    f.db.write(|tx| {
        tags::get_or_create(tx, Ns::Language, "中国語", 0)?;
        tags::get_or_create(tx, Ns::Content, "Elf", 0)?;
        Ok(())
    })
    .unwrap();
    let result = f.preview();
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "language:chinese" && d.name == "中国語" && d.action == "auto"));
    assert!(result
        .tags
        .iter()
        .any(|d| d.raw_tag == "other:dark elf" && d.name == "Elf"));
    f.db.write(|tx| {
        tags::get_or_create(tx, Ns::Language, "中文", 0)?;
        Ok(())
    })
    .unwrap();
    assert!(f
        .preview()
        .tags
        .iter()
        .any(|d| d.raw_tag == "language:chinese" && d.reason == "ambiguous"));
}

#[test]
fn ignore_canonical_or_final_language_protects_against_sibling_synonyms() {
    for (existing, ignored) in [("中文", "中文"), ("中国語", "中文"), ("中国語", "中国語")]
    {
        let mut f = Fixture::new();
        f.rules.language = Mode::Auto;
        let path = f.add("ignore", "folder").join("ComicInfo.xml");
        fs::write(
            path,
            "<ComicInfo><Tags>language:chinese</Tags><PageCount>1</PageCount></ComicInfo>",
        )
        .unwrap();
        f.db.write(move |tx| {
            tags::get_or_create(tx, Ns::Language, existing, 0)?;
            tag_aliases::upsert(tx, None, ignored, None, 1)?;
            Ok(())
        })
        .unwrap();
        let p = f.preview();
        assert_eq!(p.tags[0].action, "blocked");
        assert_eq!(p.tags[0].name, existing);
    }
}
