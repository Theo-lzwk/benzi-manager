//! 跨端配置和会话。时间统一为 Unix 毫秒。
use crate::error::DbError;
use rusqlite::{Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub bind_mode: String,
    pub port: u16,
    pub external_url: Option<String>,
    pub trust_proxy: bool,
    pub server_name: String,
    pub guest_enabled: bool,
    pub guest_password_hash: Option<String>,
    pub pin_protected: Option<String>,
    pub guest_pin_protected: Option<String>,
    pub password_hash: Option<String>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_mode: "lan".into(),
            port: 18420,
            external_url: None,
            trust_proxy: false,
            server_name: "本子管理器".into(),
            guest_enabled: false,
            guest_password_hash: None,
            pin_protected: None,
            guest_pin_protected: None,
            password_hash: None,
        }
    }
}
fn valid_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return false;
    };
    if url.contains(['\\', '?', '#', '@'])
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.starts_with('[') {
        return host.parse::<std::net::SocketAddrV6>().is_ok()
            || host
                .strip_suffix(']')
                .is_some_and(|v| v[1..].parse::<std::net::Ipv6Addr>().is_ok());
    }
    let domain = match host.split_once(':') {
        Some((d, p)) if p.parse::<u16>().is_ok_and(|v| v > 0) => d,
        Some(_) => return false,
        None => host,
    };
    domain
        .split('.')
        .all(|s| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '-'))
}
impl Config {
    /// 校验并规范化持久化配置。
    pub fn normalize(&mut self) -> Result<(), DbError> {
        self.server_name = self.server_name.trim().into();
        if self.port < 1024
            || !matches!(self.bind_mode.as_str(), "loopback" | "lan")
            || !(1..=64).contains(&self.server_name.chars().count())
        {
            return Err(DbError::InvalidArgument("remote"));
        }
        if let Some(u) = &mut self.external_url {
            *u = u.trim().trim_end_matches('/').into();
            if !valid_url(u) {
                return Err(DbError::InvalidArgument("remote.external_url"));
            }
        }
        for h in self.password_hash.iter().chain(&self.guest_password_hash) {
            let parts: Vec<_> = h.split('$').collect();
            if !matches!(parts.as_slice(),["pbkdf2","sha256","100000",salt,key] if salt.len()==24 && key.len()==44)
            {
                return Err(DbError::InvalidArgument("remote.password_hash"));
            }
        }
        Ok(())
    }
}
/// 未配置时保持关闭。
pub fn get(c: &Connection) -> Result<Config, DbError> {
    let mut obj = json!({});
    let mut s = c.prepare("SELECT substr(key,8),value FROM settings WHERE key LIKE 'remote.%'")?;
    let mut rows = s.query([])?;
    while let Some(r) = rows.next()? {
        obj[r.get::<_, String>(0)?] = serde_json::from_str(&r.get::<_, String>(1)?)
            .map_err(|_| DbError::InvalidArgument("remote"))?;
    }
    let mut config: Config =
        serde_json::from_value(obj).map_err(|_| DbError::InvalidArgument("remote"))?;
    config.normalize()?;
    Ok(config)
}
/// 在同一事务写入跨端配置。
pub fn set(tx: &Transaction<'_>, mut cfg: Config, now: i64) -> Result<(), DbError> {
    cfg.normalize()?;
    if let Value::Object(obj) = json!(cfg) {
        for (k, v) in obj {
            tx.execute("INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",(format!("remote.{k}"),v.to_string(),now))?;
        }
    }
    Ok(())
}
pub const TTL: i64 = 2_592_000_000;
/// 管理员永久会话哨兵过期时间（2100-01-01T00:00:00Z，Unix 毫秒，兼容 JS 安全整数）。
pub const ADMIN_PERMANENT_EXPIRES_AT: i64 = 4_102_444_800_000;
/// 活跃时间刷新最小间隔（30 秒）。
pub const TOUCH_INTERVAL_MS: i64 = 30_000;
/// 判定设备在线的时间窗口（2 分钟）。
pub const ONLINE_WINDOW_MS: i64 = 120_000;

/// 判断设备是否在线（最近 2 分钟内有活跃请求）。
pub fn is_online(last_seen_at: i64, now: i64) -> bool {
    now.saturating_sub(last_seen_at) <= ONLINE_WINDOW_MS
}

/// 判断会话是否为永久有效会话。
pub fn is_permanent(expires_at: i64) -> bool {
    expires_at >= ADMIN_PERMANENT_EXPIRES_AT
}

#[derive(Clone)]
pub struct Session {
    pub role: String,
    pub user_id: i64,
    pub id: i64,
    pub device_id: Option<String>,
    pub device_name: String,
    pub user_agent: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    pub expires_at: i64,
}
pub(crate) fn row(r: &Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        role: r.get(6)?,
        user_id: r.get(7)?,
        device_id: r.get(8)?,
        id: r.get(0)?,
        device_name: r.get(1)?,
        user_agent: r.get(2)?,
        created_at: r.get(3)?,
        last_seen_at: r.get(4)?,
        expires_at: r.get(5)?,
    })
}
/// 只接收令牌摘要。
pub fn create_session(
    tx: &Transaction<'_>,
    hash: [u8; 32],
    name: &str,
    agent: &str,
    device_id: Option<&str>,
    now: i64,
) -> Result<Session, DbError> {
    create_role_session(tx, hash, name, agent, device_id, now, "admin")
}
/// 按认证结果签发会话，同一设备跨角色替换，兼容无设备 ID 的旧会话。
pub fn create_role_session(
    tx: &Transaction<'_>,
    hash: [u8; 32],
    name: &str,
    agent: &str,
    device_id: Option<&str>,
    now: i64,
    role: &str,
) -> Result<Session, DbError> {
    cleanup(tx, now)?;
    let device_id = device_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(|id| id.chars().take(128).collect::<String>());
    tx.execute(
        "DELETE FROM remote_sessions WHERE device_id=?1 OR
         (?4 AND device_name=?2 AND user_agent=?3)",
        (
            &device_id,
            name,
            agent,
            !name.trim().is_empty() && !agent.trim().is_empty(),
        ),
    )?;
    let expires_at = if role == "admin" {
        ADMIN_PERMANENT_EXPIRES_AT
    } else {
        now + TTL
    };
    Ok(tx.query_row(
        "INSERT INTO remote_sessions(token_hash,device_name,user_agent,created_at,last_seen_at,expires_at,device_id,role)
         VALUES(?1,?2,?3,?4,?4,?5,?6,?7) RETURNING id,device_name,user_agent,created_at,last_seen_at,expires_at,role,user_id,device_id",
        (hash,name,agent,now,expires_at,device_id,role),row)?)
}
/// 过期会话不可用于鉴权。
pub fn lookup(c: &Connection, hash: [u8; 32], now: i64) -> Result<Option<Session>, DbError> {
    Ok(c.query_row("SELECT id,device_name,user_agent,created_at,last_seen_at,expires_at,role,user_id,device_id FROM remote_sessions WHERE token_hash=?1 AND expires_at>?2",(hash,now),row).optional()?)
}
/// 至少间隔 30 秒才刷新活跃时间；管理员会话保持永久有效。
pub fn touch(tx: &Transaction<'_>, id: i64, now: i64) -> Result<(), DbError> {
    tx.execute(
        "UPDATE remote_sessions
         SET last_seen_at=?2,
             expires_at=CASE WHEN role='admin' THEN ?3 ELSE ?4 END
         WHERE id=?1 AND expires_at>?2 AND last_seen_at<=?2-?5",
        (
            id,
            now,
            ADMIN_PERMANENT_EXPIRES_AT,
            now + TTL,
            TOUCH_INTERVAL_MS,
        ),
    )?;
    Ok(())
}
/// 按活跃时间倒序列出。
pub fn list(c: &Connection, now: i64) -> Result<Vec<Session>, DbError> {
    let mut s=c.prepare("SELECT id,device_name,user_agent,created_at,last_seen_at,expires_at,role,user_id,device_id FROM remote_sessions WHERE expires_at>?1 ORDER BY last_seen_at DESC")?;
    let rows = s.query_map([now], row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
/// 不指定设备则注销全部。
pub fn revoke(tx: &Transaction<'_>, id: Option<i64>) -> Result<u32, DbError> {
    Ok(tx.execute(
        "DELETE FROM remote_sessions WHERE ?1 IS NULL OR id=?1",
        [id],
    )? as u32)
}
/// 清理过期记录。
pub fn cleanup(tx: &Transaction<'_>, now: i64) -> Result<(), DbError> {
    tx.execute("DELETE FROM remote_sessions WHERE expires_at<=?1", [now])?;
    Ok(())
}

#[test]
fn remote_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let db = crate::db::LibraryDb::open(d.path()).unwrap();
    assert!(!db.read(get).unwrap().enabled);
    db.write(|tx| {
        let mut cfg = Config {
            external_url: Some("https://test.invalid/".into()),
            ..Default::default()
        };
        set(tx, cfg.clone(), 1)?;
        assert_eq!(
            get(tx)?.external_url.as_deref(),
            Some("https://test.invalid")
        );
        cfg.port = 80;
        assert!(set(tx, cfg, 2).is_err());
        create_session(tx, [2; 32], "old", "", Some(" phone "), 0)?;
        let s = create_session(tx, [1; 32], "phone", "", Some("phone"), 1)?;
        assert!(lookup(tx, [2; 32], 1)?.is_none());
        assert_eq!(list(tx, 1)?.len(), 1);
        assert_eq!(s.device_id.as_deref(), Some("phone"));
        assert!(is_permanent(s.expires_at));
        assert!(is_online(s.last_seen_at, 1 + ONLINE_WINDOW_MS));
        assert!(!is_online(s.last_seen_at, 1 + ONLINE_WINDOW_MS + 1));
        touch(tx, s.id, 29_999)?;
        assert_eq!(list(tx, 30_000)?[0].last_seen_at, 1);
        touch(tx, s.id, 30_001)?;
        let touched = list(tx, 30_002)?;
        assert_eq!(touched[0].last_seen_at, 30_001);
        assert!(is_permanent(touched[0].expires_at));
        // 管理员会话永久有效，超过 30 天仍可鉴权。
        assert!(lookup(tx, [1; 32], TTL + 300_001)?.is_some());
        // 访客会话维持 30 天有效期，且 30 秒间隔滚动续期。
        let reader = create_role_session(tx, [7; 32], "guest", "", Some("guest-1"), 1, "reader")?;
        assert!(!is_permanent(reader.expires_at));
        assert_eq!(reader.expires_at, 1 + TTL);
        touch(tx, reader.id, 30_001)?;
        assert!(lookup(tx, [7; 32], TTL + 1)?.is_some());
        assert!(lookup(tx, [7; 32], TTL + 30_001)?.is_none());
        cleanup(tx, TTL + 30_001)?;
        assert!(lookup(tx, [7; 32], 1)?.is_none());
        assert!(lookup(tx, [1; 32], TTL + 300_001)?.is_some());
        assert_eq!(revoke(tx, None)?, 1);
        create_session(tx, [3; 32], "a", "", None, 1)?;
        create_session(tx, [4; 32], "b", "", Some("  "), 1)?;
        let long = "机".repeat(128);
        create_session(tx, [5; 32], "c", "", Some(&format!("{long}x")), 1)?;
        create_session(tx, [6; 32], "d", "", Some(&long), 2)?;
        assert_eq!(list(tx, 2)?.len(), 3);
        assert!(lookup(tx, [5; 32], 2)?.is_none());
        Ok(())
    })
    .unwrap()
}

#[test]
fn remote_sessions_replace_across_roles() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::db::LibraryDb::open(dir.path()).unwrap();
    db.write(|tx| {
        for device in [Some("phone"), None] {
            create_role_session(tx, [1; 32], "phone", "agent", device, 1, "admin")?;
            create_role_session(tx, [2; 32], "phone", "agent", device, 2, "reader")?;
            assert_eq!(list(tx, 3)?.len(), 1);
            assert!(lookup(tx, [1; 32], 3)?.is_none());
            revoke(tx, None)?;
        }
        create_role_session(tx, [1; 32], "phone", "agent", None, 1, "admin")?;
        create_role_session(tx, [2; 32], "phone", "agent", Some("phone"), 2, "reader")?;
        assert_eq!(list(tx, 3)?.len(), 1);
        assert!(lookup(tx, [1; 32], 3)?.is_none());
        create_role_session(tx, [3; 32], "phone", "agent", Some("other"), 3, "admin")?;
        assert_eq!(list(tx, 4)?.len(), 1);
        assert!(lookup(tx, [2; 32], 4)?.is_none());
        create_role_session(tx, [4; 32], "tablet", "agent", Some("tablet"), 4, "admin")?;
        create_role_session(tx, [5; 32], "phone", "browser", Some("web"), 5, "reader")?;
        assert_eq!(list(tx, 6)?.len(), 3);
        Ok(())
    })
    .unwrap();
}
