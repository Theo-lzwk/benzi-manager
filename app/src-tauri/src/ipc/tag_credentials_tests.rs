use super::*;
use benzi_core::{
    db::{registration, repo::tags::deletion, LibraryDb},
    online::Dictionary,
};
use std::time::{Duration, Instant};

fn fixture() -> (Receipt, selection::Page, LibraryDb, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO meta VALUES('data_generation','1');
           WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<201)
           INSERT INTO tags(id,namespace,name,name_norm,created_at,search_key)
           SELECT i,'content','样例'||i,'样例'||i,1,'样例'||i FROM n;",
        )?;
        Ok(())
    })
    .unwrap();
    let uid = db.read(registration::identity).unwrap();
    let receipt = Receipt::new(
        Context {
            library_uid: uid.clone(),
            data_generation: 1,
            selection_epoch: 1,
        },
        Arc::new(Credentials::default()),
    );
    let page = db
        .read(|conn| {
            selection::candidates(
                conn,
                selection::Library { uid, generation: 1 },
                &Dictionary::default(),
                None,
                None,
                None,
                200,
            )
        })
        .unwrap();
    assert_eq!(page.items.len(), 200);
    assert!(page.next.is_some());
    (receipt, page, db, dir)
}

fn issue(receipt: &Receipt, page: &selection::Page) -> i64 {
    receipt
        .issue(Proof::Candidates(CandidatePage::new(
            page.items.iter().map(|row| row.choice.clone()).collect(),
            page.next.clone(),
        )))
        .unwrap()
}

fn retained(receipt: &Receipt) -> (usize, usize) {
    let store = receipt.store.0.lock().unwrap();
    store
        .entries
        .iter()
        .fold((0, 0), |(pages, bytes), entry| match &entry.proof {
            Proof::Candidates(page) => (pages + 1, bytes + page.bytes),
            _ => (pages, bytes),
        })
}

#[test]
fn page_and_memory_limits_keep_other_proofs_alive() {
    let (receipt, page, _db, _dir) = fixture();
    let other = receipt.issue(Proof::Revision(9)).unwrap();
    let first = issue(&receipt, &page);
    let mut latest = first;
    for _ in 0..TAG_PAGE_LIMIT {
        latest = issue(&receipt, &page);
    }
    let (pages, bytes) = retained(&receipt);
    assert_eq!(pages, TAG_PAGE_LIMIT);
    assert!(bytes <= TAG_MEMORY_LIMIT);
    assert!(receipt.lookup(first, |_| Some(())).is_err());
    receipt.lookup(latest, |_| Some(())).unwrap();
    let mut huge = CandidatePage::new(vec![page.items[0].choice.clone()], None);
    huge.bytes = TAG_MEMORY_LIMIT + 1;
    assert!(receipt.issue(Proof::Candidates(huge)).is_err());
    receipt.lookup(latest, |_| Some(())).unwrap();
    let mut full = CandidatePage::new(vec![page.items[1].choice.clone()], None);
    full.bytes = TAG_MEMORY_LIMIT;
    receipt.issue(Proof::Candidates(full)).unwrap();
    assert_eq!(retained(&receipt), (1, TAG_MEMORY_LIMIT));
    assert!(receipt.lookup(latest, |_| Some(())).is_err());
    receipt
        .lookup(other, |proof| {
            matches!(proof, Proof::Revision(9)).then_some(())
        })
        .unwrap();
    receipt.store.clear();
    assert!(receipt.lookup(other, |_| Some(())).is_err());
}

#[test]
fn expired_delete_is_consumed_without_writing() {
    let (receipt, page, db, _dir) = fixture();
    let row = page.items.into_iter().next().unwrap();
    let selection = TagSelection {
        tag_id: TagId(1),
        namespace: TagNamespace::Content,
        name: row.usage.tag.name,
        token: "page.0".into(),
    };
    let preview = db
        .read(|conn| deletion::preview(conn, &Dictionary::default(), row.choice))
        .unwrap();
    let token = receipt
        .issue(Proof::DeleteTag(Box::new(DeleteTag {
            preview,
            selection: selection.clone(),
            issued: Instant::now() - Duration::from_secs(301),
        })))
        .unwrap();
    assert!(receipt
        .take_deletion(TagDeleteArgs {
            selection,
            token: token.to_string(),
            confirmed: true
        })
        .is_err());
    assert!(receipt.lookup(token, |_| Some(())).is_err());
    db.read(|conn| {
        assert_eq!(
            conn.query_row("SELECT count(*) FROM tags", [], |r| r.get::<_, i64>(0))?,
            201
        );
        Ok(())
    })
    .unwrap();
}

#[test]
#[ignore = "单独运行的候选凭据留存预算测量"]
fn candidate_memory_budget() {
    let (receipt, page, _db, _dir) = fixture();
    println!(
        "DATASET {}",
        serde_json::json!({
            "synthetic":true, "tags":201, "pagesIssued":256, "pageSize":200, "capacity":TAG_PAGE_LIMIT,
            "profile":"debug", "cache":"warm", "method":"struct+string capacity estimate, including shared library per row"
        })
    );
    let mut runs = [0usize; 7];
    for sample in &mut runs {
        receipt.store.clear();
        for _ in 0..256 {
            issue(&receipt, &page);
        }
        let (pages, bytes) = retained(&receipt);
        assert_eq!(pages, TAG_PAGE_LIMIT);
        assert!(bytes <= TAG_MEMORY_LIMIT);
        *sample = bytes;
    }
    let mut sorted = runs;
    sorted.sort_unstable();
    println!(
        "PERF {}",
        serde_json::json!({"metric":"retainedChoiceEstimate","unit":"bytes","runs":runs,
        "p50":sorted[3],"p95":sorted[6],"max":sorted[6]})
    );
}
