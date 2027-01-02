use super::*;
use benzi_core::{
    local_import,
    local_metadata::{Mode, Rules},
};
use std::fs;

const READ: &str = "works/1/reading-tags";
const APPLY: &str = "works/1/reading-tags/actions";

#[tokio::test]
async fn old_service_does_not_offer_reading() {
    let (_, app) = setup();
    let mut c = Client::new(&app);
    let login = c
        .api("POST", "auth/login", json!({"password":"123456"}), 200)
        .await;
    c.token = login["token"].as_str().unwrap().into();
    assert!(!c.get("auth/me").await["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("readingTags")));
    c.api("GET", READ, Value::Null, 404).await;
    c.api("POST", APPLY, json!({}), 404).await;
    c.get("works/1").await;
}

fn metadata(host: &Host, words: &str) {
    fs::write(
        host.dir
            .path()
            .join("private-root/private-folder/ComicInfo.xml"),
        format!("<ComicInfo><Tags>{words}</Tags><PageCount>2</PageCount></ComicInfo>"),
    )
    .unwrap();
}

fn seed(host: &Host, grant: &Grant) {
    let generation = grant.data_generation.to_string();
    host.db.write(move |tx|{
        tx.execute("INSERT INTO meta VALUES('data_generation',?)",[generation])?;
        tx.execute_batch("UPDATE editions SET page_count=2;
        INSERT INTO tag_suggestions(id,work_id,namespace,name,name_norm,confidence,origin,state,created_at,updated_at)
        VALUES(81,1,'content','旅行','旅行',0.8,'title','pending',1,1),(82,1,'content','海洋','海洋',0.8,'title','pending',1,1);")?;
        Ok(())
    }).unwrap();
    local_import::save(
        &host.db,
        &grant.library_uid,
        true,
        false,
        Rules {
            content: Mode::Auto,
            ..Default::default()
        },
        true,
    )
    .unwrap();
    metadata(
        host,
        "other:旅行,other:登山,other:C:\\private-folder\\词,unknown:隐私",
    );
}

fn select(view: &Value, name: &str, action: &str) -> Value {
    let item = view["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .unwrap();
    json!({"revision":view["revision"],"operationId":"one","action":{"kind":"select","action":action,"ids":[item["id"]]}})
}

#[tokio::test]
async fn negotiate_read_submit_and_replay() {
    let (host, app, c) = setup_libraries();
    seed(&host.first, &host.a);
    assert!(c.get("health").await["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("readingTags")));
    Client::new(&app).api("GET", READ, Value::Null, 401).await;
    c.api("GET", READ, Value::Null, 409).await;
    let admin = scoped(&c, &context(&host.a, &c.get("libraries").await));
    let before = snapshot(&host.first);
    let view = admin.get(READ).await;
    assert_eq!(view["status"], "ready");
    assert_eq!(view["libraryUid"], host.a.library_uid);
    assert_eq!(view["suggestions"][0]["id"], 82);
    assert_eq!(view["suggestions"].as_array().unwrap().len(), 1);
    assert_eq!(host.writable.load(Ordering::Relaxed), 0);
    assert_eq!(before, snapshot(&host.first));
    assert!(view.to_string().contains("[路径已隐藏]"));
    assert!(!view.to_string().contains("sourceRevision"));
    assert_eq!(
        admin.get("works/1").await["suggestions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let request = select(&view, "旅行", "addAndFavorite");
    let result = admin.api("POST", APPLY, request.clone(), 200).await;
    assert_eq!(result["applied"], "committed");
    assert_eq!(result["snapshot"]["formal"][0]["name"], "旅行");
    assert_eq!(result["snapshot"], admin.get(READ).await);
    assert_eq!(host.first.updated.load(Ordering::Relaxed), 1);
    assert_eq!(host.first.suggestions_changed.load(Ordering::Relaxed), 1);
    let done = snapshot(&host.first);
    let replay = admin.api("POST", APPLY, request.clone(), 200).await;
    assert_eq!(replay["applied"], "replay");
    let mut changed = request;
    changed["action"]["action"] = json!("ignore");
    admin.api("POST", APPLY, changed, 409).await;
    assert_eq!(done, snapshot(&host.first));
    let tag = result["snapshot"]["formal"][0]["id"].as_i64().unwrap();
    admin
        .api("DELETE", &format!("works/1/tags/{tag}"), Value::Null, 204)
        .await;
    let after = admin.get(READ).await;
    assert_eq!(after["formal"], json!([]));
    assert!(!after.to_string().contains("旅行"));
    assert_eq!(host.first.suggestions_changed.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn reader_names_hide_fallbacks_after_downgrade_and_keep_resolved_labels() {
    use benzi_core::{db::repo::tags::TagNamespace, local_metadata::mapping};
    let (host, _, c) = setup_libraries();
    seed(&host.first, &host.a);
    host.first.db.write(|tx| {
        tx.execute("INSERT INTO tags(namespace,name,name_norm,created_at) VALUES('content','既有公开名','既有公开名',1)", [])?;
        Ok(())
    }).unwrap();
    let rules = [
        ("other:merged-alpha", "合并原文"),
        ("other:custom-one", "个人显示名"),
        ("other:custom-two", "个人显示名"),
        ("other:unsafe", "C:/private-folder/词"),
    ]
    .into_iter()
    .map(|(raw, name)| mapping::Rule {
        raw_tag: raw.into(),
        action: mapping::Action::Map,
        namespace: Some(TagNamespace::Content),
        name: Some(name.into()),
    })
    .collect();
    mapping::save(&host.first.db, &host.a.library_uid, rules).unwrap();
    let long = "名字非常非常长ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    metadata(&host.first, &format!(
        "other:{long},无分类原文,other: 多段原文:剩余部分 ,other:merged-alpha,other:合并原文,other:custom-one,other:custom-two,other:unsafe,other:synthetic-translation,other:既有公开名"
    ));
    let id = c.get("auth/me").await["sessionId"].as_i64();
    let admin = scoped(&c, &context(&host.a, &c.get("libraries").await));
    let before = snapshot(&host.first);
    let view = admin.get(READ).await;
    let rows = view["candidates"].as_array().unwrap();
    for name in [long, "多段原文:剩余部分", "无分类原文"] {
        assert!(rows.iter().any(|r| r["name"] == name));
    }
    for name in ["合并原文", "个人显示名"] {
        let merged = rows.iter().find(|r| r["name"] == name).unwrap();
        assert_eq!(merged["rawTags"].as_array().unwrap().len(), 2);
    }
    let mut lowered = host.a.clone();
    lowered.role = "reader".into();
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[lowered], now())
        .unwrap();
    admin.api("GET", READ, Value::Null, 409).await;
    let reader = scoped(&c, &context(&host.a, &c.get("libraries").await));
    let guest = reader.get(READ).await;
    assert_eq!(guest["remaining"], view["remaining"]);
    assert_eq!(guest["counts"], view["counts"]);
    let body = guest.to_string();
    for secret in [
        long,
        "多段原文",
        "剩余部分",
        "无分类原文",
        "合并原文",
        "merged-alpha",
        "custom-one",
        "custom-two",
        "synthetic-translation",
        "private-folder",
    ] {
        assert!(!body.contains(secret));
    }
    let safe = guest["candidates"].as_array().unwrap();
    assert_eq!(
        safe.iter()
            .filter(|row| row["name"] == "待确认标签")
            .count(),
        4
    );
    for name in ["合成译名", "个人显示名", "既有公开名", "[路径已隐藏]"] {
        assert!(safe.iter().any(|r| r["name"] == name));
    }
    assert_eq!(before, snapshot(&host.first));
}

#[tokio::test]
async fn reader_cannot_recover_raw_words_or_submit_after_grant_change() {
    let (host, _, c) = setup_libraries();
    seed(&host.first, &host.a);
    seed(&host.second, &host.b);
    let id = c.get("auth/me").await["sessionId"].as_i64();
    let admin = scoped(&c, &context(&host.a, &c.get("libraries").await));
    let view = admin.get(READ).await;
    let request = select(&view, "登山", "add");
    let before = snapshot(&host.first);
    let second = snapshot(&host.second);
    let mut lowered = host.a.clone();
    lowered.role = "reader".into();
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[lowered, host.b.clone()], now())
        .unwrap();
    admin.api("POST", APPLY, request.clone(), 403).await;
    let list = c.get("libraries").await;
    let b = c
        .api("POST", "libraries/select", context(&host.b, &list), 200)
        .await;
    let reader = scoped(&c, &context(&host.b, &b));
    let visible = reader.get(READ).await;
    assert_eq!(visible["libraryUid"], host.b.library_uid);
    assert_eq!(visible["mode"], Value::Null);
    assert_eq!(visible["canAutomatic"], false);
    assert_eq!(visible["suggestions"].as_array().unwrap().len(), 1);
    for row in visible["candidates"].as_array().unwrap() {
        for field in ["actions", "rawTags", "pendingIds"] {
            assert_eq!(row[field], json!([]));
        }
    }
    for secret in ["other:", "unknown:", "隐私", "excluded", "evidence"] {
        assert!(!visible.to_string().contains(secret));
    }
    reader.api("POST", APPLY, request.clone(), 403).await;
    host.access
        .gate()
        .unwrap()
        .set_grants(id, std::slice::from_ref(&host.a), now())
        .unwrap();
    reader.api("GET", READ, Value::Null, 404).await;
    admin.api("POST", APPLY, request, 409).await;
    assert_eq!(before, snapshot(&host.first));
    assert_eq!(second, snapshot(&host.second));
}

#[tokio::test]
async fn deny_forged_or_stale_evidence() {
    let (host, _, c) = setup_libraries();
    seed(&host.first, &host.a);
    let admin = scoped(&c, &context(&host.a, &c.get("libraries").await));
    let view = admin.get(READ).await;
    let before = snapshot(&host.first);
    let request = select(&view, "登山", "add");
    for action in [
        json!({"kind":"select","action":"clarify","ids":["bad"]}),
        json!({"kind":"select","action":"add","ids":["bad"]}),
        json!({"kind":"automatic","ids":[]}),
        json!({"kind":"automatic","role":"admin"}),
        json!({"kind":"configure","mode":"curated"}),
        json!({"kind":"automatic"}),
    ] {
        let mut bad = request.clone();
        bad["action"] = action;
        admin.api("POST", APPLY, bad, 400).await;
    }
    let mut fake = request.clone();
    fake["evidence"] = json!(true);
    admin.api("POST", APPLY, fake, 400).await;
    admin
        .api("GET", &format!("{READ}?role=admin"), Value::Null, 400)
        .await;
    admin
        .request(
            "POST",
            &format!("/api/v1/{APPLY}"),
            request.clone(),
            ("origin", "https://invalid.example"),
            403,
        )
        .await;
    let mut fake = request.clone();
    fake["action"] = json!({"kind":"respond","original":"missing","tag":1,"answer":"favorite"});
    admin.api("POST", APPLY, fake, 409).await;
    assert_eq!(before, snapshot(&host.first));
    metadata(&host.first, "other:登山");
    let changed = snapshot(&host.first);
    let error = admin.api("POST", APPLY, request, 409).await;
    assert_eq!(error["error"]["code"], "conflict");
    assert_eq!(changed, snapshot(&host.first));
}

#[tokio::test]
async fn same_work_in_other_library_and_shutdown_before_commit() {
    let (host, _, c) = setup_libraries();
    seed(&host.first, &host.a);
    seed(&host.second, &host.b);
    let mut b = host.b.clone();
    b.role = "admin".into();
    let id = c.get("auth/me").await["sessionId"].as_i64();
    host.access
        .gate()
        .unwrap()
        .set_grants(id, &[host.a.clone(), b.clone()], now())
        .unwrap();
    let list = c.get("libraries").await;
    let a = scoped(&c, &context(&host.a, &list));
    let request = select(&a.get(READ).await, "登山", "add");
    let selected = c
        .api("POST", "libraries/select", context(&b, &list), 200)
        .await;
    let second = scoped(&c, &context(&b, &selected));
    let before_a = snapshot(&host.first);
    let before_b = snapshot(&host.second);
    a.api("POST", APPLY, request.clone(), 409).await;
    second.api("POST", APPLY, request, 409).await;
    let fresh = select(&second.get(READ).await, "登山", "add");
    // bind、submit、文件核验和事务入口四次有效，事务末次检查前关闭服务。
    host.second.reading_checks_left.store(4, Ordering::SeqCst);
    second.api("POST", APPLY, fresh, 409).await;
    assert_eq!(snapshot(&host.first), before_a);
    assert_eq!(snapshot(&host.second), before_b);
}
