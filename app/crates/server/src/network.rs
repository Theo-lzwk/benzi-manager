use super::*;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use qrcode::{Color, QrCode};
use std::net::{Ipv4Addr, UdpSocket};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Lan,
    Tailscale,
    Other,
    External,
    Loopback,
}
pub struct Address {
    pub url: String,
    pub kind: Kind,
    pub recommended: bool,
}
#[derive(Clone)]
pub struct QrMatrix {
    pub size: u32,
    pub modules: String,
}
pub(crate) struct PendingPair {
    pub revision: Option<String>,
    pub reader: bool,
    pub token: String,
    base: String,
    pub pairing: Pairing,
}
#[derive(Clone)]
pub struct Pairing {
    pub url: String,
    pub qr: QrMatrix,
    pub expires_at: i64,
}
/// 只查询路由表，不发送数据包。
pub fn addresses(cfg: &Config) -> Vec<Address> {
    let mut items = Vec::new();
    if cfg.bind_mode == "lan" {
        let default = UdpSocket::bind("0.0.0.0:0")
            .and_then(|s| {
                s.connect("8.8.8.8:80")?;
                s.local_addr()
            })
            .ok()
            .map(|a| a.ip());
        for iface in if_addrs::get_if_addrs().unwrap_or_default() {
            let std::net::IpAddr::V4(ip) = iface.ip() else {
                continue;
            };
            if ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_broadcast()
            {
                continue;
            }
            let kind = if ip.is_private() {
                Kind::Lan
            } else if matches!(ip.octets(), [100, 64..=127, _, _]) {
                Kind::Tailscale
            } else {
                Kind::Other
            };
            items.push(Address {
                url: format!("http://{ip}:{}", cfg.port),
                kind,
                recommended: default == Some(ip.into()) && kind == Kind::Lan,
            });
        }
        items.sort_by_key(|a| (!a.recommended, a.kind != Kind::Lan, a.url.clone()));
        items.dedup_by(|a, b| a.url == b.url);
    }
    if let Some(url) = cfg.external_url.clone() {
        items.push(Address {
            url,
            kind: Kind::External,
            recommended: false,
        })
    }
    items.push(Address {
        url: format!("http://{}:{}", Ipv4Addr::LOCALHOST, cfg.port),
        kind: Kind::Loopback,
        recommended: false,
    });
    items[0].recommended = true;
    items
}
pub(crate) fn create(
    state: &App,
    base: &str,
    force_refresh: bool,
    reader: bool,
) -> Result<Pairing, ServerError> {
    if (reader && !state.cfg.guest_enabled) || !addresses(&state.cfg).iter().any(|a| a.url == base)
    {
        return Err(ServerError::Invalid);
    }
    // 发码、复用和兑换都按全局授权→配对槽取锁，二维码不携带授权信息。
    let guard = match &state.source {
        Source::Hosted(_, access) => Some(access.gate().map_err(|_| ServerError::Internal)?),
        Source::Single(_) => None,
    };
    if state.closing.load(Ordering::Acquire) {
        return Err(ServerError::Invalid);
    }
    let revision = guard
        .as_ref()
        .map(|g| g.revision())
        .transpose()
        .map_err(|_| ServerError::Internal)?;
    let mut slot = state.pair.lock().map_err(|_| ServerError::Internal)?;
    if let Some(pending) = slot.as_ref().filter(|p| {
        !force_refresh
            && revision == p.revision
            && reader == p.reader
            && p.base == base
            && p.pairing.expires_at > now() + 15_000
    }) {
        return Ok(pending.pairing.clone());
    }
    let token = auth::token()?;
    let url = format!(
        "{base}/mobile/?pair={token}&name={}",
        utf8_percent_encode(&state.cfg.server_name, NON_ALPHANUMERIC)
    );
    let code = QrCode::new(url.as_bytes()).map_err(|_| ServerError::Invalid)?;
    let qr = QrMatrix {
        size: code.width() as u32,
        modules: code
            .into_colors()
            .into_iter()
            .map(|v| if v == Color::Dark { '1' } else { '0' })
            .collect(),
    };
    let expires_at = now() + 300_000;
    let pairing = Pairing {
        url,
        qr,
        expires_at,
    };
    *slot = Some(PendingPair {
        revision,
        reader,
        token,
        base: base.into(),
        pairing: pairing.clone(),
    });
    Ok(pairing)
}
