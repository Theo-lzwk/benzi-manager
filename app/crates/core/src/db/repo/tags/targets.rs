//! 按作品和证据保存改名、合并的当前规范目标。旧库单值对照仅用于一次升级和
//! 迁移核实，不可覆盖已核实的逐作目标，也不作为另一作品的授权。
use super::{normalize, Tag, TagNamespace, WorkId};
use crate::db::repo::suggestions::comparison_key;
use crate::error::DbError;
use rusqlite::{params, Connection, Transaction};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, DbError>;
const INVALID: DbError = DbError::Conflict("本作补标证据或改名记录无效，请核对原库");
const DIFFERENT: DbError = DbError::Conflict("补标改名保护核验失败，请保留原库");

type Key = (&'static str, String);
type Renames = BTreeMap<Key, BTreeSet<(i64, Key)>>;

const AMBIGUOUS: DbError = DbError::Conflict("同一份补标证据有多个改名目标，请核对该作品的标签");

fn canonical(ns: TagNamespace, name: &str) -> Key {
    (ns.as_str(), comparison_key(ns, name))
}

fn original_key(ns: &str, norm: &str) -> Result<Option<Key>> {
    if ns.is_empty() {
        let (_, target): (String, Option<(TagNamespace, String)>) =
            serde_json::from_str(norm).map_err(|_| INVALID)?;
        Ok(target.map(|(source, key)| (source.as_str(), key)))
    } else {
        Ok(Some((
            TagNamespace::parse(ns).ok_or(INVALID)?.as_str(),
            norm.to_owned(),
        )))
    }
}

/// 使用原关联尚未改写时求出的作品集合，按 local_origin 索引仅查受影响作品。
/// 不按旧名批量更新全库，也不依赖可能被另一作品覆盖的个人改名设置。
pub(super) fn bind(tx: &Transaction<'_>, from: &Tag, to: &Tag, works: &[WorkId]) -> Result<()> {
    let before = canonical(from.namespace, &from.name);
    let after = canonical(to.namespace, &to.name);
    if works.is_empty() || before == after {
        return Ok(());
    }
    // 22 尚未建表，旧库的关联由 23 在升级事务中一次性回填。
    if tx.query_row("PRAGMA user_version", [], |row| row.get::<_, i32>(0))? == 22 {
        return Ok(());
    }
    let mut read = tx.prepare_cached(
        "SELECT e.batch,e.edition,e.ns,e.norm,p.target_ns,p.target_norm
         FROM local_evidence e JOIN editions d ON d.id=e.edition AND d.work_id=e.work
         LEFT JOIN local_history_targets p ON p.batch=e.batch AND p.work=e.work
            AND p.edition=e.edition AND p.ns=e.ns AND p.norm=e.norm
         WHERE e.work=?1",
    )?;
    let mut write = tx.prepare_cached(
        "INSERT INTO local_history_targets(batch,work,edition,ns,norm,target_ns,target_norm,archived_batch)
         VALUES(?1,?2,?3,?4,?5,?6,?7,(SELECT batch FROM local_history WHERE batch=?1))
         ON CONFLICT(batch,work,edition,ns,norm) DO UPDATE
         SET target_ns=excluded.target_ns,target_norm=excluded.target_norm",
    )?;
    for work in works {
        let mut matches = Vec::new();
        let mut rows = read.query([work])?;
        while let Some(row) = rows.next()? {
            let ns: String = row.get(2)?;
            let norm: String = row.get(3)?;
            let key = match row.get::<_, Option<TagNamespace>>(4)? {
                Some(current) => Some((current.as_str(), row.get(5)?)),
                None => original_key(&ns, &norm)?,
            };
            if key.as_ref() == Some(&before) {
                matches.push((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, ns, norm));
            }
        }
        drop(rows);
        for (batch, edition, ns, norm) in matches {
            if after.1.is_empty() {
                return Err(INVALID);
            }
            write.execute(params![batch, work, edition, ns, norm, after.0, after.1])?;
        }
    }
    Ok(())
}

pub(in crate::db) fn upgrade(tx: &Transaction<'_>) -> Result<()> {
    if !tx.prepare("SELECT 1 FROM local_evidence")?.exists([])? {
        return Ok(());
    }
    Targets::load(tx, |_, _| true, true)?.write(tx)
}

struct Clue {
    target: Key,
    verified: bool,
}

// 22 的单值改名可能早已覆盖。只把同批、同作、同规范键及创建时间仍能相互
// 证明的本地增量作为依据。旧 ID 可能已复用，单凭它不能建立保护关系。
fn changes(db: &Connection) -> Result<BTreeMap<(i64, i64, Key), Clue>> {
    let mut stmt = db.prepare(
        "SELECT x.batch,x.work,x.ns,x.norm,t.namespace,t.name,
                x.protected=1 AND w.source='rule' AND w.created_at=x.stamp
         FROM local_changes x JOIN work_tags w ON w.work_id=x.work AND w.tag_id=x.target
         JOIN tags t ON t.id=w.tag_id WHERE x.kind='auto'
         UNION ALL SELECT x.batch,x.work,x.ns,x.norm,t.namespace,t.name,0
         FROM local_changes x JOIN tag_vetoes v ON v.work_id=x.work AND v.tag_id=x.target
         JOIN tags t ON t.id=v.tag_id WHERE x.kind='auto'
         UNION ALL SELECT x.batch,x.work,x.ns,x.norm,s.namespace,s.name,
                x.protected=1 AND s.origin='local' AND s.created_at=x.stamp
         FROM local_changes x JOIN tag_suggestions s ON s.work_id=x.work AND s.id=x.target
         WHERE x.kind='pending'",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let Some(ns) = TagNamespace::parse(&row.get::<_, String>(2)?) else {
            continue;
        };
        let original = (ns.as_str(), row.get(3)?);
        let target = canonical(row.get(4)?, &row.get::<_, String>(5)?);
        if target != original {
            out.insert(
                (row.get(0)?, row.get(1)?, original),
                Clue {
                    target,
                    verified: row.get(6)?,
                },
            );
        }
    }
    Ok(out)
}

fn renames(db: &Connection, upgrading: bool) -> Result<Renames> {
    let mut out = Renames::new();
    let mut query = db.prepare(
        "SELECT substr(s.key,15),s.value,t.id,t.namespace,t.name,t.name_norm
         FROM settings s LEFT JOIN tags t ON t.id=CAST(s.value AS INTEGER)
         WHERE s.key GLOB 'local.renamed.*'",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let parsed = serde_json::from_str::<(TagNamespace, String)>(&row.get::<_, String>(0)?);
        let (Ok((ns, name)), Some(id)) = (parsed, row.get::<_, Option<i64>>(2)?) else {
            if upgrading {
                continue;
            }
            return Err(INVALID);
        };
        let current: String = row.get(4)?;
        if id <= 0
            || row.get::<_, String>(1)? != id.to_string()
            || name.is_empty()
            || normalize(&name).trim() != name
            || normalize(&current).trim() != row.get::<_, String>(5)?
        {
            if upgrading {
                continue;
            }
            return Err(INVALID);
        }
        // 当前版已在关系事务中逐作绑定，不能再用后来被别作覆盖的单值推断保护。
        if upgrading {
            let target = canonical(row.get(3)?, &current);
            out.entry(canonical(ns, &name))
                .or_default()
                .insert((id, target));
        }
    }
    Ok(out)
}

#[derive(Default)]
struct Work {
    id: Option<i64>,
    // 已封存的目标只凭当前作品的规范键复核。首次按改名指向时还必须核对标签 ID。
    present: BTreeSet<Key>,
    exact: BTreeSet<(i64, Key)>,
}

impl Work {
    fn load(&mut self, db: &Connection, work: i64) -> Result<()> {
        if self.id == Some(work) {
            return Ok(());
        }
        self.id = Some(work);
        self.present.clear();
        self.exact.clear();
        let mut stmt = db.prepare_cached(
            "SELECT t.namespace,t.name,t.id FROM work_tags w JOIN tags t ON t.id=w.tag_id WHERE w.work_id=?1
             UNION ALL SELECT t.namespace,t.name,t.id FROM tag_vetoes v JOIN tags t ON t.id=v.tag_id WHERE v.work_id=?1
             UNION ALL SELECT s.namespace,s.name,t.id FROM tag_suggestions s LEFT JOIN tags t
               ON t.namespace=s.namespace AND t.name_norm=s.name_norm WHERE s.work_id=?1",
        )?;
        let mut rows = stmt.query([work])?;
        while let Some(row) = rows.next()? {
            let key = canonical(row.get(0)?, &row.get::<_, String>(1)?);
            if let Some(id) = row.get(2)? {
                self.exact.insert((id, key.clone()));
            }
            self.present.insert(key);
        }
        Ok(())
    }

    fn resolve(&self, old: &Key, renamed: &Renames, clue: Option<&Clue>) -> Result<Option<Key>> {
        let mut found = self.present.get(old).cloned();
        if let Some(proven) = clue.filter(|c| c.verified) {
            if found.is_some() || proven.target.1.is_empty() {
                return Err(AMBIGUOUS);
            }
            found = Some(proven.target.clone());
        }
        if let Some(candidates) = renamed.get(old) {
            for (_, target) in candidates.intersection(&self.exact) {
                if target.1.is_empty() || found.as_ref().is_some_and(|key| key != target) {
                    return Err(AMBIGUOUS);
                }
                found = Some(target.clone());
            }
        }
        if found.is_none() && clue.is_some() {
            return Err(DbError::Conflict(
                "本作旧补标增量与当前标签不一致，无法确认改名归属，请先核对",
            ));
        }
        Ok(found)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    batch: i64,
    work: i64,
    edition: i64,
    ns: String,
    norm: String,
    target: Key,
}

#[derive(Default)]
pub(in crate::db) struct Targets(BTreeSet<Row>);

impl Targets {
    pub(in crate::db) fn project(
        src: &Connection,
        owns: impl Fn(i64, i64) -> bool,
    ) -> Result<Self> {
        Self::load(src, owns, false)
    }

    fn load(src: &Connection, owns: impl Fn(i64, i64) -> bool, upgrading: bool) -> Result<Self> {
        let mut out = Self::default();
        let renamed = renames(src, upgrading)?;
        let changes = changes(src)?;
        if renamed.is_empty()
            && changes.is_empty()
            && !src
                .prepare("SELECT 1 FROM local_history_targets")?
                .exists([])?
        {
            return Ok(out);
        }
        let mut current = Work::default();
        let mut stmt = src.prepare(
            "SELECT e.batch,e.work,e.edition,e.ns,e.norm,d.root_id,p.archived_batch IS h.batch,
                    p.target_ns,p.target_norm
             FROM local_evidence e JOIN editions d ON d.id=e.edition AND d.work_id=e.work
             LEFT JOIN local_history h ON h.batch=e.batch
             LEFT JOIN local_history_targets p ON p.batch=e.batch AND p.work=e.work
                AND p.edition=e.edition AND p.ns=e.ns AND p.norm=e.norm
             ORDER BY e.work",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let batch = row.get(0)?;
            let work = row.get(1)?;
            if !row.get::<_, bool>(6)? && row.get::<_, Option<String>>(7)?.is_some() {
                return Err(INVALID);
            }
            if !owns(work, row.get(5)?) {
                continue;
            }
            let ns: String = row.get(3)?;
            let norm: String = row.get(4)?;
            let previous: Option<TagNamespace> = row.get(7)?;
            let original = match original_key(&ns, &norm) {
                Ok(Some(key)) => key,
                Ok(None) if previous.is_none() => continue,
                _ if upgrading => continue,
                _ => return Err(INVALID),
            };
            let target = if let Some(prior) = previous {
                let stored: String = row.get(8)?;
                if stored.is_empty() || comparison_key(prior, &stored) != stored {
                    return Err(INVALID);
                }
                let key = (prior.as_str(), stored);
                current.load(src, work)?;
                current.present.get(&key).cloned()
            } else {
                let clue = changes.get(&(batch, work, original.clone()));
                if !renamed.contains_key(&original) && clue.is_none() {
                    continue;
                }
                current.load(src, work)?;
                match current.resolve(&original, &renamed, clue) {
                    Ok(target) => target,
                    Err(_) if upgrading => continue,
                    Err(e) => return Err(e),
                }
            };
            if let Some(target) = target {
                if target != original {
                    out.0.insert(Row {
                        batch,
                        work,
                        edition: row.get(2)?,
                        ns,
                        norm,
                        target,
                    });
                }
            }
        }
        Ok(out)
    }

    pub(in crate::db) fn count(&self) -> u64 {
        self.0.len() as u64
    }

    pub(in crate::db) fn write(&self, db: &Connection) -> Result<()> {
        db.execute("DELETE FROM local_history_targets", [])?;
        let mut stmt = db.prepare(
            "INSERT INTO local_history_targets(batch,work,edition,ns,norm,target_ns,target_norm,archived_batch)
             VALUES(?1,?2,?3,?4,?5,?6,?7,(SELECT batch FROM local_history WHERE batch=?1))",
        )?;
        for row in &self.0 {
            stmt.execute(params![
                row.batch,
                row.work,
                row.edition,
                row.ns,
                row.norm,
                row.target.0,
                row.target.1
            ])?;
        }
        Ok(())
    }

    pub(in crate::db) fn check(&self, db: &Connection) -> Result<()> {
        let mut stmt = db.prepare(
            "SELECT batch,work,edition,ns,norm,target_ns,target_norm,
                archived_batch IS (SELECT batch FROM local_history h WHERE h.batch=p.batch)
             FROM local_history_targets p
             ORDER BY batch,work,edition,ns,norm,target_ns,target_norm",
        )?;
        let mut rows = stmt.query([])?;
        for expected in &self.0 {
            let row = rows.next()?.ok_or(DIFFERENT)?;
            let target: TagNamespace = row.get(5)?;
            let actual = Row {
                batch: row.get(0)?,
                work: row.get(1)?,
                edition: row.get(2)?,
                ns: row.get(3)?,
                norm: row.get(4)?,
                target: (target.as_str(), row.get(6)?),
            };
            if expected != &actual || !row.get::<_, bool>(7)? {
                return Err(DIFFERENT);
            }
        }
        if rows.next()?.is_some() {
            return Err(DIFFERENT);
        }
        Ok(())
    }
}
