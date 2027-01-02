//! 阅读只在当前事务按原词查询。保留本地导入的全量索引用于批次，不重新读取旁作文件。
use super::*;
use crate::local_metadata::Inspection;

impl HistoryIndex {
    /// 仅升级时调用。以主键分页，避免在遍历原词索引的同时更新该索引。
    pub(crate) fn backfill(c: &Connection) -> Result<(), DbError> {
        let mut page = c.prepare(
            "SELECT batch,work,edition,ns,norm,raw FROM local_evidence
            WHERE (batch,work,edition,ns,norm)>(?1,?2,?3,?4,?5)
            ORDER BY batch,work,edition,ns,norm LIMIT 512",
        )?;
        let mut update = c.prepare(
            "UPDATE local_evidence SET raw_ns=?6,raw_norm=?7
             WHERE batch=?1 AND work=?2 AND edition=?3 AND ns=?4 AND norm=?5",
        )?;
        let mut cursor = (i64::MIN, i64::MIN, i64::MIN, String::new(), String::new());
        loop {
            let rows = page
                .query_map(
                    params![cursor.0, cursor.1, cursor.2, cursor.3, cursor.4],
                    |r| {
                        Ok((
                            (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?),
                            r.get::<_, String>(5)?,
                        ))
                    },
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if rows.is_empty() {
                return Ok(());
            }
            for (id, raw) in rows {
                let (source, word) = key(&raw);
                cursor = id;
                update.execute(params![
                    cursor.0, cursor.1, cursor.2, cursor.3, cursor.4, source, word
                ])?;
            }
        }
    }

    pub(crate) fn for_reading(inspection: &Inspection) -> Self {
        let terms = inspection
            .editions
            .iter()
            .filter(|e| matches!(e.status.as_str(), "ok" | "conflict"))
            .flat_map(|e| e.raw_tags.iter().map(|raw| key(raw)))
            .collect();
        Self {
            reading: Some(terms),
            ..Self::default()
        }
    }
}

// 必须先按分类、规范原词取证。只用同作的正式关联或本地待选验证目标，
// 不能用恰好同名的旁作标签或手改后已经转向别处的旧证据。
const LOOKUP: &str = "WITH hits AS MATERIALIZED (
    SELECT DISTINCT e.work,e.raw,e.ns,e.norm
    FROM local_evidence e INDEXED BY local_raw_key
    CROSS JOIN local_batches b CROSS JOIN editions d CROSS JOIN roots r
    WHERE e.raw_ns=?1 AND e.raw_norm=?2 AND e.active=1
      AND b.id=e.batch AND b.uid=(SELECT uid FROM local_options WHERE singleton=1)
      AND b.state NOT IN ('undone','partial_undo')
      AND e.parser=1 AND e.revision<>'' AND d.id=e.edition AND d.status='ok' AND d.work_id=e.work
      AND r.id=d.root_id AND r.enabled=1
      AND NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
      AND NOT EXISTS(SELECT 1 FROM local_history_targets p WHERE p.batch=e.batch AND p.work=e.work
        AND p.edition=e.edition AND p.ns=e.ns AND p.norm=e.norm
        AND (p.target_ns IS NOT CASE WHEN e.ns='' THEN json_extract(e.norm,'$[1][0]') ELSE e.ns END
          OR p.target_norm IS NOT CASE WHEN e.ns='' THEN json_extract(e.norm,'$[1][1]') ELSE e.norm END))
      AND NOT EXISTS(SELECT 1 FROM work_online_refs f WHERE f.work_id=e.work
        AND f.provider='eh' AND e.gallery IS NOT NULL AND f.external_id<>CAST(e.gallery AS TEXT))
)
SELECT h.raw,h.ns,h.norm,t.id,t.namespace,t.name
 FROM hits h CROSS JOIN work_tags w CROSS JOIN tags t WHERE w.work_id=h.work AND t.id=w.tag_id
 AND (h.ns='' OR h.ns=t.namespace)
UNION ALL
SELECT h.raw,h.ns,h.norm,t.id,t.namespace,t.name
 FROM hits h CROSS JOIN tag_suggestions s CROSS JOIN tags t
 WHERE s.work_id=h.work AND s.origin='local' AND s.state='pending'
   AND (h.ns='' OR h.ns=s.namespace) AND t.namespace=s.namespace AND t.name_norm=s.name_norm";

pub(super) fn lookup(c: &Connection, k: &Key) -> Result<Vec<TagId>, DbError> {
    let mut stmt = c.prepare_cached(LOOKUP)?;
    let mut rows = stmt.query(params![k.0, k.1])?;
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let raw: String = row.get(0)?;
        if &key(&raw) != k {
            return Err(DbError::MigrationHistory);
        }
        let ns: String = row.get(1)?;
        let norm: String = row.get(2)?;
        let target = if ns.is_empty() {
            let (original, target): (String, Option<Key>) =
                serde_json::from_str(&norm).map_err(|_| DbError::MigrationHistory)?;
            if original != raw {
                return Err(DbError::MigrationHistory);
            }
            let Some(target) = target else { continue };
            target
        } else {
            (ns, norm)
        };
        if label(row.get(4)?, &row.get::<_, String>(5)?) == target {
            ids.insert(row.get::<_, TagId>(3)?);
        }
    }
    Ok(ids.into_iter().collect())
}

#[test]
fn reading_lookup_seeks_raw_keys_and_never_scans_tag_or_evidence_tables() {
    let dir = tempfile::tempdir().unwrap();
    let db = LibraryDb::open(dir.path()).unwrap();
    db.read(|c| {
        let mut stmt = c.prepare(&format!("EXPLAIN QUERY PLAN {LOOKUP}"))?;
        let plan = stmt
            .query_map(["artist", "synthetic"], |r| r.get::<_, String>(3))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(
            plan.iter().any(|line| line
                .contains("SEARCH e USING INDEX local_raw_key (raw_ns=? AND raw_norm=?)")),
            "{plan:?}"
        );
        for line in &plan {
            if line.starts_with("SCAN ") {
                assert!(line.starts_with("SCAN h"), "{plan:?}");
            }
        }
        Ok(())
    })
    .unwrap();
}
