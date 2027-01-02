//! 窗口先预览再确认。确认后的意图仍只在本进程，显式请求重启才交给启动协议。
use super::{barrier, restore, Plan, Result};
use crate::{
    error::{database, error},
    management::Management,
    selection::{Context, Document},
    state::Service,
};
use benzi_core::{
    db::partition::{self, Choice, Decision},
    error::ErrorCode as Code,
};
use benzi_ipc::*;
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
mod display;

fn invalid() -> IpcError {
    error(Code::InvalidArgument).with_detail("请核对操作方式、备份文件、目标资料库和根目录")
}
fn stale() -> IpcError {
    error(Code::Conflict).with_detail("预览或确认已过期，请重新预览")
}

struct Intent {
    token: String,
    document: Document,
    context: Option<Context>,
    revision: u64,
    confirmed: bool,
    claim: bool,
    plan: Plan,
}

#[derive(Default)]
pub(crate) struct Tickets(Mutex<Option<Intent>>);

impl Management<'_> {
    fn active(&self) -> Result<Arc<Service>> {
        let context = self
            .expected
            .ok_or_else(|| error(Code::NotFound).with_detail("请先选择目标资料库"))?;
        self.host
            .running_library(&context.library_uid)?
            .ok_or_else(stale)
    }

    fn remember(&self, mut intent: Intent) -> Result<String> {
        let ticket = benzi_core::db::backup::operation_id().map_err(database)?;
        intent.token = ticket.clone();
        self.host.desktop()?.partition(
            self.label,
            self.expected,
            self.document,
            false,
            |_| Ok(()),
            |index| {
                if index.revision != intent.revision {
                    return Err(stale());
                }
                *self.confirmations.partition.0.lock().map_err(|_| stale())? = Some(intent);
                Ok(ticket)
            },
        )
    }

    fn consume(&self, token: &str, confirmed: bool) -> Result<Intent> {
        self.host.desktop()?.partition(
            self.label,
            self.expected,
            self.document,
            false,
            |_| Ok(()),
            |index| {
                let mut slot = self.confirmations.partition.0.lock().map_err(|_| stale())?;
                if !slot.as_ref().is_some_and(|i| {
                    i.token == token
                        && i.confirmed == confirmed
                        && i.document == self.document
                        && i.context.as_ref() == self.expected
                        && i.revision == index.revision
                }) {
                    return Err(stale());
                }
                slot.take().ok_or_else(stale)
            },
        )
    }

    pub(crate) fn partition_status(&self) -> Result<Option<PartitionStatus>> {
        super::status(&self.catalog.data)
    }

    pub(crate) fn partition_preview(&self, args: PartitionRequest) -> Result<PartitionPreview> {
        let index = self.catalog.guard()?.clone();
        if let Some(name) = &args.name {
            super::check_name(name)?;
        }
        let (plan, mut summary) = match args.mode {
            PartitionMode::Split => {
                let name = args.name.ok_or_else(invalid)?;
                if args.path.is_some() || args.roots.is_empty() {
                    return Err(invalid());
                }
                let roots = args
                    .roots
                    .iter()
                    .map(|s| {
                        s.parse::<i64>()
                            .ok()
                            .filter(|n| *n > 0 && n.to_string() == *s)
                            .ok_or_else(invalid)
                    })
                    .collect::<Result<Vec<_>>>()?;
                let service = self.active()?;
                barrier::check_roots(self, &service)?;
                let binding = index.binding(&service.record.library_uid)?;
                let (preview, mut summary) = service
                    .db
                    .read(|db| partition::preview_with(db, &binding, &roots, display::split))
                    .map_err(database)?;
                summary.name = Some(name.clone());
                (
                    Plan::Split {
                        preview: Box::new(preview),
                        decisions: Vec::new(),
                        name,
                    },
                    summary,
                )
            }
            PartitionMode::Restore | PartitionMode::Copy => {
                let copy = args.mode == PartitionMode::Copy;
                if !args.roots.is_empty() || copy != args.name.is_some() {
                    return Err(invalid());
                }
                let path = Path::new(args.path.as_deref().ok_or_else(invalid)?);
                if !path.is_absolute() {
                    return Err(invalid());
                }
                let target = (!copy).then(|| self.active()).transpose()?;
                let (plan, info) = restore::preview(
                    self.catalog,
                    &index,
                    target.as_deref(),
                    path,
                    args.name.as_deref(),
                )?;
                let counts = PartitionCounts {
                    roots: info.roots,
                    works: info.works.to_string(),
                    editions: info.editions.to_string(),
                    missing: None,
                    unreadable: None,
                    progress: None,
                    reading_sessions: None,
                    edition_favorites: None,
                    page_marks: None,
                };
                let (retained, moved) = if copy {
                    (None, Some(counts))
                } else {
                    (Some(counts), None)
                };
                let summary = PartitionPreview {
                    token: String::new(),
                    mode: args.mode,
                    name: args.name,
                    target_uid: target.map(|s| s.record.library_uid.clone()),
                    original_uid: info.original_uid,
                    original_version: Some(info.original_version),
                    required_bytes: info.required_bytes.to_string(),
                    retained,
                    moved,
                    conflicts: Vec::new(),
                    impacts: display::impacts(&info.impacts),
                };
                (Plan::Restore(Box::new(plan)), summary)
            }
        };
        summary.token = self.remember(Intent {
            token: String::new(),
            document: self.document,
            context: self.expected.cloned(),
            revision: index.revision,
            confirmed: false,
            claim: summary.original_uid.is_none(),
            plan,
        })?;
        Ok(summary)
    }

    pub(crate) fn partition_confirm(&self, args: PartitionConfirmation) -> Result<PartitionTicket> {
        let mut intent = self.consume(&args.token, false)?;
        if !args.confirmed
            || intent.claim != args.claim_legacy
            || intent.plan.source().map(|b| &b.uid) != args.target_uid.as_ref()
        {
            return Err(error(Code::Conflict).with_detail("请明确确认目标资料库及无身份备份的归属"));
        }
        match &mut intent.plan {
            Plan::Split {
                preview, decisions, ..
            } => {
                *decisions = args
                    .decisions
                    .into_iter()
                    .map(|d| Decision {
                        key: d.key,
                        choice: match d.choice {
                            PartitionChoice::Retained => Choice::Retained,
                            PartitionChoice::Moved => Choice::Moved,
                            PartitionChoice::Both => Choice::Both,
                            PartitionChoice::AcknowledgeLoss => Choice::AcknowledgeLoss,
                        },
                    })
                    .collect();
                preview.check_decisions(decisions).map_err(database)?;
            }
            Plan::Restore(_) if !args.decisions.is_empty() => return Err(invalid()),
            Plan::Restore(_) => {}
        }
        intent.confirmed = true;
        Ok(PartitionTicket {
            ticket: self.remember(intent)?,
        })
    }

    pub(crate) fn partition_restart(&self, args: PartitionTicket) -> Result<()> {
        let intent = self.consume(&args.ticket, true)?;
        self.submit_plan(intent.plan)
    }

    pub(crate) fn submit_plan(&self, plan: Plan) -> Result<()> {
        let service = plan
            .source()
            .map(|binding| {
                let service = self.active()?;
                if self.catalog.guard()?.binding(&service.record.library_uid)? != *binding {
                    return Err(stale());
                }
                Ok(service)
            })
            .transpose()?;
        barrier::submit(self, service.as_deref(), &plan)
    }
}
