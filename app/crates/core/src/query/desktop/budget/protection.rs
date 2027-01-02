//! 在同一读事务中按实际名称限制保护集合。桌面自己读取的集合计费后直接移交，
//! PendingProtection 的内部集合按库、按作品预估，计量用的键在真正加载前释放。
use super::{Aliases, Budget};
use crate::{
    db::repo::{suggestions::comparison_key, tags::TagNamespace as Ns},
    error::DbError,
    local_metadata::mapping::{self, Key},
    online,
    reading_tags::policy,
};
use rusqlite::Connection;
use std::collections::BTreeSet;

pub(in crate::query::desktop) struct Prepared {
    pub(in crate::query::desktop) blocked: BTreeSet<Key>,
    pub(in crate::query::desktop) denied: BTreeSet<(i64, Key)>,
}

// 两表主键均以 work_id 开头。按作品合流，只保留一作的去重集合。
// 否决保存原键和 tag_id 现名，veto 只生成现名的派生键。
const WORKS: &str = "SELECT d.work_id,d.namespace,d.key,t.namespace,t.name
    FROM reading_denials d LEFT JOIN tags t ON t.id=d.tag_id
    UNION ALL SELECT v.work_id,NULL,NULL,t.namespace,t.name
    FROM tag_vetoes v CROSS JOIN tags t ON t.id=v.tag_id ORDER BY 1";

impl Budget {
    fn charge_key(&mut self, key: &Key) -> Result<(), DbError> {
        self.charge(192)?;
        self.charge(key.0.capacity())?;
        self.charge(key.1.capacity())
    }

    fn insert_key(&mut self, set: &mut BTreeSet<Key>, key: Key) -> Result<(), DbError> {
        if !set.contains(&key) {
            self.charge_key(&key)?;
            set.insert(key);
        }
        Ok(())
    }

    // 与 PendingProtection::library/load 相同。原键的分类可能是来源前缀，
    // 即使没有正式分类也保留原键，不借其他分类的别名。
    fn pending_name(
        &mut self,
        set: &mut BTreeSet<Key>,
        aliases: &Aliases,
        key: Key,
        retain_original: bool,
    ) -> Result<(), DbError> {
        if let Some(ns) = Ns::parse(&key.0) {
            for resolved in policy::name_keys(aliases, ns, &key.1) {
                self.insert_key(set, resolved)?;
            }
        }
        if retain_original {
            self.insert_key(set, key)?;
        }
        Ok(())
    }

    fn library_keys(
        &mut self,
        c: &Connection,
        aliases: &Aliases,
        stopping: &impl Fn() -> bool,
    ) -> Result<(BTreeSet<Key>, bool), DbError> {
        let mut has_skips = false;
        let mut pending = BTreeSet::new();
        let mut local_labels = BTreeSet::new();
        for (source, rule) in mapping::load(c, None)? {
            if stopping() {
                return Err(DbError::Closed);
            }
            if rule.action != mapping::Action::Block {
                continue;
            }
            has_skips = true;
            self.charge_key(&source)?; // source_skips 每个原词一份
            if let (Some(ns), Some(name)) = (rule.namespace, rule.name) {
                self.pending_name(&mut pending, aliases, (ns.as_str().into(), name), false)?;
            } else if let Some(ns) = online::namespace(&source.0, &source.1) {
                self.insert_key(
                    &mut local_labels,
                    (ns.as_str().into(), comparison_key(ns, &source.1)),
                )?;
            }
        }
        let mut blocked = BTreeSet::new();
        let mut stmt = c.prepare_cached(
            "SELECT namespace,key,1 FROM reading_block_keys
             UNION ALL SELECT t.namespace,t.name,0 FROM reading_blocks b JOIN tags t ON t.id=b.tag_id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if stopping() {
                return Err(DbError::Closed);
            }
            let key = (row.get(0)?, row.get(1)?);
            if row.get::<_, bool>(2)? {
                self.insert_key(&mut blocked, key.clone())?;
            }
            self.pending_name(&mut pending, aliases, key, true)?;
        }
        Ok((blocked, has_skips || !pending.is_empty()))
    }

    pub(super) fn prepare_protection(
        &mut self,
        c: &Connection,
        stopping: &impl Fn() -> bool,
    ) -> Result<(Aliases, Prepared), DbError> {
        let aliases = Aliases::load(c)?;
        let (blocked, library) = self.library_keys(c, &aliases, stopping)?;
        let mut denied = BTreeSet::new();
        let mut pending = BTreeSet::new();
        let mut previous = None;
        let mut stmt = c.prepare_cached(WORKS)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if stopping() {
                return Err(DbError::Closed);
            }
            let work: i64 = row.get(0)?;
            if previous != Some(work) {
                previous = Some(work);
                pending.clear();
                self.charge(704)?; // 按作品持有的树及首个节点，不随临时集合释放
            }
            let denial = row.get::<_, Option<String>>(1)?;
            let keep = denial.is_some();
            if let Some(ns) = denial {
                let key = (ns, row.get(2)?);
                self.charge_key(&key)?; // reading_denials 的主键含作品和原键
                self.pending_name(&mut pending, &aliases, key.clone(), true)?;
                denied.insert((work, key));
            }
            if let Some(ns) = row.get(3)? {
                self.pending_name(&mut pending, &aliases, (ns, row.get(4)?), keep)?;
            }
        }
        drop(pending);
        if library || previous.is_some() {
            // 只有这时 PendingProtection 才会构造本地待选的作品、目标、ID 和回退集合。
            let mut stmt = c.prepare_cached(
                "SELECT namespace,name,octet_length(name) FROM tag_suggestions
                 WHERE state='pending' AND origin='local'",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                if stopping() {
                    return Err(DbError::Closed);
                }
                self.charge(640)?;
                self.charge(row.get(2)?)?;
                self.charge(comparison_key(row.get(0)?, &row.get::<_, String>(1)?).capacity())?;
            }
        }
        // 旧拒绝只进入桌面集合。新拒绝在两个集合中各占一份，集合内同作相同键只算一次。
        let mut stmt=c.prepare_cached("SELECT work_id,namespace,name,online_alias FROM tag_suggestions WHERE state='rejected'")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if stopping() {
                return Err(DbError::Closed);
            }
            let work = row.get(0)?;
            let ns = row.get(1)?;
            for name in
                std::iter::once(row.get::<_, String>(2)?).chain(row.get::<_, Option<String>>(3)?)
            {
                for key in policy::name_keys(&aliases, ns, &name) {
                    let entry = (work, key);
                    if !denied.contains(&entry) {
                        self.charge_key(&entry.1)?;
                        denied.insert(entry);
                    }
                }
            }
        }
        Ok((aliases, Prepared { blocked, denied }))
    }
}

#[test]
fn work_names_merge_without_a_temporary_sort() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::db::LibraryDb::open(dir.path()).unwrap();
    db.read(|c| {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {WORKS}"))?;
        let plan = stmt
            .query_map([], |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(!plan.iter().any(|s| s.contains("TEMP B-TREE")), "{plan:?}");
        Ok(())
    })
    .unwrap();
}
