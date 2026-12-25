use benzi_core::{
    db::{repo::collections::*, LibraryDb},
    error::DbError,
};
use serde_json::json;

#[test]
fn collection_order_names_and_updates() {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        for preset in list(tx)? {
            delete(tx, preset.id)?;
        }
        let q = json!({"includeTags":[],"excludeTags":[],"text":"示例","randomSeed":42});
        for bad in [json!(0), json!(7.5), json!(11)] {
            let mut invalid = q.clone();
            invalid["ratingMin"] = bad;
            assert!(matches!(
                create(tx, "bad", invalid, 1),
                Err(DbError::InvalidArgument(_))
            ));
        }
        let a = create(tx, " A ", q.clone(), 1)?;
        assert!(matches!(
            create(tx, "A", q.clone(), 1),
            Err(DbError::Conflict(_))
        ));
        let b = create(tx, "B", q.clone(), 2)?;
        let c = create(tx, "C", q, 3)?;
        assert!(matches!(
            update(tx, b, Some("A"), None, 4),
            Err(DbError::Conflict(_))
        ));
        update(tx, a, Some("甲"), None, 5)?;
        update(
            tx,
            b,
            None,
            Some(json!({"includeTags":[],"excludeTags":[],"ratingMin":4})),
            6,
        )?;
        move_to(tx, c, 0, 7)?;
        let rows = list(tx)?;
        assert_eq!(
            rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["C", "甲", "B"]
        );
        assert_eq!(rows[1].query["text"], "示例");
        assert_eq!(rows[2].query["ratingMin"], 4);
        move_to(tx, c, 2, 8)?;
        delete(tx, b)?;
        assert_eq!(list(tx)?.iter().map(|r| r.id).collect::<Vec<_>>(), [a, c]);
        assert_eq!(
            tx.query_row(
                "SELECT position FROM smart_collections WHERE id=?",
                [c],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn missing_fields_and_deleted_tags() {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        for preset in list(tx)? { delete(tx,preset.id)?; }
        tx.execute_batch("INSERT INTO tags(id,namespace,name,name_norm,created_at)
            VALUES(1,'content','甲','甲',1),(2,'content','乙','乙',1),(3,'content','丙','丙',1)")?;
        create(tx,"示例",json!({"includeTags":[1,2],"excludeTags":[3],"randomSeed":123}),1)?;
        let raw:String=tx.query_row("SELECT query FROM smart_collections",[],|r|r.get(0))?;
        assert!(!raw.contains("randomSeed"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&raw).unwrap()["version"],2);
        tx.execute_batch("UPDATE tags SET name='改名' WHERE id=1;DELETE FROM tags WHERE id<>2;
        INSERT INTO tags(id,namespace,name,name_norm,created_at) VALUES(3,'content','新标签','新标签',2);
        INSERT INTO smart_collections VALUES(2,'旧版','{\"version\":2}',1,1,1)")?;
        let rows=list(tx)?;
        assert_eq!(rows[0].missing_tags,["甲","丙"]);
        assert_eq!(rows[0].query["includeTags"],json!([2]));
        assert_eq!(rows[0].query["excludeTags"],json!([]));
        assert_eq!(rows[1].query["sort"],"added");
        assert_eq!(rows[1].query["expandAliases"],true);
        Ok(())
    })
    .unwrap();
}

#[test]
fn collection_heart_presets() {
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    let rows = db.read(list).unwrap();
    assert_eq!(rows.len(), 3);
    for (row, (name, min, max)) in rows.iter().zip([
        ("3星喜欢", 6, json!(7)),
        ("4星喜欢", 8, json!(9)),
        ("5星喜欢", 10, json!(10)),
    ]) {
        assert_eq!(row.name, name);
        assert_eq!(row.query["ratingMin"], min);
        assert_eq!(row.query["ratingMax"], max);
    }
}
