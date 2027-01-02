//! 回收、清理失联和移除根都会留下合法的历史主键。序号只能排除未来编号，
//! 不能证明已删除版本属于哪一侧。没有归属的历史不参与任何副本，只在原件中追溯。
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Archive {
    pub batches: Ids,
    pub items: BTreeSet<(i64, i64)>,
    pub affected: BTreeSet<(i64, i64)>,
    // 失联重联保留作品和版本编号，但可能改变所属根。旧范围不能继续授权。
    pub detached: Ids,
    current_roots: BTreeMap<(i64, i64), Ids>,
    relocated: u64,
    roots: Ids,
    works: Ids,
    editions: Ids,
    evidence: u64,
    changes: u64,
    markers: u64,
    // 记录裁剪前实际提供保护的作品与规范键，不把原词或旧版本 ID 写到另一边。
    protected: BTreeMap<i64, BTreeMap<String, BTreeSet<String>>>,
}

fn high_water(db: &Connection, name: &str) -> Result<i64> {
    Ok(db.query_row(
        "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name=?1),0)",
        [name],
        |r| r.get(0),
    )?)
}

fn check_missing(id: i64, high: i64) -> Result<()> {
    if id <= 0 || id > high {
        Err(INVALID)
    } else {
        Ok(())
    }
}

impl Archive {
    pub(super) fn inspect(src: &Connection, copying: bool) -> Result<Self> {
        let mut archive = Self::default();
        let highest_root = high_water(src, "roots")?;
        let highest_work = high_water(src, "works")?;
        let highest_edition = high_water(src, "editions")?;
        let mut moved = src.prepare(
            "SELECT e.batch,count(*) FROM local_evidence e
             JOIN local_batches b ON b.id=e.batch
             JOIN editions d ON d.id=e.edition AND d.work_id=e.work
             WHERE b.root_id<>d.root_id GROUP BY e.batch",
        )?;
        let mut rows = moved.query([])?;
        while let Some(r) = rows.next()? {
            archive.detached.insert(r.get(0)?);
            archive.relocated += r.get::<_, u64>(1)?;
        }
        let mut missing = src.prepare(
            "SELECT b.id,b.root_id FROM local_batches b LEFT JOIN roots r ON r.id=b.root_id
             WHERE b.root_id IS NOT NULL AND r.id IS NULL",
        )?;
        let mut rows = missing.query([])?;
        while let Some(r) = rows.next()? {
            let root = r.get(1)?;
            check_missing(root, highest_root)?;
            archive.roots.insert(root);
            let batch = r.get(0)?;
            if !archive.detached.contains(&batch) {
                archive.batches.insert(batch);
            }
        }
        let mut markers = src.prepare(
            "SELECT key FROM settings WHERE key GLOB 'index.pending.*' OR key GLOB 'index.restore.*'",
        )?;
        for key in markers.query_map([], |r| r.get::<_, String>(0))? {
            let key = key?;
            let pending = key.starts_with("index.pending.");
            let value = key
                .strip_prefix("index.pending.")
                .or_else(|| key.strip_prefix("index.restore."))
                .ok_or(INVALID)?;
            let id = value.parse::<i64>().map_err(|_| INVALID)?;
            if id.to_string() != value {
                return Err(INVALID);
            }
            if !src
                .prepare_cached("SELECT 1 FROM roots WHERE id=?1")?
                .exists([id])?
            {
                check_missing(id, highest_root)?;
                archive.roots.insert(id);
                archive.markers += 1;
            } else if pending && !copying {
                return Err(DbError::Conflict("请先处理待决的索引副本恢复"));
            }
        }
        let mut items = src.prepare(
            "SELECT i.batch,i.work,w.id IS NULL,b.total,
                 (SELECT count(*) FROM local_changes x WHERE x.batch=i.batch AND x.work=i.work)
             FROM local_items i JOIN local_batches b ON b.id=i.batch
             LEFT JOIN works w ON w.id=i.work
             WHERE NOT EXISTS(SELECT 1 FROM editions d WHERE d.work_id=i.work
                AND (b.root_id IS NULL OR d.root_id=b.root_id))
             AND NOT EXISTS(SELECT 1 FROM local_evidence e JOIN editions d
                ON d.id=e.edition AND d.work_id=e.work WHERE e.batch=i.batch AND e.work=i.work)",
        )?;
        let mut rows = items.query([])?;
        let mut dropped = BTreeMap::<i64, u64>::new();
        while let Some(r) = rows.next()? {
            let (batch, work) = (r.get(0)?, r.get(1)?);
            if r.get::<_, bool>(2)? {
                check_missing(work, highest_work)?;
                archive.works.insert(work);
            }
            archive.items.insert((batch, work));
            archive.changes += r.get::<_, u64>(4)?;
            let count = dropped.entry(batch).or_default();
            *count += 1;
            if *count == r.get::<_, u64>(3)? {
                archive.batches.insert(batch);
            }
        }
        // 同批可能同时含有未迁移、重联和已删除的版本。整批只读，任一现存版本都作为
        // 该作品可留在对应根的依据。裁剪前固化其他批次从这些证据获得的撤销保护。
        let mut evidence = src.prepare(
            "SELECT e.edition,e.work,e.ns,e.norm,e.active,e.batch,d.root_id
             FROM local_evidence e LEFT JOIN editions d ON d.id=e.edition
             WHERE d.id IS NULL OR e.batch IN (SELECT value FROM json_each(?))",
        )?;
        let mut rows = evidence.query([encode(&archive.detached)?])?;
        while let Some(r) = rows.next()? {
            let key = (r.get(5)?, r.get(1)?);
            archive.affected.insert(key);
            if let Some(root) = r.get::<_, Option<i64>>(6)? {
                archive.current_roots.entry(key).or_default().insert(root);
            } else {
                let edition = r.get(0)?;
                check_missing(edition, highest_edition)?;
                archive.editions.insert(edition);
                archive.evidence += 1;
            }
            if r.get::<_, i64>(4)? != 1 {
                continue;
            }
            let mut ns: String = r.get(2)?;
            let mut norm: String = r.get(3)?;
            if ns.is_empty() {
                let (_, target): (String, Option<(String, String)>) = decode(&norm)?;
                let Some(key) = target else {
                    continue;
                };
                (ns, norm) = key;
            }
            archive
                .protected
                .entry(r.get(1)?)
                .or_default()
                .entry(ns)
                .or_default()
                .insert(norm);
        }
        Ok(archive)
    }

    pub(super) fn owns_item(
        &self,
        key: (i64, i64),
        root: Option<i64>,
        dest: &Destination<'_>,
    ) -> bool {
        if self.items.contains(&key) {
            return false;
        }
        match self.current_roots.get(&key) {
            Some(roots) => roots.iter().any(|r| dest.owns_root(*r)),
            None => root.is_none_or(|r| dest.owns_root(r)),
        }
    }

    pub(super) fn protects(&self, work: i64, ns: &str, norm: &str) -> bool {
        self.protected
            .get(&work)
            .and_then(|labels| labels.get(ns))
            .is_some_and(|names| names.contains(norm))
    }

    pub(super) fn count(&self) -> u64 {
        (self.batches.len() + self.items.len()) as u64 + self.evidence + self.changes + self.markers
    }

    pub(super) fn impacts(&self, original: &str) -> Vec<Impact> {
        let mut impacts: Vec<_> = [
            ("已移除的根目录编号", self.roots.len() as u64),
            ("已删除的作品编号", self.works.len() as u64),
            ("已清理的版本编号", self.editions.len() as u64),
            ("失去全部归属的补标批次", self.batches.len() as u64),
            ("没有同根作品可对应的补标项", self.items.len() as u64),
            ("版本已清理的来源证据", self.evidence),
            ("没有对应作品或范围的历史增量", self.changes),
            ("已移除根的索引恢复标记", self.markers),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(label, count)| Impact {
            label: format!("{label}，仅保留在{original}中"),
            count,
            side: None,
        })
        .collect();
        if !self.detached.is_empty() {
            impacts.push(Impact {
                label: "版本所在根已改变，来源证据随当前版本保留".into(),
                count: self.relocated,
                side: None,
            });
            impacts.push(Impact {
                label: format!(
                    "换根批次按现有作品封存，禁止学习、重试和撤销，原处理范围仅留在{original}中"
                ),
                count: self.detached.len() as u64,
                side: None,
            });
        }
        impacts
    }
}
