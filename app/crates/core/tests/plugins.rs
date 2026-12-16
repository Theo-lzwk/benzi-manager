use benzi_core::plugins::{find, PluginError::*, WorkKind, REGISTRY};
use serde_json::json;
#[test]
fn official_comic_sources() {
    assert_eq!(REGISTRY.len(), 4);
    for plugin in REGISTRY {
        let i = plugin.info();
        assert!(i.supported_kinds.contains(&WorkKind::Comic));
        assert_eq!(i.offline, i.id == "offline_eh");
        assert_eq!(i.allowed_hosts.is_empty(), i.offline);
        assert_eq!(i.default_enabled, i.id != "hitomi");
        assert_eq!(i.supports_search, i.id != "hitomi");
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
            "../test",
            "/test",
            "synthetic.CBZ",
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
