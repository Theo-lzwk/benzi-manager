//! 作品附带元数据。预览只读，写入与撤销由单库短事务提交。
mod ledger;
mod worker;

use crate::{
    db::{
        repo::{jobs, RootId, WorkId},
        LibraryDb,
    },
    error::DbError,
    jobs::now_ms,
    local_metadata::{self, Mode, Preview, Rules},
    online::Dictionary,
};
pub use discovery::{
    discover, discover_cancellable, execute, folders, preview, recalculate, start, Discovery,
    Selection, Snapshot,
};
pub use ledger::undo;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
pub use worker::run;

type Result<T> = std::result::Result<T, DbError>;
const STALE: DbError = DbError::Conflict("资料库、范围、规则或预览已变化，请刷新重试");
const INVALID: DbError = DbError::InvalidArgument("当前批次不能执行此操作");
const PARSER: i64 = 1;

macro_rules! dto {
 ($(#[$a:meta])* $name:ident {$($key:ident : $ty:ty),* $(,)?}) => {
 $(#[$a])*
 #[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
 #[serde(rename_all="camelCase")]
 pub struct $name {$(pub $key:$ty),*}
 };
}
mod discovery;

dto! {
 /// 作品数、有效版本数、各类标签计数和失败作品数。
 #[derive(Default)]
 Counts{checked:i64,valid:i64,existing:i64,blocked:i64,pending:i64,added:i64,conflicts:i64,failed:i64,skipped:i64}
}
dto! {
 /// 仅含本库的批次状态。
 Batch{id:i64,state:String,scope:String,created_at:i64,total:i64,counts:Counts}
}
dto! {
 /// 当前规则和最近批次。
 Status{library_uid:String,enabled:bool,on_scan:bool,rules:Rules,auto_confirmed:bool,batches:Vec<Batch>,revision:i64,cancellable_batch_ids:Vec<i64>}
}
dto! {
 /// 包含只读凭据的样本，按作品统计。
 Sample{token:String,total:i64,works:Vec<Preview>,counts:Counts}
}
dto! {
 /// 仅对本批新增的关系与建议计数。
 #[derive(Default)]
 Undo{removable:i64,protected:i64}
}

fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|_| DbError::InvalidArgument("本地补标参数错误"))
}
fn decode<T: DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|_| DbError::MigrationHistory)
}
fn digest(data: &impl Serialize) -> Result<String> {
    Ok(format!(
        "{:032x}",
        twox_hash::xxhash3_128::Hasher::oneshot(encode(data)?.as_bytes())
    ))
}

#[derive(Clone)]
struct Options {
    uid: String,
    enabled: bool,
    on_scan: bool,
    confirmed: bool,
    rules: Rules,
    revision: i64,
}
impl Options {
    fn checked(&self, uid: &str) -> Result<()> {
        if self.uid != uid {
            return Err(STALE);
        }
        Ok(())
    }
}
pub(crate) fn reading_rules(c: &Connection) -> Result<Option<Rules>> {
    let options = options(c)?;
    Ok(options.enabled.then_some(options.rules))
}
fn options(c: &Connection) -> Result<Options> {
    let (uid, enabled, on_scan, confirmed, raw, revision) = c.query_row("SELECT uid,enabled,on_scan,auto_confirmed,rules,revision FROM local_options WHERE singleton=1", [], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Option<String>>(4)?, r.get(5)?))
    })?;
    Ok(Options {
        uid,
        enabled,
        on_scan,
        confirmed,
        rules: raw.as_deref().map(decode).transpose()?.unwrap_or_default(),
        revision,
    })
}

/// 读取本库状态。未结束的批次始终可见。
pub fn status(db: &LibraryDb) -> Result<Status> {
    db.read(|c| {
        let view = c.unchecked_transaction()?;
        let o = options(&view)?;
        let mut stmt = view.prepare(
            "SELECT id,state,scope,created_at,total,counts FROM local_batches
 WHERE uid=?1 AND (state IN ('queued','running','paused','partial')
 OR (state IN ('completed','cancelled') AND EXISTS(SELECT 1 FROM local_changes WHERE batch=local_batches.id))
 OR id IN (SELECT id FROM local_batches ORDER BY id DESC LIMIT 100)) ORDER BY id DESC",
        )?;
        let mut rows = stmt.query([&o.uid])?;
        let mut batches = vec![];
        while let Some(r) = rows.next()? {
            batches.push(Batch {
                id: r.get(0)?,
                state: r.get(1)?,
                scope: r.get(2)?,
                created_at: r.get(3)?,
                total: r.get(4)?,
                counts: decode(&r.get::<_, String>(5)?)?,
            });
        }
        Ok(Status {
            revision:o.revision,
            cancellable_batch_ids:cancellable(&view,&o.uid)?,
            library_uid: o.uid,
            enabled: o.enabled,
            on_scan: o.on_scan,
            rules: o.rules,
            auto_confirmed: o.confirmed,
            batches,
        })
    })
}

pub(crate) fn cancellable(c: &Connection, uid: &str) -> Result<Vec<i64>> {
    let mut stmt=c.prepare_cached("SELECT id FROM local_batches WHERE uid=?1 AND state IN ('queued','running','paused','partial') ORDER BY id")?;
    let ids = stmt.query_map([uid], |r| r.get(0))?;
    Ok(ids.collect::<rusqlite::Result<_>>()?)
}

/// 编辑时已查看的版本和明确同意终止的批次。
#[derive(Default)]
pub struct Confirmation {
    pub revision: Option<i64>,
    pub cancel_batch_ids: Vec<i64>,
}

impl Confirmation {
    pub(crate) fn check(&self, c: &Connection, uid: &str) -> Result<()> {
        let revision = options_revision(c)?;
        if self.revision.is_some_and(|v| v != revision)
            || self.cancel_batch_ids != cancellable(c, uid)?
        {
            return Err(STALE);
        }
        Ok(())
    }
}

pub(crate) fn options_revision(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT revision FROM local_options WHERE singleton=1",
        [],
        |r| r.get(0),
    )?)
}

/// 首次启用自动规则必须单独确认。改动会停止旧规则的未完成项，已提交项仍可撤销。
pub fn save(
    db: &LibraryDb,
    uid: &str,
    enabled: bool,
    on_scan: bool,
    rules: Rules,
    confirm_auto: bool,
) -> Result<Status> {
    save_confirmed(db, uid, enabled, on_scan, rules, confirm_auto, None)
}

/// 通过 IPC 保存时必须在写事务内复核确认过的批次。
pub fn save_confirmed(
    db: &LibraryDb,
    uid: &str,
    enabled: bool,
    on_scan: bool,
    rules: Rules,
    confirm_auto: bool,
    confirmation: Option<Confirmation>,
) -> Result<Status> {
    let uid = uid.to_owned();
    db.write(move |tx| {
        let old = options(tx)?;
        old.checked(&uid)?;
        if let Some(confirmation)=confirmation {confirmation.check(tx,&uid)?;}
        let auto = [rules.author, rules.circle, rules.ip, rules.character, rules.language, rules.content, rules.attribute].contains(&Mode::Auto);
        if auto && !old.confirmed && !confirm_auto {
            return Err(DbError::InvalidArgument("首次自动采纳须单独确认"));
        }
        if (enabled, on_scan, &rules) == (old.enabled, old.on_scan, &old.rules) {
            return Ok(());
        }
        tx.execute(
            "UPDATE local_options SET enabled=?1,on_scan=?2,rules=?3,auto_confirmed=?4,revision=revision+1,
 watermark=CASE WHEN ?1 AND ?2 AND NOT (enabled AND on_scan) THEN coalesce((SELECT max(id) FROM editions),0) ELSE watermark END
 WHERE uid=?5",
            params![enabled, on_scan, encode(&rules)?, old.confirmed || auto, uid],
        )?;
        tx.execute("UPDATE local_batches SET state='cancelled' WHERE uid=?1 AND state IN ('queued','running','paused','partial')", [uid])?;
        Ok(())
    })?;
    status(db)
}

impl Counts {
    pub(crate) fn add(&mut self, x: &Self) {
        self.checked += x.checked;
        self.valid += x.valid;
        self.existing += x.existing;
        self.blocked += x.blocked;
        self.pending += x.pending;
        self.added += x.added;
        self.conflicts += x.conflicts;
        self.failed += x.failed;
        self.skipped += x.skipped;
    }
    fn summarize(p: &Preview) -> Self {
        let mut c = Counts {
            checked: 1,
            ..Self::default()
        };
        for e in &p.editions {
            match e.status.as_str() {
                "ok" => c.valid += 1,
                "failed" => c.failed = 1,
                "conflict" => c.conflicts = 1,
                _ => {}
            }
        }
        for d in &p.tags {
            match d.action.as_str() {
                "auto" => c.added += 1,
                "pending" => c.pending += 1,
                "existing" | "suggested" => c.existing += 1,
                "blocked" => c.blocked += 1,
                "conflict" => c.conflicts = 1,
                _ => {}
            }
        }
        c.skipped = i64::from(c.added + c.pending + c.existing == 0 && c.failed + c.conflicts == 0);
        c
    }
}

fn create(tx: &Transaction<'_>, o: &Options, root: Option<i64>, scope: &str) -> Result<i64> {
    let id = tx.query_row(
        "INSERT INTO local_batches(uid,revision,rules,root_id,scope,state,created_at,counts) VALUES(?1,?2,?3,?4,?5,'queued',?6,?7) RETURNING id",
        params![o.uid, o.revision, encode(&o.rules)?, root, scope, now_ms(), encode(&Counts::default())?],
        |r| r.get(0),
    )?;
    enqueue(tx, &o.uid, id)?;
    Ok(id)
}
fn finalize_scope(tx: &Transaction<'_>, id: i64) -> Result<()> {
    tx.execute("UPDATE local_batches SET total=(SELECT count(*) FROM local_items WHERE batch=?1) WHERE id=?1", [id])?;
    Ok(())
}
fn enqueue(tx: &Transaction<'_>, uid: &str, id: i64) -> Result<()> {
    let job = jobs::enqueue(
        tx,
        &jobs::NewJob {
            kind: jobs::JobKind::LocalImport,
            priority: 3,
            resource: jobs::JobResource::Cpu,
            target: None,
            dedupe_key: None,
            payload: Some(serde_json::json!({"uid":uid,"batch":id})),
            max_attempts: 3,
            not_before: None,
        },
        now_ms(),
    )?;
    tx.execute(
        "UPDATE local_batches SET job_id=?2 WHERE id=?1",
        params![id, job],
    )?;
    Ok(())
}

/// 扫描只登记后台检查，文件读取和列表展开均推迟到作业中。
pub(crate) fn scanned(tx: &Transaction<'_>, root: RootId, subtree: Option<&str>) -> Result<()> {
    let o = options(tx)?;
    if !o.enabled || !o.on_scan {
        return Ok(());
    }
    // 目录监视器会连续派发子树检查。只向尚未领取的作业合并，运行期间至多保留一条后续作业。
    let old: Option<i64> = tx
        .query_row(
            "SELECT b.id FROM local_batches b JOIN jobs j ON j.id=b.job_id
         WHERE b.uid=?1 AND b.revision=?2 AND b.root_id=?3 AND b.scope='scan'
           AND b.state='queued' AND b.total=0 AND j.state='queued' AND j.kind='local_import'
         ORDER BY b.id DESC LIMIT 1",
            params![o.uid, o.revision, root],
            |r| r.get(0),
        )
        .optional()?;
    let id = match old {
        Some(id) => id,
        None => create(tx, &o, Some(root.0), "scan")?,
    };
    let dir = subtree.unwrap_or("");
    tx.execute(
        "INSERT OR IGNORE INTO local_scopes(batch,dir) VALUES(?1,?2)",
        params![id, dir],
    )?;
    Ok(())
}

/// 暂停、继续、取消或重试。暂停及取消保留已提交结果。
pub fn control(db: &LibraryDb, uid: &str, batch_id: i64, action: &str) -> Result<()> {
    let (uid, action) = (uid.to_owned(), action.to_owned());
    db.write(move |tx| {
        let o = options(tx)?;
        o.checked(&uid)?;
        let state: String = tx
            .query_row("SELECT state FROM local_batches WHERE uid=?1 AND id=?2 AND revision=?3
              AND NOT EXISTS(SELECT 1 FROM local_history h WHERE h.batch=?2)", params![uid, batch_id, o.revision], |r| r.get(0))
            .optional()?
            .ok_or(INVALID)?;
        let next = match (action.as_str(), state.as_str()) {
            ("pause", "queued" | "running") => "paused",
            ("cancel", "paused" | "queued" | "running") => "cancelled",
            ("resume", "paused") => "queued",
            ("retry", "partial") => {
                // 已有副作用的部分失败项，在重新入队及暂停期间也要保留累计增量。
                tx.execute("UPDATE local_items SET state='queued',reason=NULL,
                     stamp=CASE WHEN (SELECT json_type(rules,'$.selection') FROM local_batches WHERE id=?1) IS NOT NULL OR reason='conflict' THEN stamp END,
                     counts=json_set(?2,'$.added',json_extract(counts,'$.added'),'$.pending',json_extract(counts,'$.pending'))
                     WHERE batch=?1 AND state='failed'", params![batch_id,encode(&Counts::default())?])?;
                let mut stmt = tx.prepare("SELECT counts FROM local_items WHERE batch=?1 AND counts IS NOT NULL")?;
                let mut sum = Counts::default();
                for row in stmt.query_map([batch_id], |r| r.get::<_, String>(0))? {
                    sum.add(&decode(&row?)?);
                }
                tx.execute("UPDATE local_batches SET counts=?2 WHERE id=?1", params![batch_id, encode(&sum)?])?;
                "queued"
            }
            _ => return Err(INVALID),
        };
        tx.execute("UPDATE local_batches SET state=?2 WHERE id=?1", params![batch_id, next])?;
        if next == "queued" {
            enqueue(tx, &uid, batch_id)?
        }
        Ok(())
    })
}
