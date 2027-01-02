//! 只签发重启意图。最终冻结点在下次启动取得目录独占锁之后、启用任何服务之前。
//! 先拒绝可见的在途任务；退出期间监控、远程或调度器刚提交的写入仍须通过启动重验。
use super::{restore, Plan, Result};
use crate::{
    error::{database, error},
    management::Management,
    state::Service,
};
use benzi_core::error::ErrorCode;
use benzi_ipc::IpcError;
use std::time::Instant;

fn busy() -> IpcError {
    error(ErrorCode::Busy)
        .with_detail("有未完成的写入、后台任务或索引副本操作，请等待完成后重新预览")
}

pub(super) fn check_roots(manager: &Management<'_>, service: &Service) -> Result<()> {
    let entries = manager.catalog.guard()?.menu_roots(&service.record)?;
    if manager.catalog.offline(&entries)? {
        return Err(
            error(ErrorCode::Conflict).with_detail("拆分需要所有根目录在线，请连接磁盘后重新预览")
        );
    }
    Ok(())
}

fn idle(service: &Service) -> Result<()> {
    let active = service
        .db
        .read(|db| {
            Ok(db
                .prepare(
                    "SELECT 1 FROM jobs WHERE state IN ('queued','running')
         UNION ALL SELECT 1 FROM scan_runs WHERE status='running'
         UNION ALL SELECT 1 FROM local_batches WHERE state IN ('queued','running','paused')
         UNION ALL SELECT 1 FROM settings JOIN roots ON key='index.pending.'||roots.id",
                )?
                .exists([])?)
        })
        .map_err(database)?;
    if active || service.is_stopping() {
        return Err(busy());
    }
    Ok(())
}

pub(super) fn submit(
    manager: &Management<'_>,
    service: Option<&Service>,
    plan: &Plan,
) -> Result<()> {
    let data = &manager.catalog.data;
    if let Some(service) = service {
        idle(service)?;
        if matches!(plan, Plan::Split { .. }) {
            check_roots(manager, service)?;
        }
    }
    // 在备份与轮转共用的登记锁内预留新根，随即释放锁。确认失败自动撤回。
    let reserved = if let Plan::Restore(r) = plan {
        let reservation = manager.catalog.reserve_backup_roots(r.future_roots()?)?;
        restore::confirm(data, r, service)?;
        Some(reservation)
    } else {
        None
    };
    // 使计划发布与已获授权的手机写入互斥，之后请求由远端解析器拒绝。
    let scheduled = manager
        .host
        .remote()
        .with_barrier(|| publish(manager, service, plan));
    if scheduled.is_err() {
        if let Plan::Restore(r) = plan {
            restore::discard(data, r);
        }
    } else if let Some(reservation) = reserved {
        // 发布锁已经释放。旧进程退出前仍可能执行其他资料库的自动备份。
        reservation.commit();
    }
    scheduled
}

fn publish(manager: &Management<'_>, service: Option<&Service>, plan: &Plan) -> Result<()> {
    // 不等待备份、索引副本或根事务。登记锁之后不再拿任何服务锁。
    let _backup = service
        .map(|s| s.backups.active.try_lock().map_err(|_| busy()))
        .transpose()?;
    let _copy = service
        .map(|s| s.wait_for_copy(Instant::now()).map_err(|_| busy()))
        .transpose()?;
    let _roots = service
        .map(|s| s.roots_gate.try_lock().map_err(|_| busy()))
        .transpose()?;
    manager.host.desktop()?.partition(
        manager.label,
        manager.expected,
        manager.document,
        true,
        |index| match plan {
            Plan::Split { .. } => {
                let record = &service.ok_or_else(busy)?.record;
                index.verify_assignment(record, &index.menu_roots(record)?)
            }
            Plan::Restore(r) => restore::verify_roots(r, index),
        },
        |index| super::schedule(&manager.catalog.data, index, plan).map(drop),
    )
}
