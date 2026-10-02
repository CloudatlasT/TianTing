//! 站点边界：Host 校验、Origin/Cookie/客户端地址的解析规则。

use crate::http::errors::ApiError;
use axum::extract::{ConnectInfo, Request};
use axum::http::{header, HeaderValue};
use std::net::SocketAddr;

#[derive(Clone)]
pub struct Site {
    pub origin: String,
    pub secure: bool,
    pub cookie: &'static str,
}

pub fn request_site(
    host_header: Option<&HeaderValue>,
    public_host: &str,
) -> Result<Site, ApiError> {
    let invalid = || ApiError::new("无效的站点地址", 400, "invalid_host");
    let authority = host_header
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if authority.is_empty() || authority.contains(['/', '?', '#', '@']) {
        return Err(invalid());
    }
    let (hostname_part, port_part) = if authority.starts_with('[') {
        let Some(close) = authority.find(']') else {
            return Err(invalid());
        };
        let rest = &authority[close + 1..];
        if rest.is_empty() {
            (&authority[1..close], None)
        } else if let Some(port) = rest.strip_prefix(':') {
            (&authority[1..close], Some(port))
        } else {
            return Err(invalid());
        }
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority.as_str(), None),
        }
    };
    let port: Option<u16> = match port_part {
        None => None,
        Some(text) => Some(text.parse::<u16>().map_err(|_| invalid())?),
    };
    if hostname_part == public_host && port.is_none_or(|value| value == 443) {
        return Ok(Site {
            origin: format!("https://{authority}"),
            secure: true,
            cookie: "__Host-avum_session",
        });
    }
    if hostname_part == "127.0.0.1" || hostname_part == "localhost" {
        return Ok(Site {
            origin: format!("http://{authority}"),
            secure: false,
            cookie: "avum_dev_session",
        });
    }
    Err(invalid())
}

pub fn client_address(request: &Request, site: &Site) -> String {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip().to_string())
        .unwrap_or_else(|| "testclient".to_string());
    if site.secure && (peer == "127.0.0.1" || peer == "::1") {
        if let Some(forwarded) = request.headers().get("cf-connecting-ip") {
            if let Ok(text) = forwarded.to_str() {
                if text.parse::<std::net::IpAddr>().is_ok() {
                    return text.to_string();
                }
            }
        }
    }
    peer
}

pub fn cookie_value(request: &Request, name: &str) -> Option<String> {
    let raw = request.headers().get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let pair = pair.trim();
        if let Some(value) = pair.strip_prefix(name).and_then(|rest| rest.strip_prefix('=')) {
            return Some(value.to_string());
        }
    }
    None
}
