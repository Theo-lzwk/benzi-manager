//! 拆分与备份还原共用一个切换点。窗口锁只用于签发意图，数据库和服务不在锁内等待。
//! 消费时仅有启动进程持有数据目录独占锁，未建立工作队列或业务连接。
use crate::{
    error::{database, error, io},
    paths,
    registry::{self, recovery, Registry},
};
use benzi_core::{
    db::{
        partition::{self, Binding, Candidate, Decision, Preview},
        registration::{self, Inspection},
    },
    error::ErrorCode,
    volumes::VolumeProbe,
};
use benzi_ipc::IpcError;
pub(crate) use benzi_ipc::PartitionStatus as Status;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) mod barrier;
pub(crate) mod commands;
mod files;
pub(crate) mod restore;
pub(crate) use files::preflight;
#[cfg(test)]
pub(crate) mod tests;

type Result<T> = std::result::Result<T, IpcError>;
pub(crate) const JOURNAL: &str = "partition.json";
pub(crate) const OPERATIONS: &str = "partition-operations";

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(error(ErrorCode::InvalidArgument).with_detail("请填写有效的资料库名称"));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Plan {
    Split {
        preview: Box<Preview>,
        decisions: Vec<Decision>,
        name: String,
    },
    Restore(Box<restore::Restore>),
}

impl Plan {
    fn id(&self) -> &str {
        match self {
            Self::Split { preview, .. } => &preview.details().operation_id,
            Self::Restore(plan) => &plan.operation_id,
        }
    }

    fn source(&self) -> Option<&Binding> {
        match self {
            Self::Split { preview, .. } => Some(&preview.details().source),
            Self::Restore(plan) => plan.source.as_ref(),
        }
    }

    fn added_name(&self) -> Option<&str> {
        match self {
            Self::Split { name, .. } => Some(name),
            Self::Restore(plan) => plan.source.is_none().then_some(plan.name.as_str()),
        }
    }

    fn validate(&self, index: &Registry) -> Result<()> {
        if !valid_id(self.id()) {
            return Err(recovery("操作号无效"));
        }
        if let Some(binding) = self.source() {
            if *binding != index.binding(&binding.uid)? {
                return Err(recovery("操作已过期，请重新预览"));
            }
        }
        if let Some(name) = self.added_name() {
            check_name(name)?;
        }
        if let Self::Split {
            preview, decisions, ..
        } = self
        {
            preview.check_decisions(decisions).map_err(database)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Results {
    retained: Option<Candidate>,
    added: Option<Candidate>,
    snapshot: Option<Inspection>,
    snapshot_revision: Option<String>,
    assets: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Pending,
    Prepared,
    Staged,
    Installing,
    Verified,
    Published,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Operation {
    phase: Phase,
    legacy: bool,
    before: Registry,
    plan: Plan,
    results: Option<Results>,
}

#[derive(Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
enum Journal {
    Active(Box<Operation>),
    Finished(Status),
}

fn snapshot_dir(work: &Path, inspection: &Inspection) -> Result<PathBuf> {
    let id = inspection
        .snapshot_id
        .as_deref()
        .filter(|id| valid_id(id))
        .ok_or_else(|| recovery("快照编号错误"))?;
    let dir = work.join("registration-snapshots").join(id);
    paths::check_directory(&dir)?;
    Ok(dir)
}

pub(crate) fn snapshot_revision(work: &Path, inspection: &Inspection) -> Result<String> {
    let dir = snapshot_dir(work, inspection)?;
    let path = dir.join("library.db");
    benzi_core::db::check_database_files(&path).map_err(database)?;
    if fs::read_dir(dir).map_err(io)?.count() != 1 {
        return Err(recovery("回滚快照不是单文件"));
    }
    restore::revision(&path)
}

fn read(data: &Path) -> Result<Option<Journal>> {
    registry::load(&data.join(JOURNAL))
}

pub(crate) fn status(data: &Path) -> Result<Option<Status>> {
    Ok(read(data)?.map(|journal| match journal {
        Journal::Finished(out) => out,
        Journal::Active(op) => op.pending(),
    }))
}

// 只有用户明确请求重启后才落盘。两个预览之间的登记修改绝不能通过覆盖旧计划来解决。
pub(crate) fn schedule(data: &Path, index: &Registry, plan: &Plan) -> Result<Status> {
    if Registry::load(data)?.as_ref() != Some(index)
        || matches!(read(data)?, Some(Journal::Active(_)))
    {
        return Err(error(ErrorCode::Conflict));
    }
    index.require_idle(data)?;
    plan.validate(index)?;
    let parent = data.join(OPERATIONS);
    paths::check_directory(&parent)?;
    if parent.join(plan.id()).try_exists().map_err(io)? {
        return Err(error(ErrorCode::Conflict));
    }
    let mut op = Operation {
        phase: Phase::Pending,
        legacy: false,
        before: index.clone(),
        plan: plan.clone(),
        results: None,
    };
    if let Plan::Restore(plan) = &mut op.plan {
        plan.forget_input();
    }
    op.save(data)?;
    Ok(op.pending())
}

impl Operation {
    fn pending(&self) -> Status {
        Status {
            operation_id: self.plan.id().into(),
            phase: "pending".into(),
            message: "已安排重启，启动时将重新核验资料库".into(),
            source_uid: self.plan.source().map(|b| b.uid.clone()),
            new_uid: None,
        }
    }

    fn save(&self, data: &Path) -> Result<()> {
        registry::write(
            &data.join(JOURNAL),
            &Journal::Active(Box::new(self.clone())),
        )
    }

    fn advance(&mut self, data: &Path, phase: Phase) -> Result<()> {
        self.phase = phase;
        self.save(data)?;
        #[cfg(test)]
        crash(&format!("{phase:?}").to_lowercase());
        Ok(())
    }

    fn work(&self, data: &Path) -> PathBuf {
        data.join(OPERATIONS).join(self.plan.id())
    }

    fn outcome(&self) -> Result<&Results> {
        self.results
            .as_ref()
            .ok_or_else(|| recovery("缺少核验结果"))
    }

    fn after(&self) -> Result<Registry> {
        let out = self.outcome()?;
        let invalid = || recovery("操作与核验结果不符");
        if out.retained.as_ref().map(|c| &c.uid) != self.plan.source().map(|b| &b.uid)
            || out.snapshot.is_some() != out.retained.is_some()
            || out.snapshot_revision.is_some() != out.snapshot.is_some()
            || out.added.is_some() != self.plan.added_name().is_some()
        {
            return Err(invalid());
        }
        if let Plan::Split { preview, .. } = &self.plan {
            if out.added.as_ref().map(|c| &c.uid) != Some(&preview.details().moved.uid) {
                return Err(invalid());
            }
        }
        self.before.successor(
            self.plan.id(),
            out.retained
                .as_ref()
                .zip(out.snapshot.as_ref())
                .zip(out.snapshot_revision.as_ref())
                .map(|((candidate, snapshot), revision)| (candidate, snapshot, revision.as_str())),
            out.added.as_ref().zip(self.plan.added_name()),
        )
    }

    fn stage(&self, data: &Path, probe: &dyn VolumeProbe) -> Result<Results> {
        self.before.require_idle(data)?;
        let source = self
            .plan
            .source()
            .map(|binding| {
                let record = self
                    .before
                    .find(&binding.uid)
                    .ok_or_else(|| recovery("来源未登记"))?;
                self.before.require_online(record, data, probe)?;
                let dir = record.directory(data)?;
                let receipt = dir.join(crate::backup::PREFS);
                paths::check_file_destination(&receipt)?;
                if receipt.try_exists().map_err(io)? {
                    return Err(error(ErrorCode::Busy).with_detail("请先确认上次恢复的偏好"));
                }
                Ok(dir)
            })
            .transpose()?;
        let parent = data.join(OPERATIONS);
        paths::check_directory(&parent)?;
        fs::create_dir_all(&parent).map_err(io)?;
        paths::check_directory(&parent)?;
        match &self.plan {
            Plan::Split {
                preview, decisions, ..
            } => {
                let dir = source.ok_or_else(|| recovery("来源未登记"))?;
                paths::inspect_source(&dir, |conn| {
                    let binding = &preview.details().source;
                    let stage = partition::stage(conn, binding, preview, decisions, &parent)
                        .map_err(database)?;
                    // stage 已对同一回滚快照执行 verify。移动到最终布局后仍需逐库复验。
                    Ok(Results {
                        retained: Some(stage.retained),
                        added: Some(stage.moved),
                        snapshot: Some(stage.backup),
                        snapshot_revision: None,
                        assets: Default::default(),
                    })
                })
            }
            Plan::Restore(plan) => {
                let work = self.work(data);
                fs::create_dir(&work).map_err(io)?;
                paths::check_directory(&work)?;
                let snapshot = source
                    .as_ref()
                    .map(|dir| {
                        paths::inspect_source(dir, |conn| {
                            registration::snapshot(conn, &work).map_err(database)
                        })
                    })
                    .transpose()?;
                let result = restore::stage(plan, data, source.as_deref(), &work, probe)?;
                Ok(if snapshot.is_some() {
                    Results {
                        retained: Some(result),
                        added: None,
                        snapshot,
                        snapshot_revision: None,
                        assets: Default::default(),
                    }
                } else {
                    Results {
                        retained: None,
                        added: Some(result),
                        snapshot,
                        snapshot_revision: None,
                        assets: Default::default(),
                    }
                })
            }
        }
    }

    // 历史包先暂时保管，登记成功后归档到内部操作区，未发布则完整保留供用户重新选取。
    fn move_pending(&self, data: &Path, finish: bool) -> Result<()> {
        let Plan::Restore(plan) = &self.plan else {
            return Err(recovery("历史操作类型不正确"));
        };
        let record = self
            .before
            .selected()?
            .ok_or_else(|| recovery("历史操作未选择目标"))?;
        if self.plan.source().map(|b| &b.uid) != Some(&record.library_uid) {
            return Err(recovery("历史操作目标错误"));
        }
        let original = record.directory(data)?.join(crate::backup::PENDING);
        let held = data.join(format!("held-{}.bzbak", self.plan.id()));
        let published = finish && Registry::load(data)?.as_ref() != Some(&self.before);
        let (from, to) = if !finish {
            (original, held)
        } else if published {
            (held, self.work(data).join("legacy.bzbak"))
        } else {
            let from = if held.try_exists().map_err(io)? {
                held
            } else {
                original
            };
            (from, data.join(format!("failed-{}.bzbak", self.plan.id())))
        };
        for path in [&from, &to] {
            paths::check_file_destination(path)?;
        }
        if finish && !from.try_exists().map_err(io)? {
            return plan.check_package(&to);
        }
        plan.check_package(&from)?;
        if to.try_exists().map_err(io)? {
            return Err(recovery("旧包保管位置被占用"));
        }
        fs::rename(from, to).map_err(io)
    }

    fn execute(&mut self, data: &Path, probe: &dyn VolumeProbe) -> Result<()> {
        self.advance(data, Phase::Prepared)?;
        if self.legacy {
            self.move_pending(data, false)?;
        }
        self.results = Some(self.stage(data, probe)?);
        if let Some(snapshot) = self.outcome()?.snapshot.as_ref() {
            let revision = snapshot_revision(&self.work(data), snapshot)?;
            self.results
                .as_mut()
                .ok_or_else(|| recovery("快照记录缺失"))?
                .snapshot_revision = Some(revision);
        }
        let after = self.after()?;
        self.place(data, probe, &after)?;
        self.advance(data, Phase::Verified)?;
        self.verify(data, probe, &after, true)?;
        if Registry::load(data)?.as_ref() != Some(&self.before) {
            return Err(recovery("登记已改变"));
        }
        #[cfg(test)]
        crash("before_replace");
        // 保持源文件的拒写句柄到切换完成。比较业务值，不能仅依靠代次或计数。
        if let Some(binding) = self.plan.source() {
            let dir = self
                .before
                .find(&binding.uid)
                .ok_or_else(|| recovery("目标已解除"))?
                .directory(data)?;
            let snapshot = self
                .outcome()?
                .snapshot
                .as_ref()
                .ok_or_else(|| recovery("缺少回滚快照"))?;
            let origin = snapshot_dir(&self.work(data), snapshot)?;
            let audit = |db: &rusqlite::Connection| {
                benzi_core::db::backup::restore_revision(db).map_err(database)
            };
            let frozen = paths::inspect_source(&origin, audit)?;
            paths::inspect_source(&dir, |db| {
                if audit(db)? != frozen {
                    return Err(recovery("原库在发布前已变化"));
                }
                after.save(data)
            })?;
        } else {
            after.save(data)?;
        }
        #[cfg(test)]
        crash("after_replace");
        self.advance(data, Phase::Published)
    }

    fn finish(
        &self,
        data: &Path,
        probe: &dyn VolumeProbe,
        failure: Option<IpcError>,
    ) -> Result<Registry> {
        let current = Registry::load(data)?.ok_or_else(|| recovery("缺少登记"))?;
        let mut out = self.pending();
        if current == self.before {
            if self.phase == Phase::Published {
                return Err(recovery("发布后登记回退"));
            }
            if matches!(self.phase, Phase::Installing | Phase::Verified) {
                self.withdraw(data, probe)?;
            }
            out.phase = "failed".into();
            let reason = failure
                .map(|e| e.message)
                .unwrap_or_else(|| "操作中断".into());
            out.message = format!("{reason}。已保留原登记，请检查磁盘、根目录和任务后重新预览");
        } else {
            if !matches!(self.phase, Phase::Verified | Phase::Published)
                || current != self.after()?
            {
                return Err(recovery("登记与操作记录顺序不符"));
            }
            self.verify(data, probe, &current, false)?;
            out.phase = "completed".into();
            out.message = "操作已完成，已核验新登记".into();
            out.new_uid = self.outcome()?.added.as_ref().map(|c| c.uid.clone());
        }
        if self.legacy {
            self.move_pending(data, true)?;
        }
        if self.legacy && current == self.before {
            out.message.push_str(&format!(
                "。原包已在数据目录保存为 failed-{}.bzbak，请重新选择备份",
                self.plan.id()
            ));
        }
        if !self.legacy && current == self.before && matches!(self.plan, Plan::Restore(_)) {
            out.message.push_str(&format!(
                "。请核对数据目录下的 confirmed-{}.bzbak",
                self.plan.id()
            ));
        }
        registry::write(&data.join(JOURNAL), &Journal::Finished(out))?;
        if current == self.before && self.reclaim(data, probe).is_err() {
            log::warn!("无法安全回收暂存候选，已保留现场");
        }
        if let Plan::Restore(plan) = &self.plan {
            if current != self.before || self.legacy {
                restore::discard(data, plan);
            }
        }
        #[cfg(test)]
        crash("completed");
        Ok(current)
    }
}

pub(crate) fn legacy(
    data: &Path,
    index: Registry,
    record: &registry::Record,
    probe: &dyn VolumeProbe,
    digest: &str,
) -> Result<Registry> {
    if matches!(read(data)?, Some(Journal::Active(_)))
        || Registry::load(data)?.as_ref() != Some(&index)
    {
        return Err(recovery("登记已改变或仍有未完成操作"));
    }
    let mut plan = restore::legacy(data, probe, &index, record, digest)?;
    plan.forget_input();
    let mut op = Operation {
        phase: Phase::Pending,
        legacy: true,
        before: index,
        plan: Plan::Restore(Box::new(plan)),
        results: None,
    };
    op.plan.validate(&op.before)?;
    op.save(data)?;
    let failure = op.execute(data, probe).err();
    op.finish(data, probe, failure)
}

/// 第二次只读预检通过且已持有宿主独占锁。只有 Pending 可开始，Prepared 起绝不重放。
pub(crate) fn startup(
    data: &Path,
    default_root: Option<&Path>,
    probe: &dyn VolumeProbe,
    index: Option<Registry>,
) -> Result<Option<Registry>> {
    let Some(Journal::Active(mut op)) = read(data)? else {
        return Ok(index);
    };
    let current = index.ok_or_else(|| recovery("未决操作缺少登记"))?;
    if let paths::DataPreflight::DatabaseFault { error, .. } =
        paths::check_data_dir(data, default_root, probe)?
    {
        return Err(error);
    }
    preflight(data, &current, probe)?;
    let failure = if op.phase == Phase::Pending {
        op.execute(data, probe).err()
    } else {
        None
    };
    let final_index = op.finish(data, probe, failure)?;
    final_index.preflight(data, probe)?;
    Ok(Some(final_index))
}

#[cfg(test)]
pub(crate) fn crash(step: &str) {
    if std::env::var("BENZI_TEST_PARTITION_CRASH").as_deref() == Ok(step) {
        std::process::exit(77)
    }
}
