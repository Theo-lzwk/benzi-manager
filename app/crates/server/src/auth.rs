use super::*;
use crate::routes::{output, ApiError, Reply};
use axum::response::IntoResponse;
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use http::{header, HeaderMap};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
};
use subtle::ConstantTimeEq;

fn random<const N: usize>() -> Result<[u8; N], ServerError> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| ServerError::Internal)?;
    Ok(bytes)
}
pub(super) fn token() -> Result<String, ServerError> {
    Ok(URL_SAFE_NO_PAD.encode(random::<32>()?))
}
/// 拒绝采样，避免取余偏差。
pub fn generate_pin() -> Result<String, ServerError> {
    let mut pin = String::new();
    while pin.len() < 6 {
        for b in random::<8>()? {
            if b < 250 {
                pin.push(char::from(b'0' + b % 10));
                if pin.len() == 6 {
                    break;
                }
            }
        }
    }
    Ok(pin)
}
fn derive(password: &str, salt: &[u8]) -> [u8; 32] {
    pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password.as_bytes(), salt, 100_000)
}
/// 校验密码长度，只返回带盐的慢哈希。
pub fn hash_password(password: &str) -> Result<String, ServerError> {
    if !(6..=64).contains(&password.chars().count()) || password.trim().is_empty() {
        return Err(ServerError::Invalid);
    }
    let salt = random::<16>()?;
    Ok(format!(
        "pbkdf2$sha256$100000${}${}",
        STANDARD.encode(salt),
        STANDARD.encode(derive(password, &salt))
    ))
}
/// 用于本机设置时校验两种角色的口令是否重复。
pub fn verify(hash: &str, password: &str) -> bool {
    let Some((a, b)) = hash
        .strip_prefix("pbkdf2$sha256$100000$")
        .and_then(|h| h.split_once('$'))
    else {
        return false;
    };
    let (Ok(salt), Ok(expected)) = (STANDARD.decode(a), STANDARD.decode(b)) else {
        return false;
    };
    salt.len() == 16
        && expected.len() == 32
        && password.chars().count() <= 64
        && bool::from(derive(password, &salt).ct_eq(&expected))
}
#[derive(Default)]
struct Window {
    failures: VecDeque<i64>,
    until: i64,
}
#[derive(Default)]
pub(super) struct Limits(HashMap<IpAddr, Window>);
impl Limits {
    pub(super) fn check(&mut self, ip: IpAddr, t: i64, failed: bool) -> Result<(), ApiError> {
        if self.0.len() >= 4096 && !self.0.contains_key(&ip) {
            self.0
                .retain(|_, w| w.until > t || w.failures.back().is_some_and(|n| *n > t - 900000));
            if self.0.len() >= 4096 {
                return Err(ApiError::Limited(60));
            }
        }
        if !failed && !self.0.contains_key(&ip) {
            return Ok(());
        }
        let w = self.0.entry(ip).or_default();
        if w.until > t {
            return Err(ApiError::Limited((w.until - t + 999) / 1000));
        }
        if failed {
            while w.failures.front().is_some_and(|n| *n <= t - 900000) {
                w.failures.pop_front();
            }
            w.failures.push_back(t);
            let secs = match w.failures.len() {
                10.. => 300,
                5.. => 60,
                _ => 0,
            };
            if secs > 0 {
                w.until = t + secs * 1000;
                return Err(ApiError::Limited(secs));
            }
        }
        Ok(())
    }
}
fn header(h: &HeaderMap, key: &str) -> Option<String> {
    Some(h.get(key)?.to_str().ok()?.to_owned())
}
fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}
pub(super) fn session_hash(h: &HeaderMap) -> Result<[u8; 32], ApiError> {
    let token = if let Some(auth) = h.get(header::AUTHORIZATION) {
        auth.to_str().ok().and_then(|a| a.strip_prefix("Bearer "))
    } else {
        h.get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| {
                s.split(';')
                    .find_map(|v| v.trim().strip_prefix("benzi_session="))
            })
    }
    .filter(|t| t.len() == 43)
    .ok_or(ApiError::Unauthorized)?;
    Ok(digest(token))
}
pub(super) fn single_session(
    app: &App,
    backend: &dyn ServerBackend,
    hash: [u8; 32],
) -> Result<remote::Session, ApiError> {
    let db = backend.db();
    let t = now();
    let mut s = db
        .read(|c| remote::lookup(c, hash, t))?
        .ok_or(ApiError::Unauthorized)?;
    if s.role == "reader" && !app.cfg.guest_enabled {
        return Err(ApiError::Unauthorized);
    }
    if t - s.last_seen_at >= remote::TOUCH_INTERVAL_MS {
        db.write(move |tx| remote::touch(tx, s.id, t))?;
        s.last_seen_at = t;
        s.expires_at = if s.role == "admin" {
            remote::ADMIN_PERMANENT_EXPIRES_AT
        } else {
            t + remote::TTL
        };
    }
    Ok(s)
}
pub(super) fn login(
    app: &App,
    h: &HeaderMap,
    peer: IpAddr,
    pair: bool,
    https: bool,
    data: Value,
) -> Reply {
    let trusted = app.cfg.trust_proxy;
    let ip = if trusted {
        header(h, "x-forwarded-for")
            .and_then(|v| v.split(',').next()?.trim().parse().ok())
            .unwrap_or(peer)
    } else {
        peer
    };
    // 从限流检查到认证结果提交保持串行，避免并发请求绕过锁定。
    let mut limits = app.limits.lock().map_err(|_| ApiError::Internal)?;
    limits.check(ip, now(), false)?;
    // 配对时按权限锁→配对槽顺序取锁。密码慢哈希不占用业务权限锁。
    let gate = || match &app.source {
        Source::Hosted(_, access) => access.gate().map(Some).map_err(|_| ApiError::Internal),
        Source::Single(_) => Ok(None),
    };
    let pairing_guard = if pair { gate()? } else { None };
    let mut pairing = if pair {
        Some(app.pair.lock().map_err(|_| ApiError::Internal)?)
    } else {
        None
    };
    let mut reader = false;
    let valid = if let Some(slot) = pairing.as_mut() {
        let revision = pairing_guard.as_ref().map(|g| g.revision()).transpose()?;
        if slot
            .as_ref()
            .is_some_and(|p| p.revision != revision || p.pairing.expires_at <= now())
        {
            **slot = None;
        }
        let supplied = data["pairToken"].as_str().unwrap_or_default();
        reader = slot.as_ref().is_some_and(|p| p.reader);
        slot.as_ref().is_some_and(|p| {
            p.pairing.expires_at > now()
                && bool::from(p.token.as_bytes().ct_eq(supplied.as_bytes()))
        })
    } else {
        let password = data["password"].as_str().unwrap_or_default();
        if verify(
            app.cfg.password_hash.as_deref().unwrap_or_default(),
            password,
        ) {
            true
        } else {
            reader = app.cfg.guest_enabled
                && app
                    .cfg
                    .guest_password_hash
                    .as_deref()
                    .is_some_and(|hash| verify(hash, password));
            reader
        }
    };
    if !valid {
        limits.check(ip, now(), true)?;
        return Err(ApiError::Credentials);
    }

    let device_id = data["deviceId"].as_str().map(str::to_owned);
    let ua = header(h, "user-agent").unwrap_or_default();
    let name: String = data["deviceName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            ["iPad", "iPhone", "Android", "Windows", "Macintosh", "Linux"]
                .into_iter()
                .find(|platform| ua.contains(platform))
                .unwrap_or("移动设备")
        })
        .chars()
        .take(64)
        .collect();
    let agent: String = ua.chars().take(512).collect();
    let token = token().map_err(|_| ApiError::Internal)?;
    let hash = digest(&token);
    let role = if reader { "reader" } else { "admin" };
    let guard = if pair { pairing_guard } else { gate()? };
    if app.closing.load(Ordering::Acquire) {
        return Err(ApiError::Bad);
    }
    let s = match (&app.source, guard.as_ref()) {
        (Source::Hosted(..), Some(g)) => {
            g.create_role_session(hash, &name, &agent, device_id.as_deref(), now(), role)?
        }
        (Source::Single(backend), None) => {
            let state = app.clone();
            backend.db().write(move |tx| {
                if state.closing.load(Ordering::Acquire) {
                    return Err(benzi_core::error::DbError::InvalidArgument("remote"));
                }
                remote::create_role_session(
                    tx,
                    hash,
                    &name,
                    &agent,
                    device_id.as_deref(),
                    now(),
                    role,
                )
            })?
        }
        _ => return Err(ApiError::Internal),
    };
    if let Some(slot) = pairing.as_mut() {
        **slot = None;
    }
    limits.0.remove(&ip);
    let secure = if https
        || trusted
            && header(h, "x-forwarded-proto").is_some_and(|v| v.eq_ignore_ascii_case("https"))
    {
        "; Secure"
    } else {
        ""
    };
    let max_age = if reader { 2_592_000 } else { 315_360_000 };
    let cookie =
        format!("benzi_session={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age={max_age}{secure}");
    Ok((
        [(header::SET_COOKIE, cookie)],
        output(json!({
        "token": token,
        "sessionId": s.id,"role":s.role,"userId":s.user_id,
        "expiresAt": s.expires_at,
        "deviceName": s.device_name,
        "serverId": app.uuid,
        "capabilities": app.capabilities(),
        "serverName": app.cfg.server_name
        })),
    )
        .into_response())
}
