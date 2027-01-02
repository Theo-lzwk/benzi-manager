//! 操作号在库内唯一，保留实际请求，不能以同号替换内容、作用域或调用者。
use super::{
    access::{Access, Result},
    digest, Connection, DbError,
};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
pub(super) struct Key<'a> {
    operation: &'a str,
    generation: u64,
    selection: String,
    work: i64,
    request: String,
}

pub(super) fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| DbError::InvalidArgument("阅读操作无效"))
}

impl<'a> Key<'a> {
    pub(super) fn new(
        access: &Access,
        operation: &'a str,
        work: i64,
        request: &impl Serialize,
    ) -> Result<Self> {
        if operation.is_empty()
            || operation.len() > 128
            || !operation
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(DbError::InvalidArgument("操作号无效"));
        }
        Ok(Self {
            operation,
            generation: access.identity.generation,
            selection: digest(&access.identity)?,
            work,
            request: encode(request)?,
        })
    }
    pub(super) fn replay(&self, c: &Connection) -> Result<bool> {
        let found:Option<bool>=c.query_row("SELECT generation=?2 AND selection=?3 AND work_id=?4 AND request=?5 FROM reading_receipts WHERE operation=?1",
        params![self.operation,self.generation,self.selection,self.work,self.request],|row|row.get(0)).optional()?;
        match found {
            Some(false) => Err(DbError::Conflict("操作号已用于其他请求")),
            _ => Ok(found.unwrap_or_default()),
        }
    }

    pub(super) fn issued(
        &self,
        c: &Connection,
        original: &str,
        current: &str,
        identity: &str,
    ) -> Result<bool> {
        Ok(c.prepare_cached("SELECT 1 FROM reading_receipts r, json_each(r.evidence,'$.prompts') p
          WHERE r.operation=? AND r.generation=? AND r.selection=? AND r.work_id=? AND r.result=? AND p.value=?")?
          .exists(params![original,self.generation,self.selection,self.work,current,identity])?)
    }

    pub(super) fn save(
        &self,
        c: &Connection,
        evidence: &str,
        result: &str,
        now: i64,
    ) -> Result<()> {
        c.execute("INSERT INTO reading_receipts(operation,generation,selection,work_id,request,evidence,result,created_at) VALUES (?,?,?,?,?,?,?,?)",
          params![self.operation,self.generation,self.selection,self.work,self.request,evidence,result,now])?;
        Ok(())
    }

    // 只复用仍能与本库当前完整状态逐项对应的成功回执。禁止仅凭同名标签或目标号判定命中。
    pub(super) fn completed(
        &self,
        c: &Connection,
        access: &Access,
        revision: &str,
        action: &str,
        current: &str,
    ) -> Result<bool> {
        let mut q=c.prepare_cached("SELECT evidence FROM reading_receipts WHERE work_id=? AND generation=? AND result=? AND json_extract(request,'$.action')=json_extract(?,'$')")?;
        let mut rows = q.query(params![self.work, self.generation, current, action])?;
        while let Some(row) = rows.next()? {
            let proof: String = row.get(0)?;
            let common = serde_json::from_str::<serde_json::Value>(&proof)
                .map_err(|_| DbError::MigrationHistory)?;
            if let Some(base) = common.get("base").and_then(|v| v.as_str()) {
                if revision == access.scope(base)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
