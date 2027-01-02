//! 桌面授权快照和提交共用授权锁与登记锁。设备名和展示名不参与匹配。
use super::*;
use crate::registry::Registry;
use benzi_core::remote_access::{AccessGuard, Grant};
use benzi_ipc::{
    RemoteGrantDto, RemoteLibraryDto, RemotePermissionsArgs, RemotePermissionsDto, RemoteRole,
    RemoteSessionGrantsDto,
};

fn grants(items: Vec<Grant>) -> Vec<RemoteGrantDto> {
    items
        .into_iter()
        .map(|g| RemoteGrantDto {
            library_uid: g.library_uid,
            data_generation: g.data_generation.to_string(),
            role: if g.role == "admin" {
                RemoteRole::Admin
            } else {
                RemoteRole::Reader
            },
        })
        .collect()
}

fn snapshot(access: &AccessGuard<'_>, index: &Registry) -> Result<RemotePermissionsDto, IpcError> {
    Ok(RemotePermissionsDto {
        revision: format!(
            "{}:{}",
            index.revision,
            access.revision().map_err(database)?
        ),
        libraries: index
            .registered()
            .iter()
            .map(|r| RemoteLibraryDto {
                library_uid: r.library_uid.clone(),
                data_generation: r.data_generation.to_string(),
                name: r.appearance().display_name,
            })
            .collect(),
        defaults: grants(access.defaults().map_err(database)?),
        sessions: access
            .list(now_ms())
            .map_err(database)?
            .into_iter()
            .map(|s| RemoteSessionGrantsDto {
                session_id: s.session.id,
                grants: grants(s.grants),
            })
            .collect(),
    })
}

impl Service {
    pub(crate) fn remote_permissions_get(&self) -> Result<RemotePermissionsDto, IpcError> {
        self.check_remote()?;
        let access = self.remote.gate()?;
        let index = self.catalog.guard()?;
        index.running(&self.record)?;
        snapshot(&access, &index)
    }

    pub(crate) fn remote_permissions_set(
        &self,
        a: RemotePermissionsArgs,
    ) -> Result<RemotePermissionsDto, IpcError> {
        self.check_remote()?;
        let access = self.remote.gate()?;
        let index = self.catalog.guard()?;
        index.running(&self.record)?;
        let current = snapshot(&access, &index)?;
        if self.is_stopping()
            || a.revision != current.revision
            || a.session_id
                .is_some_and(|id| !current.sessions.iter().any(|s| s.session_id == id))
        {
            return Err(error(ErrorCode::Conflict));
        }
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for grant in a.grants {
            let r = index
                .find(&grant.library_uid)
                .ok_or_else(|| error(ErrorCode::Conflict))?;
            if r.data_generation.to_string() != grant.data_generation
                || !self.remote.can_grant(&r.library_uid)?
                || revoking(&self.catalog.data, r)?
            {
                return Err(error(ErrorCode::Conflict));
            }
            r.check_pending(&self.catalog.data)?;
            if !seen.insert(&r.library_uid) {
                return Err(invalid());
            }
            items.push(Grant {
                library_uid: grant.library_uid,
                data_generation: r.data_generation,
                role: match grant.role {
                    RemoteRole::Admin => "admin",
                    RemoteRole::Reader => "reader",
                }
                .into(),
            });
        }
        access
            .set_grants(a.session_id, &items, now_ms())
            .map_err(database)?;
        snapshot(&access, &index)
    }
}
