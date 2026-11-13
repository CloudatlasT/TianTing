//! 订阅抓取：服务端代理 GET。浏览器不直连机场（CORS 不存在、裸 IP
//! 自签证书无烦恼）；只回传解析结果，原始正文不透传。
//!
//! 安全边界：默认拒绝回环/私网/链路本地/保留地址；需要内网订阅时用
//! `TIANTING_MIHOMO_PRIVATE_HOSTS` 显式列主机。每一跳重定向都重新解析并
//! 校验，且把域名钉到已校验 IP，避免 DNS rebinding。TLS 一律验证证书。

use crate::kernel::http::errors::ApiError;
use reqwest::redirect::Policy;
use reqwest::Url;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

/// 响应体上限：18 节点的 Clash YAML ~300KB，2MB 容住大型机场。
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = "clash-verge/v1.7.7";

#[derive(Clone, Debug, Default)]
pub struct FetchPolicy {
    allowed_private_hosts: HashSet<String>,
}

impl FetchPolicy {
    /// 生产默认空表；测试/特殊部署用逗号分隔的主机白名单显式放行内网。
    pub fn from_env() -> Self {
        let allowed_private_hosts = std::env::var("TIANTING_MIHOMO_PRIVATE_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(normalize_host)
            .filter(|host| !host.is_empty())
            .collect();
        Self {
            allowed_private_hosts,
        }
    }

    fn allows_private(&self, host: &str) -> bool {
        self.allowed_private_hosts.contains(&normalize_host(host))
    }
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_matches('[')
        .trim_matches(']')
        .to_ascii_lowercase()
}

pub struct FetchedSubscription {
    pub body: Vec<u8>,
    /// 订阅响应头的 subscription-userinfo（已用/总量/到期），原样保存。
    pub userinfo: Option<String>,
}

/// 只收 http(s)，长度与形状先挡一层。
pub fn validate_url(raw: &str) -> Result<String, ApiError> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 2048 {
        return Err(ApiError::new("订阅链接不合法", 400, "invalid_fields"));
    }
    let parsed =
        Url::parse(url).map_err(|_| ApiError::new("订阅链接不合法", 400, "invalid_fields"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(ApiError::new(
            "订阅链接只支持 http/https",
            400,
            "invalid_fields",
        ));
    }
    Ok(url.to_string())
}

/// 抓取订阅正文。UA 报 Clash 客户端——多数机场按 UA 决定回
/// Clash YAML 还是 base64 链接列表，两种解析端都接得住。
pub async fn fetch_subscription(
    url: &str,
    policy: &FetchPolicy,
) -> Result<FetchedSubscription, ApiError> {
    let mut current =
        Url::parse(url).map_err(|_| ApiError::new("订阅链接不合法", 400, "invalid_fields"))?;
    let deadline = Instant::now() + FETCH_TIMEOUT;
    for redirects in 0..=MAX_REDIRECTS {
        if !matches!(current.scheme(), "http" | "https") {
            return Err(ApiError::new(
                "订阅链接只支持 http/https",
                400,
                "invalid_fields",
            ));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(upstream_timeout());
        }
        let client = build_client(&current, policy, remaining).await?;
        let response = client
            .get(current.clone())
            .send()
            .await
            .map_err(|error| {
                tracing::warn!(error = %error, host = %current.host_str().unwrap_or(""), "订阅源请求失败");
                ApiError::new("订阅源不可达", 502, "upstream_bad")
            })?;
        let status = response.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            if redirects == MAX_REDIRECTS {
                return Err(ApiError::new("订阅源重定向次数过多", 502, "upstream_bad"));
            }
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| ApiError::new("订阅源重定向缺少地址", 502, "upstream_bad"))?;
            current = current
                .join(location)
                .map_err(|_| ApiError::new("订阅源重定向地址不合法", 502, "upstream_bad"))?;
            continue;
        }
        if !status.is_success() {
            return Err(ApiError::new(
                &format!("订阅源返回 HTTP {}", status.as_u16()),
                502,
                "upstream_bad",
            ));
        }
        let userinfo = response
            .headers()
            .get("subscription-userinfo")
            .and_then(|value| value.to_str().ok())
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let mut body: Vec<u8> = Vec::new();
        let mut stream = response;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(upstream_timeout());
            }
            let chunk = tokio::time::timeout(remaining, stream.chunk())
                .await
                .map_err(|_| upstream_timeout())?
                .map_err(|_| ApiError::new("订阅内容读取失败", 502, "upstream_bad"))?;
            let Some(chunk) = chunk else {
                break;
            };
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(ApiError::new("订阅内容超出 2MB 上限", 502, "upstream_bad"));
            }
            body.extend_from_slice(&chunk);
        }
        return Ok(FetchedSubscription { body, userinfo });
    }
    Err(ApiError::new("订阅源重定向次数过多", 502, "upstream_bad"))
}

fn upstream_timeout() -> ApiError {
    ApiError::new("订阅源请求超时", 502, "upstream_bad")
}

async fn build_client(
    url: &Url,
    policy: &FetchPolicy,
    remaining: Duration,
) -> Result<reqwest::Client, ApiError> {
    let host = url
        .host_str()
        .ok_or_else(|| ApiError::new("订阅链接不合法", 400, "invalid_fields"))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| ApiError::new("订阅链接不合法", 400, "invalid_fields"))?;
    let addrs = resolve_target(host, port, policy).await?;
    let mut builder = reqwest::Client::builder()
        .timeout(remaining)
        .redirect(Policy::none())
        .user_agent(USER_AGENT);
    // IP 字面量不需要解析；域名把所有已校验地址钉进客户端，防解析后换 IP。
    if parse_ip_literal(host).is_none() {
        builder = builder.resolve_to_addrs(host, &addrs);
    }
    builder.build().map_err(|error| {
        tracing::error!(error = %error, "订阅抓取客户端构建失败");
        ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
    })
}

async fn resolve_target(
    host: &str,
    port: u16,
    policy: &FetchPolicy,
) -> Result<Vec<SocketAddr>, ApiError> {
    if let Some(ip) = parse_ip_literal(host) {
        if is_forbidden_ip(ip) && !policy.allows_private(host) {
            return Err(private_target_error());
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| ApiError::new("订阅源域名解析失败", 502, "upstream_bad"))?
        .collect();
    if addrs.is_empty() {
        return Err(ApiError::new("订阅源域名解析为空", 502, "upstream_bad"));
    }
    if policy.allows_private(host) {
        return Ok(addrs);
    }
    let public: Vec<SocketAddr> = addrs
        .into_iter()
        .filter(|addr| !is_forbidden_ip(addr.ip()))
        .collect();
    if public.is_empty() {
        return Err(private_target_error());
    }
    Ok(public)
}

fn private_target_error() -> ApiError {
    ApiError::new("订阅地址不允许访问内网或回环地址", 400, "invalid_fields")
}

fn parse_ip_literal(host: &str) -> Option<IpAddr> {
    host.trim_matches('[').trim_matches(']').parse().ok()
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_v4(v4);
            }
            let segments = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
                || (segments[0] & 0xffc0) == 0xfe80 // fe80::/10 link local
                || (segments[0] == 0x2001 && segments[1] == 0x0db8) // 2001:db8::/32
        }
    }
}

fn is_forbidden_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (octets[0] == 100 && (64..=127).contains(&octets[1])) // 100.64.0.0/10
        || (octets[0] == 198 && (octets[1] & 0xfe) == 18) // 198.18.0.0/15
        || octets[0] >= 240 // 240.0.0.0/4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_and_reserved_addresses() {
        for raw in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.1.1",
            "100.64.0.1",
            "198.18.0.1",
            "240.0.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "192.0.2.1",
            "::1",
            "::",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
        ] {
            let ip: IpAddr = raw.parse().expect("ip");
            assert!(is_forbidden_ip(ip), "{raw} should be blocked");
        }
        for raw in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            let ip: IpAddr = raw.parse().expect("ip");
            assert!(!is_forbidden_ip(ip), "{raw} should be allowed");
        }
    }

    #[test]
    fn validate_url_rejects_non_http_and_missing_host() {
        for raw in ["ftp://example.com/sub", "not a url", "", "http://"] {
            assert!(validate_url(raw).is_err(), "{raw:?} should be rejected");
        }
        assert!(validate_url("https://example.com/sub").is_ok());
    }

    #[test]
    fn private_allowlist_is_host_exact() {
        let mut policy = FetchPolicy::default();
        policy.allowed_private_hosts.insert("127.0.0.1".to_string());
        assert!(policy.allows_private("127.0.0.1"));
        assert!(!policy.allows_private("localhost"));
    }

    #[tokio::test]
    async fn private_target_requires_explicit_allowlist() {
        let policy = FetchPolicy::default();
        assert!(resolve_target("127.0.0.1", 9, &policy).await.is_err());
        assert!(resolve_target("localhost", 9, &policy).await.is_err());
        let mut allowed = FetchPolicy::default();
        allowed
            .allowed_private_hosts
            .insert("127.0.0.1".to_string());
        assert!(resolve_target("127.0.0.1", 9, &allowed).await.is_ok());
    }
}
