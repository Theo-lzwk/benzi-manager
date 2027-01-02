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
fn merge_protects_raw_snapshots_and_allows_target_only_references() {
    use benzi_core::db::repo::tags::{self, TagNamespace as Ns};
    let tmp = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(tmp.path()).unwrap();
    db.write(|tx| {
        let from = tags::get_or_create(tx, Ns::Content, "来源", 1)?;
        let to = tags::get_or_create(tx, Ns::Content, "目标", 1)?;
        let id = create(
            tx,
            "保留",
            json!({"includeTags":[to.0],"excludeTags":[]}),
            1,
        )?;
        let original: String = tx.query_row(
            "SELECT query FROM smart_collections WHERE id=?",
            [id],
            |r| r.get(0),
        )?;
        for key in ["tagNames", "deletedTags"] {
            let query = json!({"version":2, key:{from.0.to_string():1}});
            tx.execute(
                "UPDATE smart_collections SET query=? WHERE id=?",
                (query.to_string(), id),
            )?;
            assert!(matches!(
                tags::merge(tx, from, to),
                Err(DbError::TagCollections(names)) if names == ["保留"]
            ));
            assert_eq!(tags::get(tx, from)?.name, "来源");
        }
        tx.execute("UPDATE smart_collections SET query='bad' WHERE id=?", [id])?;
        assert!(matches!(
            tags::merge(tx, from, to),
            Err(DbError::Conflict(_))
        ));
        tx.execute(
            "UPDATE smart_collections SET query=? WHERE id=?",
            (original, id),
        )?;
        tags::merge(tx, from, to)?;
        assert_eq!(
            list(tx)?.into_iter().find(|r| r.id == id).unwrap().query["includeTags"],
            json!([to.0])
        );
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
