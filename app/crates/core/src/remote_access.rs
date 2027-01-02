//! 跨端登录和逐会话授权。调用方在同步工作线程持有同一把门锁直到业务提交。
//! 固定锁序为宿主管理器、授权、运行时、业务库。不能持授权锁等待服务停机。
use crate::{
    db::{remote_store::Store, repo::remote, LibraryDb},
    error::DbError,
};
use rusqlite::{Connection, OptionalExtension, Transaction};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

#[cfg(test)]
mod tests;

/// 每库授予的角色上限。授权对象只能来自宿主已核对的注册表。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Grant {
    pub library_uid: String,
    pub data_generation: u64,
    pub role: String,
}

impl Grant {
    pub(crate) fn insert(&self, tx: &Transaction<'_>, id: i64) -> Result<(), DbError> {
        if self.library_uid.len() != 32
            || !self
                .library_uid
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || self.data_generation == 0
            || !matches!(self.role.as_str(), "admin" | "reader")
        {
            return Err(DbError::InvalidArgument("remote.grant"));
        }
        tx.execute(
            "INSERT INTO grants(session,uid,generation,role) VALUES(?1,?2,?3,?4)",
            (
                id,
                &self.library_uid,
                self.data_generation.to_string(),
                &self.role,
            ),
        )?;
        Ok(())
    }
}

/// 通过令牌校验的会话快照。每项角色已取会话与库权限中的较低值。
#[derive(Clone)]
pub struct AccessSession {
    pub session: remote::Session,
    pub grants: Vec<Grant>,
    pub selected_uid: Option<String>,
    pub epoch: u64,
    pub negotiated: bool,
}

/// 仅包含对外可分辨的错误。未获授权与不存在不可区分。
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum AccessError {
    Unauthorized,
    Forbidden,
    Conflict,
    Storage,
}
impl From<DbError> for AccessError {
    fn from(_: DbError) -> Self {
        Self::Storage
    }
}
impl From<rusqlite::Error> for AccessError {
    fn from(_: rusqlite::Error) -> Self {
        Self::Storage
    }
}

/// 全局认证库，生命周期与宿主的数据目录锁一致。
pub struct RemoteAccess(Mutex<Store>);
/// 仅在此守卫存活期间才能基于授权操作业务对象。
pub struct AccessGuard<'a>(MutexGuard<'a, Store>, std::cell::Cell<Option<i64>>);

impl RemoteAccess {
    /// 首次初始化。宿主须先检查旧登记、恢复及撤权日志，绝不传入恢复包或次级库。
    pub fn open(
        data: &Path,
        legacy: Option<(&LibraryDb, &str, u64)>,
        now: i64,
    ) -> Result<Self, DbError> {
        Ok(Self(Mutex::new(Store::open(data, legacy, now, false)?)))
    }
    /// 已完成接管的宿主只许打开原认证库，文件缺失时拒绝重建。
    pub fn open_existing(data: &Path) -> Result<Self, DbError> {
        Ok(Self(Mutex::new(Store::open(data, None, 0, true)?)))
    }
    /// 在同步工作线程获取，贯穿复核、写入与提交。不能跨异步等待转移。
    pub fn gate(&self) -> Result<AccessGuard<'_>, DbError> {
        let store = self.0.lock().map_err(|_| DbError::Closed)?;
        store.verify()?;
        Ok(AccessGuard(store, std::cell::Cell::new(None)))
    }
}

// 不同会话、重新授权和重新创建的服务不能复用旧图片上下文。
pub(crate) fn epoch() -> Result<String, DbError> {
    Ok(getrandom::u64()
        .map_err(DbError::Random)?
        .max(1)
        .to_string())
}

fn grants(c: &Connection, id: i64, reader: bool) -> Result<Vec<Grant>, DbError> {
    let mut stmt =
        c.prepare("SELECT uid,generation,role FROM grants WHERE session=?1 ORDER BY uid")?;
    let mut rows = stmt.query([id])?;
    let mut items = Vec::new();
    while let Some(r) = rows.next()? {
        let role: String = r.get(2)?;
        if !matches!(role.as_str(), "admin" | "reader") {
            return Err(DbError::MigrationHistory);
        }
        items.push(Grant {
            library_uid: r.get(0)?,
            data_generation: r
                .get::<_, String>(1)?
                .parse()
                .map_err(|_| DbError::MigrationHistory)?,
            role: if reader { "reader".into() } else { role },
        });
    }
    Ok(items)
}

fn snapshot(c: &Connection, session: remote::Session) -> Result<AccessSession, DbError> {
    let (selected_uid, epoch, negotiated): (Option<String>, String, bool) = c.query_row(
        "SELECT selected,epoch,negotiated FROM scopes WHERE session=?1",
        [session.id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let grants = grants(c, session.id, session.role == "reader")?;
    if !matches!(session.role.as_str(), "admin" | "reader")
        || selected_uid
            .as_ref()
            .is_some_and(|uid| !grants.iter().any(|g| &g.library_uid == uid))
    {
        return Err(DbError::MigrationHistory);
    }
    Ok(AccessSession {
        session,
        grants,
        selected_uid,
        epoch: epoch.parse().map_err(|_| DbError::MigrationHistory)?,
        negotiated,
    })
}

fn original(c: &Connection, id: i64) -> Result<Option<String>, DbError> {
    Ok(c.query_row(
        "SELECT uid FROM grants JOIN authority ON original_uid=uid
         AND original_generation=generation WHERE session=?1",
        [id],
        |r| r.get(0),
    )
    .optional()?)
}

fn advance(c: &Connection) -> Result<(), DbError> {
    c.execute("UPDATE authority SET revision=revision+1", [])?;
    Ok(())
}

impl AccessGuard<'_> {
    fn db(&self) -> &Connection {
        &self.0.connection
    }
    fn write<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.0.verify()?;
        let tx = self.db().unchecked_transaction()?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    }
    /// 仅供宿主登记、校验该独立权限库的身份。
    pub fn instance(&self) -> &str {
        self.0.instance()
    }
    /// 服务身份独立于桌面所选业务库。
    pub fn server_id(&self) -> Result<String, DbError> {
        Ok(self
            .db()
            .query_row("SELECT server_id FROM authority", [], |r| r.get(0))?)
    }
    /// 桌面设置并发校验，不受活跃时间更新影响。
    pub fn revision(&self) -> Result<String, DbError> {
        Ok(self
            .db()
            .query_row("SELECT instance||'-'||revision FROM authority", [], |r| {
                r.get(0)
            })?)
    }
    /// 读取全局共享配置。
    pub fn config(&self) -> Result<remote::Config, DbError> {
        remote::get(self.db())
    }
    /// 保存共享配置并原子执行关联撤销。
    pub fn save_config(
        &self,
        cfg: remote::Config,
        now: i64,
        revoke_all: bool,
    ) -> Result<(), DbError> {
        self.write(|tx| {
            if revoke_all {
                remote::revoke(tx, None)?;
            } else if !cfg.guest_enabled {
                tx.execute("DELETE FROM remote_sessions WHERE role='reader'", [])?;
            }
            remote::set(tx, cfg, now)?;
            advance(tx)
        })
    }
    /// 新登录、配对按此范围创建独立快照。空集合不会自动回填。
    pub fn defaults(&self) -> Result<Vec<Grant>, DbError> {
        grants(self.db(), 0, false)
    }
    /// 只列出尚未过期的会话。
    pub fn list(&self, now: i64) -> Result<Vec<AccessSession>, DbError> {
        remote::list(self.db(), now)?
            .into_iter()
            .map(|s| snapshot(self.db(), s))
            .collect()
    }
    /// 签发前由服务端在同一把锁内复核凭据及角色。
    pub fn create_role_session(
        &self,
        hash: [u8; 32],
        name: &str,
        agent: &str,
        device_id: Option<&str>,
        now: i64,
        role: &str,
    ) -> Result<remote::Session, DbError> {
        self.write(|tx| {
            if role != "admin" && (role != "reader" || !remote::get(tx)?.guest_enabled) {
                return Err(DbError::InvalidArgument("remote.role"));
            }
            let session = remote::create_role_session(tx, hash, name, agent, device_id, now, role)?;
            tx.execute(
                "INSERT INTO grants SELECT ?1,uid,generation,role FROM grants WHERE session=0",
                [session.id],
            )?;
            tx.execute(
                "INSERT INTO scopes(session,selected,epoch) VALUES(?1,?2,?3)",
                (session.id, original(tx, session.id)?, epoch()?),
            )?;
            advance(tx)?;
            Ok(session)
        })
    }
    /// 退出或管理端注销，连带删除对应的选择和授权。
    pub fn revoke(&self, id: Option<i64>) -> Result<(), DbError> {
        self.write(|tx| {
            remote::revoke(tx, id)?;
            advance(tx)
        })
    }
    /// 默认或单会话全量替换。旧选择被撤销时清空，不自动切到另一库。
    pub fn set_grants(
        &self,
        session_id: Option<i64>,
        items: &[Grant],
        now: i64,
    ) -> Result<(), DbError> {
        self.write(|tx| {
            if let Some(id) = session_id {
                let valid = tx
                    .prepare("SELECT 1 FROM remote_sessions WHERE id=?1 AND expires_at>?2")?
                    .exists((id, now))?;
                if id <= 0 || !valid {
                    return Err(DbError::NotFound);
                }
            }
            let id = session_id.unwrap_or_default();
            tx.execute("DELETE FROM grants WHERE session=?1", [id])?;
            for grant in items {
                grant.insert(tx, id)?;
            }
            if session_id.is_some() {
                tx.execute(
                    "UPDATE scopes SET epoch=?1,selected=CASE WHEN negotiated=0 THEN ?2
                     WHEN selected IN (SELECT uid FROM grants WHERE session=?3) THEN selected END
                     WHERE session=?3",
                    (epoch()?, original(tx, id)?, id),
                )?;
            }
            advance(tx)
        })
    }
    /// 解绑或恢复清除默认及所有会话的授权，防止同 UID 旧代次重新可用。
    pub fn remove_library(&self, uid: &str) -> Result<(), DbError> {
        self.write(|tx|{
            let ids=tx.prepare("SELECT session FROM grants WHERE uid=?1 AND session>0")?
                .query_map([uid],|r|r.get::<_,i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids{
                tx.execute(
                    "UPDATE scopes SET epoch=?1,selected=NULLIF(selected,?2) WHERE session=?3",
                    (epoch()?,uid,id)
                )?;
            }
            tx.execute("DELETE FROM grants WHERE uid=?1",[uid])?;
            tx.execute("UPDATE authority SET original_uid=NULL,original_generation=NULL WHERE original_uid=?1",[uid])?;
            advance(tx)
        })
    }
    /// 完成令牌校验、过期检查及限频续期。
    pub fn lookup(&self, hash: [u8; 32], now: i64) -> Result<AccessSession, AccessError> {
        self.1.set(None);
        let mut session = remote::lookup(self.db(), hash, now)?.ok_or(AccessError::Unauthorized)?;
        if now.saturating_sub(session.last_seen_at) >= remote::TOUCH_INTERVAL_MS {
            self.write(|tx| remote::touch(tx, session.id, now))?;
            session = remote::lookup(self.db(), hash, now)?.ok_or(AccessError::Unauthorized)?;
        }
        let verified = snapshot(self.db(), session)?;
        self.1.set(Some(verified.session.id));
        Ok(verified)
    }
    fn authenticated(&self, id: i64) -> Result<AccessSession, AccessError> {
        if self.1.get() != Some(id) {
            return Err(AccessError::Unauthorized);
        }
        let session=self.db().query_row(
            "SELECT id,device_name,user_agent,created_at,last_seen_at,expires_at,role,user_id,device_id
             FROM remote_sessions WHERE id=?1",
            [id],remote::row
        ).optional()?.ok_or(AccessError::Unauthorized)?;
        Ok(snapshot(self.db(), session)?)
    }
    /// 同一守卫内先 lookup，再协商。协商不可逆，重试不改变选择。
    pub fn negotiate(&self, id: i64) -> Result<AccessSession, AccessError> {
        let s = self.authenticated(id)?;
        if s.negotiated {
            return Ok(s);
        }
        self.0.verify()?;
        self.db().execute(
            "UPDATE scopes SET negotiated=1,epoch=?1 WHERE session=?2",
            (epoch()?, id),
        )?;
        self.authenticated(id)
    }
    /// 同一守卫内先 lookup，再按旧代次切换。仅变更本会话。
    pub fn select(&self, id: i64, uid: &str, previous: u64) -> Result<AccessSession, AccessError> {
        let s = self.authenticated(id)?;
        if !s.grants.iter().any(|g| g.library_uid == uid) {
            return Err(AccessError::Forbidden);
        }
        if !s.negotiated || s.epoch != previous {
            return Err(AccessError::Conflict);
        }
        self.0.verify()?;
        self.db().execute(
            "UPDATE scopes SET selected=?1,epoch=?2 WHERE session=?3",
            (uid, epoch()?, id),
        )?;
        self.authenticated(id)
    }
}
