//! 站点边界：Host 校验、Origin/Cookie/客户端地址的解析规则。

use crate::kernel::http::errors::ApiError;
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
    // 公网站点：主域或其子域（隧道/CDN 以具体子域名到达，如 plove.avum.cc），
    // 端口只认空（443 隐含）；一律按 https 记账
    let is_public = (hostname_part == public_host
        || hostname_part.ends_with(&format!(".{public_host}")))
        && port.is_none_or(|value| value == 443);
    if is_public {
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
    // 局域网私网 IP：手机/局域网设备测试用（--host 0.0.0.0 才能到达这里）。
    // 待遇与回环同档（http dev cookie）——RFC1918 三段之外一律照旧拒绝，
    // 防劫持域名的边界不变
    if let Ok(ip) = hostname_part.parse::<std::net::IpAddr>() {
        let is_private = match ip {
            std::net::IpAddr::V4(v4) => v4.is_private(),
            std::net::IpAddr::V6(v6) => v6.is_unique_local(),
        };
        if is_private {
            return Ok(Site {
                origin: format!("http://{authority}"),
                secure: false,
                cookie: "avum_dev_session",
            });
        }
    }
    Err(invalid())
}

pub fn client_address(request: &Request, site: &Site) -> String {
    client_address_in(request.extensions(), request.headers(), site)
}

/// Parts 直取版：提取器（只有 Parts，没有完整 Request）与上面共用同一套解析。
pub fn client_address_in(
    extensions: &http::Extensions,
    headers: &axum::http::HeaderMap,
    site: &Site,
) -> String {
    let peer = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip().to_string())
        .unwrap_or_else(|| "testclient".to_string());
    if site.secure && (peer == "127.0.0.1" || peer == "::1") {
        if let Some(forwarded) = headers.get("cf-connecting-ip") {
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
    cookie_value_in(request.headers(), name)
}

/// 头直取版：提取器（只有 Parts，没有完整 Request）也用同一套解析。
pub fn cookie_value_in(headers: &axum::http::HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for pair in raw.split(';') {
        let pair = pair.trim();
        if let Some(value) = pair
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
        {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(host: &str) -> Result<Site, ApiError> {
        let value = HeaderValue::from_str(host).unwrap();
        request_site(Some(&value), "avum.cc")
    }

    #[test]
    fn apex_host_is_public() {
        let site = site("avum.cc").unwrap();
        assert!(site.secure);
        assert_eq!(site.origin, "https://avum.cc");
        assert_eq!(site.cookie, "__Host-avum_session");
    }

    #[test]
    fn subdomain_is_public_site() {
        let site = site("plove.avum.cc").unwrap();
        assert!(site.secure);
        assert_eq!(site.origin, "https://plove.avum.cc");
    }

    #[test]
    fn subdomain_with_explicit_443_is_public() {
        assert!(site("plove.avum.cc:443").is_ok());
    }

    #[test]
    fn subdomain_with_other_port_is_invalid() {
        assert!(site("plove.avum.cc:8443").is_err());
    }

    #[test]
    fn lookalike_suffix_is_invalid() {
        assert!(site("notavum.cc").is_err());
        assert!(site("evil.example").is_err());
    }

    #[test]
    fn host_header_is_case_insensitive() {
        let site = site("PLOVE.AVUM.CC").unwrap();
        assert_eq!(site.origin, "https://plove.avum.cc");
    }

    #[test]
    fn loopback_is_dev_site() {
        let site = site("127.0.0.1:8189").unwrap();
        assert!(!site.secure);
        assert_eq!(site.cookie, "avum_dev_session");
    }

    #[test]
    fn lan_private_ip_is_dev_site() {
        let site = site("10.241.204.199:8189").unwrap();
        assert!(!site.secure);
        assert_eq!(site.cookie, "avum_dev_session");
        assert_eq!(site.origin, "http://10.241.204.199:8189");
    }

    #[test]
    fn public_ip_is_rejected() {
        // 公网 IP 不在白名单：公网流量必须走 avum.cc 域(隧道/CDN)
        assert!(site("101.42.170.159:8189").is_err());
        assert!(site("8.8.8.8").is_err());
    }
}
