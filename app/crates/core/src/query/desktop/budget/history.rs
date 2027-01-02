//! 只预估桌面读快照中 HistoryIndex::load/build 的峰值，不改变证据和目标选择。
use super::{exceeded, Budget};
use crate::{
    db::repo::{suggestions::comparison_key, tags::TagNamespace},
    error::DbError,
    local_metadata::mapping::{self, Key},
};
use rusqlite::Connection;
use std::collections::BTreeMap;

// 与 vocabulary::load_history 同一范围。有效性决定是否复制，失效记录仍先进入原词表。
// 用已有索引让相同原词相邻。分组时重算真实键，旧列不一致最多多算，不漏算。
const HISTORY: &str = "SELECT e.raw,e.ns,e.norm,octet_length(e.raw),
    octet_length(e.ns)+octet_length(e.norm),
    e.parser=1 AND e.revision<>'' AND d.status='ok' AND d.work_id=e.work AND r.enabled=1
    AND b.state NOT IN ('undone','partial_undo') AND NOT EXISTS(
        SELECT 1 FROM work_online_refs f WHERE f.work_id=e.work AND f.provider='eh'
        AND e.gallery IS NOT NULL AND f.external_id<>CAST(e.gallery AS TEXT))
    FROM local_evidence e INDEXED BY local_raw_key CROSS JOIN local_batches b
    LEFT JOIN editions d ON d.id=e.edition LEFT JOIN roots r ON r.id=d.root_id
    WHERE e.active=1 AND b.id=e.batch AND b.uid=(SELECT uid FROM local_options WHERE singleton=1)
      AND NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=e.batch)
    ORDER BY e.raw_ns,e.raw_norm";

#[derive(Default)]
struct Matches {
    ids: usize,
    last_group: usize,
}

// 64 位 History 为 104 B。每行留两槽及三个独立字符串的分配开销。
// 首行另留两槽（Vec 起步四槽），并计入所属树节点和容器。
const ROW: usize = 256;
const FIRST_ROW: usize = 640;

impl Budget {
    fn copies(&mut self, count: usize, bytes: usize) -> Result<(), DbError> {
        self.charge(count.checked_mul(bytes).ok_or_else(exceeded)?)
    }

    // 计量只持有正式标签计数、前一原词键和当前一行，不建立第二份历史。
    // 在取出字符串前按单行长度为 NFKC、大小写转换和 JSON 解码临时副本留余量。
    // 该峰值与后续真正构建不同时发生，不把每行临时开销累加到全库。
    fn scratch(&self, peak: &mut usize, input: usize, target: usize) -> Result<(), DbError> {
        let mut temp = *self;
        temp.copies(64, input)?;
        temp.copies(6, target)?;
        *peak = (*peak).max(temp.used);
        Ok(())
    }

    // 正式名按 name_norm 唯一，但同分类的多个 ID 可能有相同的解析键。
    // reserve_mappings 在此之前已按每个 ID 留出标签表的树节点、名称和向量空间。
    // 统计仅保留每键两个整数，加载正式表前即释放。另按实际容量计规范化后的键。
    fn labels(
        &mut self,
        peak: &mut usize,
        c: &Connection,
        stopping: &impl Fn() -> bool,
    ) -> Result<BTreeMap<Key, Matches>, DbError> {
        let mut labels = BTreeMap::<Key, Matches>::new();
        let mut stmt = c.prepare_cached("SELECT namespace,name,octet_length(name) FROM tags")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if stopping() {
                return Err(DbError::Closed);
            }
            self.scratch(peak, row.get(2)?, 0)?;
            let ns: TagNamespace = row.get(0)?;
            let name = comparison_key(ns, &row.get::<_, String>(1)?);
            self.charge(name.capacity())?;
            let item = labels.entry((ns.as_str().to_owned(), name)).or_default();
            item.ids = item.ids.checked_add(1).ok_or_else(exceeded)?;
        }
        Ok(labels)
    }

    pub(super) fn reserve_history(
        &mut self,
        c: &Connection,
        stopping: &impl Fn() -> bool,
    ) -> Result<(), DbError> {
        let mut stmt = c.prepare_cached(HISTORY)?;
        if !stmt.exists([])? {
            return Ok(());
        }
        // 小表的首个树节点也会一次分配整块空间（原词表、标签表和结果外层）。
        self.charge(4096)?;
        let mut peak = self.used;
        let mut labels = self.labels(&mut peak, c, stopping)?;
        let counters = *self;
        let mut group = 0usize;
        let mut previous = None;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            if stopping() {
                return Err(DbError::Closed);
            }
            // 原表持有一份原词和一份 History。观察型 JSON 的长度也覆盖解码后的目标。
            let raw_len: usize = row.get(3)?;
            let target_len = row.get(4)?;
            counters.scratch(&mut peak, raw_len, target_len)?;
            self.charge(ROW)?;
            self.copies(2, raw_len)?;
            self.charge(target_len)?;
            let key = mapping::key(&row.get::<_, String>(0)?);
            if previous.as_ref() != Some(&key) {
                group = group.checked_add(1).ok_or_else(exceeded)?;
                // 原词表 Entry 及结果表外层键。计入规范化可能增大的实际长度。
                self.charge(FIRST_ROW + 192)?;
                self.copies(2, key.0.capacity())?;
                self.copies(2, key.1.capacity())?;
                previous = Some(key);
            }
            let mut target: Key = (row.get(1)?, row.get(2)?);
            if target.0.is_empty() {
                let (_, decoded): (String, Option<Key>) =
                    serde_json::from_str(&target.1).map_err(|_| DbError::MigrationHistory)?;
                target = decoded.unwrap_or_default();
            }
            if target.0.is_empty() || !row.get::<_, Option<bool>>(5)?.unwrap_or(false) {
                continue;
            }
            let Some(matches) = labels.get_mut(&target) else {
                continue;
            };
            // 复核作品关联在 targets() 中更晚才发生，不能按已关联 ID 缩小这里的副本数。
            if matches.last_group != group {
                self.copies(matches.ids, FIRST_ROW)?;
                matches.last_group = group;
            }
            self.copies(matches.ids, ROW)?;
            self.copies(matches.ids, raw_len)?;
            self.copies(matches.ids, target.0.len())?;
            self.copies(matches.ids, target.1.len())?;
        }
        self.used = self.used.max(peak);
        Ok(())
    }
}

#[test]
fn copying_checks_multiplication_and_the_remaining_budget_before_charging() {
    let mut b = Budget::limited(usize::MAX);
    assert!(b.copies(usize::MAX / ROW + 1, ROW).is_err());
    assert_eq!(b.used(), 0);
    b.charge(usize::MAX - ROW).unwrap();
    assert!(b.copies(2, ROW).is_err());
    b.copies(1, ROW).unwrap();
    assert_eq!(b.used(), usize::MAX);
}
