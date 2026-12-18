use super::*;
use crate::state::AppState;
use std::{cell::RefCell, sync::mpsc};

#[derive(Default)]
struct Fake(RefCell<Vec<Url>>);
impl Transport for Fake {
    fn get(&self, url: Url, allowed: impl FnOnce() -> bool) -> Result<String, ErrorCode> {
        if !allowed() {
            return Err(ErrorCode::Cancelled);
        }
        self.0.borrow_mut().push(url);
        Ok(include_str!("response.json").to_owned())
    }
}

#[test]
fn consent_cache_events_and_cancellation() {
    let data = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let state = AppState::open(
        benzi_core::config::AppInfo {
            install_mode: benzi_core::config::InstallMode::Portable,
            version: "test",
            data_dir: data.path().to_owned(),
            library: None,
            library_readable: false,
        },
        move |event| {
            if let Event::Gloss(payload) = event {
                tx.send(payload.texts).unwrap();
            }
        },
    )
    .unwrap();
    let s = state.service().unwrap();
    let fake = Fake::default();
    // 手动驱动唯一的消费者，绝不启动真实 HTTP。
    s.gloss.lock().unwrap().running = true;
    let settings = |enabled, source| {
        s.gloss_settings_set(GlossSettings { enabled, source })
            .unwrap()
    };
    let annotate = |text: &str| {
        s.text_gloss(benzi_ipc::TextGlossArgs {
            texts: vec![text.into()],
        })
        .unwrap()
        .remove(0)
    };
    let take = || {
        let mut q = s.gloss.lock().unwrap();
        (q.generation, q.batch())
    };
    let check_empty = || {
        let q = s.gloss.lock().unwrap();
        assert!(!q.pending() && q.titles.is_empty());
    };
    let first = "甲/合成 ﾒｲﾄﾞ 01.txt";
    let second = "乙メイド+コーヒー・ブレイク ア";
    let defaults = s.gloss_settings_get().unwrap();
    assert!(!defaults.enabled);
    assert_eq!(defaults.source, GlossSource::Google);
    s.db.write(|tx| {
        tx.execute("INSERT OR REPLACE INTO settings(key,value,updated_at) VALUES ('gloss.enabled','true',0)",[])?;
        Ok(())
    }).unwrap();
    assert_eq!(
        annotate("ブルアカ")[0].gloss.as_deref(),
        Some("Blue Archive")
    );
    assert!(annotate("メイドコーヒー").iter().all(|s| s.gloss.is_none()));
    assert_eq!(take().1, ["メイドコーヒー"]);
    s.gloss_cache_clear().unwrap();
    for (enabled, source) in [
        (true, GlossSource::Dictionary),
        (false, GlossSource::Google),
    ] {
        settings(enabled, source);
        annotate(first);
        check_empty();
    }
    assert!(fake.0.borrow().is_empty());
    settings(true, GlossSource::Google);
    let local = annotate(first);
    assert!(local.iter().all(|s| s.gloss.is_none()));
    annotate(second);
    let (generation, words) = take();
    assert_eq!(words, ["メイド", "コーヒー・ブレイク"]);
    let third = "丙メイド";
    annotate(third);
    s.gloss.fetch(&fake, &s.db, &s.events, generation, words);
    let texts = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(
        texts.into_iter().collect::<BTreeSet<_>>(),
        [first, second, third].map(String::from).into()
    );
    let urls = fake.0.borrow();
    assert_eq!(urls.len(), 1);
    assert_eq!(urls[0].as_str().split('?').next(), Some(ENDPOINT));
    assert_eq!(
        urls[0].query_pairs().collect::<Vec<_>>(),
        [
            ("client", "gtx"),
            ("sl", "ja"),
            ("tl", "en"),
            ("dt", "t"),
            ("q", "メイド\nコーヒー・ブレイク")
        ]
        .map(|(a, b)| (a.into(), b.into()))
    );
    drop(urls);
    let cached = annotate(first);
    assert_eq!(cached[1].text, "ﾒｲﾄﾞ");
    assert_eq!(cached[1].gloss.as_deref(), Some("attendant"));
    assert!(annotate(second)
        .iter()
        .filter_map(|s| s.gloss.as_deref())
        .eq(["attendant"]));
    assert_eq!(
        s.db.read(|conn| cache::lookup(conn, "コーヒー・ブレイク"))
            .unwrap(),
        Some(None)
    );
    check_empty();
    s.gloss_cache_clear().unwrap();
    assert_eq!(annotate(first), local);
    let (generation, words) = take();
    assert_eq!(words, ["メイド"]);
    annotate(second);
    settings(true, GlossSource::Dictionary);
    check_empty();
    s.gloss.fetch(&fake, &s.db, &s.events, generation, words);
    assert_eq!(fake.0.borrow().len(), 1);
    settings(true, GlossSource::Google);
    annotate(second);
    // 在发送前检查完成后、收到响应前关闭注音。
    struct InFlight<'a>(&'a Service);
    impl Transport for InFlight<'_> {
        fn get(&self, _: Url, allowed: impl FnOnce() -> bool) -> Result<String, ErrorCode> {
            assert!(allowed());
            self.0
                .gloss_settings_set(GlossSettings {
                    enabled: false,
                    source: GlossSource::Google,
                })
                .unwrap();
            Ok(include_str!("response.json").to_owned())
        }
    }
    let (generation, words) = take();
    assert_eq!(words.len(), 2);
    s.gloss
        .fetch(&InFlight(&s), &s.db, &s.events, generation, words);
    check_empty();
    assert_eq!(
        s.db.read(|conn| cache::lookup(conn, "メイド")).unwrap(),
        None
    );
    state.shutdown();
    assert!(rx.try_recv().is_err());
}

#[test]
fn worker_obeys_deadlines_after_success_and_bad_response() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    let events = Events::start(|_| {}).unwrap();
    let worker = Translator::default();
    let fake = Fake::default();
    let step = |now| worker.step(&fake, &db, &events, now);
    {
        let mut q = worker.lock().unwrap();
        q.enqueue("メイド", "合成");
        q.enqueue("コーヒー・ブレイク", "合成");
    }
    let start = Instant::now();
    assert_eq!(step(start), Some(Duration::ZERO));
    let next = worker.lock().unwrap().next.unwrap();
    assert!(next >= start + Duration::from_secs(2));
    worker.lock().unwrap().enqueue("テスト", "合成");
    let tick = Duration::from_millis(1);
    assert_eq!(step(next - tick), Some(tick));
    assert_eq!(fake.0.borrow().len(), 1);
    // 模拟服务返回两行，但本批只有一个词：记为没有结果，不再反复请求。
    assert_eq!(step(next), Some(Duration::ZERO));
    assert_eq!(fake.0.borrow().len(), 2);
    assert_eq!(db.read(|c| cache::lookup(c, "テスト")).unwrap(), Some(None));
    let later = worker.lock().unwrap().next.unwrap();
    assert_eq!(step(later), None);
    assert_eq!(fake.0.borrow().len(), 2);
    events.stop();
}

#[test]
fn malformed_response_backs_off_without_caching() {
    struct Malformed;
    impl Transport for Malformed {
        fn get(&self, _: Url, allowed: impl FnOnce() -> bool) -> Result<String, ErrorCode> {
            assert!(allowed());
            Ok("[]".into())
        }
    }

    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    let events = Events::start(|_| {}).unwrap();
    let worker = Translator::default();
    let start = Instant::now();
    worker.lock().unwrap().enqueue("メイド", "合成");
    assert_eq!(
        worker.step(&Malformed, &db, &events, start),
        Some(Duration::ZERO)
    );
    assert!(worker.step(&Malformed, &db, &events, start).unwrap() >= Duration::from_secs(60));
    assert_eq!(worker.lock().unwrap().batch(), ["メイド"]);
    assert_eq!(db.read(|c| cache::lookup(c, "メイド")).unwrap(), None);
    events.stop();
}

#[test]
fn mismatched_batch_is_halved() {
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    let events = Events::start(|_| {}).unwrap();
    let worker = Translator::default();
    let fake = Fake::default();
    {
        let mut q = worker.lock().unwrap();
        for word in ["メイド", "コーヒー", "テスト", "サイト"] {
            q.enqueue(word, "合成");
        }
    }
    // 样例响应只有两行，四个词的整批对不上，拆为两个双词批次，不进入 60 秒退避。
    let mut now = Instant::now();
    while let Some(delay) = worker.step(&fake, &db, &events, now) {
        now += delay.max(Duration::from_millis(1));
        let next = worker.lock().unwrap().next;
        assert!(next.is_none_or(|n| n <= now + Duration::from_secs(2)));
    }
    let urls = fake.0.borrow();
    assert_eq!(urls.len(), 3);
    for (url, expected) in urls[1..].iter().zip(["メイド\nコーヒー", "テスト\nサイト"])
    {
        let q = url.query_pairs().find(|(k, _)| k == "q").unwrap().1;
        assert_eq!(q, expected);
    }
    for word in ["メイド", "コーヒー", "テスト", "サイト"] {
        assert!(db.read(|c| cache::lookup(c, word)).unwrap().is_some());
    }
    events.stop();
}

#[test]
fn configured_proxy_only() {
    use benzi_core::plugins::{save_config, Config};
    let data = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(data.path()).unwrap();
    assert_eq!(proxy_url(&db), None);
    for (raw, valid) in [
        ("http://127.0.0.1:8080", true),
        ("file:///invalid", false),
        ("http:///localhost:8080", false),
        ("https://localhost/path", false),
    ] {
        let config = Config {
            proxy_url: Some(raw.into()),
            ..Config::default()
        };
        db.write(move |tx| save_config(tx, &config, 0)).unwrap();
        assert_eq!(proxy_url(&db).as_deref(), valid.then_some(raw));
    }
}

#[test]
fn bounds_and_spacing() {
    let mut q = Queue::default();
    for a in 'ァ'..='ェ' {
        for b in 'ァ'..='ヺ' {
            q.enqueue(&format!("{a}{b}"), "合成");
        }
    }
    assert_eq!(q.batch().len(), 25);
    assert!(!q.batch().is_empty());
    q.cancel();
    q.enqueue(&"ア".repeat(500), "合成");
    q.enqueue(&"イ".repeat(300), "合成");
    q.enqueue(&"ウ".repeat(200), "合成");
    for size in [300, 200] {
        let words = q.batch();
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].chars().count(), size);
        assert!(url(&words).unwrap().as_str().len() <= 4000);
    }
    assert!(url(&["ア".repeat(500)]).is_err());
    assert!(url(&["アア".into(), "合成/アア".into()]).is_err());
    assert!(url(&vec!["アア".into(); 26]).is_err());
    let now = Instant::now();
    for (failed, seconds) in [(false, 2), (true, 60)] {
        q.throttle(now, failed);
        let deadline = now + Duration::from_secs(seconds);
        assert_eq!(
            q.wait(deadline - Duration::from_millis(1)),
            Duration::from_millis(1)
        );
        assert!(q.wait(deadline).is_zero());
    }
}

#[test]
fn invalid_and_empty_translations() {
    let words = ["メイド".to_owned()];
    for body in ["", "[]", "[[]]", "[[[null]]]"] {
        assert_eq!(parse(body, &words), Err(ErrorCode::Network));
    }
    assert_eq!(
        parse(r#"[[["extra\nline"]]]"#, &words),
        Err(ErrorCode::ParseFailed)
    );
    for value in ["", "   ", "メイド", "123 日文"] {
        assert_eq!(
            parse(&serde_json::json!([[[value]]]).to_string(), &words).unwrap(),
            [None]
        );
    }
    assert_eq!(
        parse(r#"[[["  abc"],["def "]]]"#, &words).unwrap(),
        [Some("abcdef".into())]
    );
    assert_eq!(parse(r#"[[["É"]]]"#, &words).unwrap(), [Some("É".into())]);
    let suffix = format!("{}a", "語".repeat(32));
    assert_eq!(
        parse(&serde_json::json!([[[suffix]]]).to_string(), &words).unwrap(),
        [None]
    );
    let long = "a語".repeat(20);
    assert_eq!(
        parse(&serde_json::json!([[[long]]]).to_string(), &words).unwrap(),
        [Some("a語".repeat(16))]
    );
}
