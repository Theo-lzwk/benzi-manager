//! 每库只为可重建索引和其构建工作集预留估算额度。不会按作品数或词数截取前半份结果。
use crate::{
    db::repo::{tag_aliases::Aliases, WorkId},
    error::DbError,
};
use rusqlite::Connection;

mod history;
mod protection;

pub(super) use protection::Prepared;

const LIMIT: usize = 512 << 20;
pub(super) const EXCEEDED: &str =
    "自带标签检索超出内存预算。请改用 title: 等限定词，或在设置中关闭「启用本地元数据」后重试。减少来源后可重开本库重建。";

pub(super) fn exceeded() -> DbError {
    DbError::Conflict(EXCEEDED)
}

pub(super) fn is_exceeded(cause: &DbError) -> bool {
    matches!(cause, DbError::Conflict(EXCEEDED))
}

#[derive(Clone, Copy)]
pub(super) struct Budget {
    limit: usize,
    used: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            limit: LIMIT,
            used: 0,
        }
    }
}

impl Budget {
    #[cfg(test)]
    pub(super) fn limited(limit: usize) -> Self {
        Self { limit, used: 0 }
    }

    pub(super) fn used(&self) -> usize {
        self.used
    }

    pub(super) fn reset(&mut self) {
        self.used = 0;
    }

    pub(super) fn charge(&mut self, bytes: usize) -> Result<(), DbError> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|n| *n <= self.limit)
            .ok_or_else(exceeded)?;
        Ok(())
    }

    pub(super) fn release(&mut self, bytes: usize) {
        self.used = self.used.saturating_sub(bytes);
    }

    // 只在需要构建本库自带词字段时估算已有解析器的临时表。包括正式名、别名、
    // 译名/对照、已保存历史和否决。固定项估算容器、树节点与键，字节项覆盖
    // 归一化、复制和多张表同时在用。total 使用浮点累加，避免 SQLite 整数加总溢出。
    // Resolver 的每条有效旧称各保留 t.name。拒绝等保护由 prepare_protection 按真实键计入，
    // max 仅为单行处理保留临时空间，不按最长名字乘整个库。
    pub(super) fn reserve_mappings(
        &mut self,
        c: &Connection,
        stopping: &impl Fn() -> bool,
    ) -> Result<(Aliases, Prepared), DbError> {
        let bytes: f64 = c.prepare_cached(
            "SELECT total(cost) FROM (
                SELECT total(384+6*octet_length(name)) cost FROM tags
                UNION ALL SELECT total(512+6*(octet_length(pattern)+coalesce(octet_length(name),0))) FROM tag_aliases
                UNION ALL SELECT total(384+5*(octet_length(namespace)+octet_length(raw))) FROM online_tags
                UNION ALL SELECT total(192+3*(octet_length(namespace)+octet_length(raw))) FROM online_tag_prefs
                UNION ALL SELECT total(512+4*(octet_length(key)+octet_length(value))) FROM settings
                    WHERE key GLOB 'local.mapping.*' OR key GLOB 'local.renamed.*'
                UNION ALL SELECT total(32+octet_length(t.name)) FROM settings s
                    JOIN tags t ON t.id=CAST(s.value AS INTEGER) WHERE s.key GLOB 'local.renamed.*'
                UNION ALL SELECT max(8*(octet_length(namespace)+octet_length(key))) FROM reading_block_keys
                UNION ALL SELECT max(8*(octet_length(namespace)+octet_length(key))) FROM reading_denials
                UNION ALL SELECT max(8*(octet_length(name)+coalesce(octet_length(online_alias),0)))
                    FROM tag_suggestions WHERE state='rejected'
            )"
        )?.query_row([], |r| r.get(0))?;
        self.charge(bytes as usize)?;
        self.reserve_history(c, stopping)?;
        self.prepare_protection(c, stopping)
    }

    // 与 previous_keys 的实际读取一致。活动记录在 HistoryIndex 和逐作历史中同时存在。
    // 旧目标按完整证据键连接，历史记录包括已撤销、归档和改名项。只对需保护的作品调用。
    pub(super) fn reserve_prior(&mut self, c: &Connection, work: WorkId) -> Result<(), DbError> {
        let bytes: f64 = c
            .prepare_cached(
                "SELECT total(640+5*(octet_length(e.raw)+octet_length(e.ns)+octet_length(e.norm)
                +coalesce(octet_length(t.target_ns),0)+coalesce(octet_length(t.target_norm),0)))
             FROM local_evidence e LEFT JOIN local_history_targets t
               ON t.batch=e.batch AND t.work=e.work AND t.edition=e.edition
                 AND t.ns=e.ns AND t.norm=e.norm
             WHERE e.work=?1",
            )?
            .query_row([work], |r| r.get(0))?;
        self.charge(bytes as usize)
    }
}

#[test]
fn exact_boundary_and_overflow() {
    let mut b = Budget::limited(20);
    b.charge(13).unwrap();
    b.charge(7).unwrap();
    assert!(b.charge(1).is_err());
    assert!(b.charge(usize::MAX).is_err());
    b.release(10);
    b.charge(10).unwrap();
    assert_eq!(b.used(), 20);
}
