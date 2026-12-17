use benzi_core::plugins::{find, PluginError::*, WorkKind, REGISTRY};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
#[test]
fn official_comic_sources() {
    assert_eq!(REGISTRY.len(), 4);
    for plugin in REGISTRY {
        let i = plugin.info();
        assert!(i.supported_kinds.contains(&WorkKind::Comic));
        assert_eq!(i.offline, i.id == "offline_eh");
        assert_eq!(i.allowed_hosts.is_empty(), i.offline);
        assert!(i.default_enabled);
        assert!(i.supports_search);
        assert!(i.supports_direct_lookup);
    }
    assert_eq!(
        json!([
            WorkKind::Comic,
            WorkKind::Audio,
            WorkKind::Video,
            WorkKind::Game
        ]),
        json!(["comic", "audio", "video", "game"])
    );
}
#[test]
fn eh_html_link_gdata_and_limits() {
    let p = find("eh").unwrap();
    let html = include_str!("gallery.html");
    let row = &p.candidates(html).unwrap()[0];
    assert_eq!(row.title, "Synthetic & 甲");
    let input = "https://exhentai.org/g/4000000001/abcde00001/";
    let req = p.lookup(input).unwrap();
    assert_eq!(req.url, "https://api.e-hentai.org/api.php");
    assert_eq!(
        req.body.unwrap()["gidlist"],
        json!([[4000000001u32, "abcde00001"]])
    );
    let m = p.metadata(input, include_str!("gallery.json")).unwrap();
    assert_eq!(m.page_count, Some(24));
    assert_eq!(m.raw_tags.len(), 2);
    assert_eq!(p.check_response(451, ""), Err(RegionBlocked));
    for (status, text) in [(429, ""), (503, ""), (200, "Temporarily banned")] {
        assert_eq!(p.check_response(status, text), Err(RateLimited))
    }
    assert!(p.search("C:\\synthetic\\test").is_err());
}
#[test]
fn reject_local_search_inputs() {
    for id in ["eh", "chaika"] {
        let p = find(id).unwrap();
        for q in [
            "X:/test",
            "X:合成",
            r"\\?\X:\合成",
            "../test",
            "/test",
            "synthetic.CBZ",
            "合成.cb7",
            "合成.gif.",
            "合成.bmp",
            "0123456789abcdef0123456789abcdef",
            "test\nlist",
        ] {
            assert_eq!(p.search(q).unwrap_err(), InvalidInput);
        }
    }
}
#[test]
fn chaika_search_and_matched_details() {
    let p = find("chaika").unwrap();
    assert_eq!(
        p.search("A & B").unwrap().url,
        "https://panda.chaika.moe/jsearch/?gsp=&title=A%20%26%20B"
    );
    let item = json!({"id":12,"gid":"34","provider":"eh","title":"Test","title_jpn":"合成","category":"test","filecount":"9","posted":123,"tags":["language:japanese","artist:test","plain"]});
    let list = json!({"count":16,"galleries":vec![item.clone();16]});
    let rows = p.candidates(&list.to_string()).unwrap();
    assert_eq!(rows.len(), 15);
    let r = &rows[0];
    assert_eq!(r.external_id, "12");
    assert_eq!(r.title, "Test");
    assert_eq!(r.title_jpn.as_deref(), Some("合成"));
    assert_eq!(r.page_count, Some(9));
    assert_eq!(r.posted_at, Some(123));
    assert_eq!(r.language.as_deref(), Some("japanese"));
    for id in ["12", "https://panda.chaika.moe/gallery/12/"] {
        assert_eq!(
            p.lookup(id).unwrap().url,
            "https://panda.chaika.moe/api/?gallery=12"
        );
        assert_eq!(
            p.metadata(id, &item.to_string()).unwrap().raw_tags,
            ["language:japanese", "artist:test", "plain"]
        );
    }
    assert_eq!(
        p.lookup("eh:34").unwrap().url,
        "https://panda.chaika.moe/api/?gid=34"
    );
    let response = json!([{"gid":1},item]).to_string();
    assert_eq!(p.metadata("eh:34", &response).unwrap().external_id, "12");
    assert_eq!(p.metadata("eh:2", &response), Err(NotFound));
    assert_eq!(
        p.candidates(r#"{"count":0,"galleries":[]}"#).unwrap(),
        vec![]
    );
    assert_eq!(
        p.metadata("12", r#"{"count":0,"galleries":[]}"#),
        Err(ParseFailed)
    );
    for s in ["{", "[]"] {
        assert_eq!(p.candidates(s), Err(ParseFailed));
        assert_eq!(p.metadata("12", s), Err(ParseFailed));
    }
}
#[test]
fn hitomi_js_normalizes_tags_and_ids() {
    let p = find("hitomi").unwrap();
    assert_eq!(
        p.info().allowed_hosts,
        ["ltn.gold-usergeneratedcontent.net"]
    );
    let js = r#"var galleryinfo = {"id":"42","title":"Test","artists":[{"artist":"a"}],"groups":[{"group":"g"}],"parodys":[{"parody":"p"}],"characters":[{"character":"c"}],"language":"english","tags":[{"tag":"x","female":"1"},{"tag":"y","male":1},{"tag":"z"}],"files":[{},{}]};"#;
    for input in [
        "42",
        "https://hitomi.la/galleries/42.html",
        "https://hitomi.la/manga/test-42.html",
    ] {
        assert_eq!(
            p.lookup(input).unwrap().url,
            "https://ltn.gold-usergeneratedcontent.net/galleries/42.js"
        );
        let m = p.metadata(input, js).unwrap();
        assert_eq!(m.page_count, Some(2));
        assert_eq!(
            m.raw_tags,
            [
                "artist:a",
                "group:g",
                "parody:p",
                "character:c",
                "female:x",
                "male:y",
                "other:z",
                "language:english"
            ]
        );
    }
    assert_eq!(p.metadata("1", js), Err(NotFound));
    assert_eq!(p.metadata("42", ""), Err(NotFound));
    assert_eq!(p.check_response(404, ""), Err(NotFound));
    assert_eq!(p.metadata("42", "var galleryinfo = {;"), Err(ParseFailed));
    assert!(p.lookup("https://invalid.test/galleries/42.html").is_err());
}

#[test]
fn sha256_vectors() {
    for (text, expected) in [
        (
            "",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "中文",
            "72726d8818f693066ceb69afa364218b692e62ea92b385782363780f47529c21",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ] {
        let digest = benzi_core::plugins::sha256(text.as_bytes());
        assert_eq!(
            digest
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>(),
            expected
        );
    }
}

fn node(word: &str, offset: u64, length: i32, left: u64, right: u64) -> Vec<u8> {
    let mut bytes = vec![0, 0, 0, 1, 0, 0, 0, 4];
    bytes.extend_from_slice(&benzi_core::plugins::sha256(word.as_bytes())[..4]);
    bytes.extend(1i32.to_be_bytes());
    bytes.extend(offset.to_be_bytes());
    bytes.extend(length.to_be_bytes());
    bytes.extend(left.to_be_bytes());
    bytes.extend(right.to_be_bytes());
    bytes.resize(464, 0);
    bytes
}

#[test]
fn hitomi_tree_intersection_fallback_and_root_cache() {
    let plugin = find("hitomi").unwrap();
    for (q, expected) in [
        ("ＡＬＰＨＡ！alpha x", vec![9, 5, 3]),
        ("alpha beta missing", vec![5, 3]),
        ("alpha beta gamma", vec![5, 3, 11, 9, 7]),
        ("missing", vec![]),
    ] {
        let workers = std::sync::Mutex::new(std::collections::HashSet::new());
        let roots = AtomicUsize::new(0);
        let result = plugin
            .search_candidates(q, &|req| {
                let path = req
                    .url
                    .strip_prefix("https://ltn.gold-usergeneratedcontent.net/")
                    .unwrap();
                if path == "galleriesindex/version" {
                    return Ok(b"23\n".to_vec());
                }
                if let Some(id) = path
                    .strip_prefix("galleries/")
                    .and_then(|p| p.strip_suffix(".js"))
                {
                    return Ok(format!(
                        r#"var galleryinfo = {{"id":{id},"title":"test","language":"english"}};"#
                    )
                    .into_bytes());
                }
                assert_eq!(req.headers[0].0, "Range");
                let range = req.headers[0].1.as_str();
                if path.ends_with(".data") {
                    workers.lock().unwrap().insert(std::thread::current().id());
                }
                let ids: &[i32] = match (path, range) {
                    ("galleriesindex/galleries.23.index", "bytes=0-463") => {
                        roots.fetch_add(1, Relaxed);
                        return Ok(node("gamma", 0, 8, 464, 928));
                    }
                    ("galleriesindex/galleries.23.index", "bytes=464-927") => {
                        return Ok(node("alpha", 8, 24, 0, 0))
                    }
                    ("galleriesindex/galleries.23.index", "bytes=928-1391") => {
                        return Ok(node("beta", 32, 16, 0, 0))
                    }
                    ("galleriesindex/galleries.23.data", "bytes=0-7") => &[1, 11],
                    ("galleriesindex/galleries.23.data", "bytes=8-31") => &[5, 3, 9, 5, 9, -1],
                    ("galleriesindex/galleries.23.data", "bytes=32-47") => &[3, 3, 7, 5],
                    _ => panic!("意外分片 {path} {range}"),
                };
                Ok(ids.iter().flat_map(|id| id.to_be_bytes()).collect())
            })
            .unwrap();
        if q == "alpha beta gamma" {
            assert_eq!(workers.lock().unwrap().len(), 3);
        }
        assert_eq!(roots.load(Relaxed), 1);
        assert_eq!(
            result
                .iter()
                .map(|c| c.external_id.parse::<i32>().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        for item in result {
            assert_eq!(item.language.as_deref(), Some("english"));
            assert_eq!(item.tags_preview, ["language:english"]);
        }
    }
}

#[test]
fn hitomi_rejects_private_queries_and_malformed_index() {
    let plugin = find("hitomi").unwrap();
    for q in [
        "C:/private/test",
        "C:合成",
        r"\\?\C:\合成",
        "test.cbz",
        "合成.cb7",
        "合成.gif.",
        "合成.bmp",
        "https://example.invalid",
        "abc\n",
        "0123456789abcdef0123456789abcdef",
    ] {
        assert_eq!(
            plugin.search_candidates(q, &|_| panic!()),
            Err(InvalidInput)
        );
    }
    assert!(plugin
        .search_candidates("a !", &|_| panic!())
        .unwrap()
        .is_empty());
    for version in ["", "../123", "123456789012345678901234567890123", "１２"] {
        assert_eq!(
            plugin.search_candidates("alpha", &|_| Ok(version.as_bytes().to_vec())),
            Err(ParseFailed)
        );
    }
    let root = node("alpha", 0, 8, 0, 0);
    for (index, value) in [(3, 17), (7, 33), (15, 2), (24, 255), (27, 3)] {
        let mut broken = root.clone();
        broken[index] = value;
        assert_eq!(
            plugin.search_candidates("alpha", &|r| Ok(if r.url.ends_with("version") {
                vec![b'1']
            } else {
                broken.clone()
            })),
            Err(ParseFailed)
        );
    }
    for broken in [
        vec![0; 143],
        node("alpha", u64::MAX, 8, 0, 0),
        node("gamma", 0, 8, u64::MAX, 0),
        node("alpha", 0, 8, 0, u64::MAX),
    ] {
        assert_eq!(
            plugin.search_candidates("alpha", &|r| Ok(if r.url.ends_with("version") {
                vec![b'1']
            } else {
                broken.clone()
            })),
            Err(ParseFailed)
        );
    }
}

#[test]
fn hitomi_caps_reads_skips_bad_galleries_and_propagates_cancel() {
    let p = find("hitomi").unwrap();
    for cancel in [false, true] {
        let details = std::sync::Mutex::new(std::collections::HashSet::new());
        let result = p.search_candidates("alpha", &|r| {
            if r.url.ends_with("version") {
                return Ok(vec![b'1']);
            }
            if r.url.ends_with("index") {
                return Ok(node("alpha", 100, 40008, 0, 0));
            }
            if r.url.ends_with("data") {
                assert_eq!(r.headers, [("Range".into(), "bytes=100-40103".into())]);
                return Ok(std::iter::once(10001i32)
                    .chain(1..=10000)
                    .flat_map(i32::to_be_bytes)
                    .collect());
            }
            details.lock().unwrap().insert(std::thread::current().id());
            match r.url.rsplit('/').next() {
                Some("10000.js") => Err(NotFound),
                Some("9999.js") => Ok(vec![255]),
                Some("9998.js") if cancel => Err(Cancelled),
                _ => Ok(br#"var galleryinfo = {"title":"synthetic"};"#.to_vec()),
            }
        });
        if cancel {
            assert_eq!(result, Err(Cancelled));
            assert_eq!(details.lock().unwrap().len(), 8);
        } else {
            let rows = result.unwrap();
            assert_eq!(details.lock().unwrap().len(), 8);
            assert_eq!(rows.len(), 6);
            assert_eq!(
                rows.iter()
                    .map(|r| r.external_id.as_str())
                    .collect::<Vec<_>>(),
                ["9998", "9997", "9996", "9995", "9994", "9993"]
            );
        }
    }
}
#[test]
fn text_search_rejects_invalid_utf8() {
    assert_eq!(
        find("chaika")
            .unwrap()
            .search_candidates("test", &|_| Ok(vec![255])),
        Err(ParseFailed)
    );
}
