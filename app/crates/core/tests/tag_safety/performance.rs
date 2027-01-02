use super::*;
use std::time::Instant;

fn measure(label: &str, run: impl Fn()) {
    run(); // 热文件系统缓存，预热一次不计入样本。
    let mut runs = [0_f64; 7];
    for elapsed in &mut runs {
        let started = Instant::now();
        run();
        *elapsed = started.elapsed().as_secs_f64() * 1000.0;
    }
    let mut sorted = runs;
    sorted.sort_unstable_by(f64::total_cmp);
    println!(
        "PERF {}",
        serde_json::json!({
            "metric": label, "unit":"ms", "runs": runs,
            "p50": sorted[3], "p95": sorted[6], "max": sorted[6],
        })
    );
}

#[test]
#[ignore = "本地合成规模测量，使用单独的空闲测试进程"]
fn candidates_and_deletion() {
    let f = fixture();
    f.sql(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
           INSERT INTO tags(id,namespace,name,name_norm,created_at,search_key)
           SELECT i+2,'content',printf('样例%05d',i),printf('样例%05d',i),1,printf('样例%05d',i) FROM n;
         INSERT INTO works(id,title,title_norm,created_at,updated_at)
            SELECT id,name,name_norm,1,1 FROM tags WHERE id>2;
         INSERT INTO work_tags SELECT id,id,'rule',1,1,1 FROM tags WHERE id>2;
         INSERT INTO work_tags SELECT id,3+((id-2)%10000),'rule',1,1,1 FROM tags WHERE id>2;
         INSERT INTO work_tags SELECT id,3+((id-1)%10000),'rule',1,1,1 FROM tags WHERE id>2;
         INSERT INTO tag_aliases SELECT id,'别名'||id,'别名'||id,'content',name,1,1
            FROM tags WHERE id BETWEEN 3 AND 202;
         INSERT INTO settings SELECT 'local.mapping.'||json_array('other','test'||id),
            json_object('rawTag','other:test'||id,'action','map','namespace','content','name',name),1
            FROM tags WHERE id BETWEEN 3 AND 502;",
    );
    println!(
        "DATASET {}",
        serde_json::json!({
            "synthetic": true, "tags": 10002, "works": 10002, "links": 30001,
            "mappings": 500, "aliases": 200, "pageSize": 200, "cache":"warm", "profile":"debug",
        })
    );
    let first = f.page(None, None, None, 200).unwrap();
    let cursor = first.next.unwrap();
    let unused = f.choice();
    measure("empty", || {
        let items = f.page(None, None, None, 200).unwrap().items;
        assert_eq!(items.len(), 200);
        assert_eq!(items[0].usage.tag.id, TagId(3));
    });
    measure("second", || {
        let items = f.page(None, None, Some(cursor.clone()), 200).unwrap().items;
        assert_eq!(items.len(), 200);
        assert_eq!(items[0].usage.tag.id, TagId(203));
    });
    measure("typing3", || {
        for query in ["样例", "样例0", "样例00"] {
            assert_eq!(
                f.page(None, Some(query), None, 200).unwrap().items.len(),
                200
            );
        }
    });
    measure("raw", || {
        let items = f.page(None, Some("test500"), None, 200).unwrap().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].usage.tag.id, TagId(500));
    });
    measure("preflight", || {
        f.preview(unused.clone()).unwrap();
    });
}
