//! 不能确定实体或覆盖了旧值的异常数据必须保留。正常同号任务、配置及回执不受影响。
use super::*;

const RECEIPT: &str = r#"INSERT INTO reading_receipts VALUES('x',1,'12345678901234567890123456789012',1,
  '{"operation_id":"x","revision":"12345678901234567890123456789012","action":"Automatic"}',
  '{"base":"12345678901234567890123456789012","editions":[{"edition_id":2,"source_revision":"x","revision":"x","source":"s","status":"ok","reason":"why"}],"rows":[],"prompts":[]}',
  '12345678901234567890123456789012',0)"#;

fn job(kind: &str) -> String {
    format!("INSERT INTO jobs(kind,priority,state,resource,target_kind,target_id,created_at,updated_at) VALUES('suggest_tags',2,'queued','db',{kind},2,1,1);")
}

#[test]
fn duplicate_and_escaped_nested_keys_cannot_overwrite_receipt_fields() {
    for sql in [
        RECEIPT.replace(r#""edition_id":2"#, r#""edition_id":{"tag_id":2},"edition_id":2"#),
        RECEIPT.replace(r#""edition_id":2"#, r#""edition_\u0069d":{"tag_id":2},"edition_id":2"#),
        RECEIPT.replace(r#""rows":[]"#, r#""rows":[["r",2,"12345678901234567890123456789012",[],[],[]]],"rows":[]"#),
        RECEIPT.replace(r#""action":"Automatic""#, r#""action":{"Respond":{"original":"a","tag":2,"answer":"Never"}},"action":"Automatic""#),
    ] {
        assert_ne!(sql, RECEIPT);
        blocks(&sql, "无法核实阅读");
    }
}

#[test]
fn damaged_tag_fields_and_unrecognized_job_targets_stop_the_deletion() {
    for (sql, reason) in [
        (
            "INSERT INTO reading_denials(work_id,namespace,key) VALUES(1,'Content','旅行')",
            "否决",
        ),
        (
            "INSERT INTO reading_blocks(namespace,key) VALUES('Content','旅行')",
            "屏蔽",
        ),
        (
            "INSERT INTO online_tag_prefs VALUES('other_invalid','旅行','skip')",
            "来源",
        ),
        (
            "INSERT INTO online_tags VALUES('other_invalid','旅行',NULL,1)",
            "来源",
        ),
        (
            r#"INSERT INTO settings VALUES('local.future.tag.2','{"tag_id":2}',0)"#,
            "本地标签对照",
        ),
        (
            r#"INSERT INTO settings VALUES('Local.renamed.["content","旧名"]','2',0)"#,
            "本地标签对照",
        ),
        (
            "INSERT INTO settings VALUES('local.renamed.bad','2',0)",
            "可靠核实",
        ),
        (
            "INSERT INTO settings VALUES('local.mapping.bad','{}',0)",
            "可靠核实",
        ),
    ] {
        blocks(sql, reason);
    }
    for kind in ["'tag'", "'TAG'", "NULL"] {
        blocks(&job(kind), "任务");
    }
}

#[test]
fn valid_same_number_jobs_settings_and_receipts_do_not_force_a_reference() {
    let f = fixture();
    for kind in ["'work'", "'root'", "'edition'"] {
        f.sql(&job(kind));
    }
    f.sql(RECEIPT);
    f.sql(r#"INSERT INTO settings VALUES('scan.threads','2',0);
        INSERT INTO settings VALUES('example.text','{"tag_id":2,"word":"旅行"}',0);
        INSERT INTO online_tag_prefs VALUES('other','步行','favorite');
        INSERT INTO settings VALUES('local.mapping.["custom","opaque"]','{"rawTag":"custom:opaque","action":"map","namespace":"character","name":"旅行"}',0)"#);
    let others = f.others();
    f.delete(f.preview(f.choice()).unwrap()).unwrap();
    assert_eq!(f.others(), others);
    assert!(f.db.read(|c| tags::get(c, f.tag)).is_err());
}
