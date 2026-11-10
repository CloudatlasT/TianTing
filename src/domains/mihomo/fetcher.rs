//! 订阅抓取：服务端代理 GET。浏览器不直连机场（CORS 不存在、裸 IP
//! 自签证书无烦恼）；只回传解析结果，原始正文不透传。

use crate::kernel::http::errors::ApiError;
use std::time::Duration;

/// 响应体上限：18 节点的 Clash YAML ~300KB，2MB 容住大型机场。
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const FETCH_TIMEOUT: Duration = Duration::from_secs(15);
const USER_AGENT: &str = "clash-verge/v1.7.7";

pub struct FetchedSubscription {
    pub body: Vec<u8>,
    /// 订阅响应头的 subscription-userinfo（已用/总量/到期），原样保存。
    pub userinfo: Option<String>,
}

/// 只收 http(s)，长度与形状先挡一层（reqwest 本身也只支持这两种）。
pub fn validate_url(raw: &str) -> Result<String, ApiError> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 2048 {
        return Err(ApiError::new("订阅链接不合法", 400, "invalid_fields"));
    }
    let lowered = url.to_ascii_lowercase();
    if !(lowered.starts_with("https://") || lowered.starts_with("http://")) {
        return Err(ApiError::new("订阅链接只支持 http/https", 400, "invalid_fields"));
    }
    Ok(url.to_string())
}

/// 抓取订阅正文。UA 报 Clash 客户端——多数机场按 UA 决定回
/// Clash YAML 还是 base64 链接列表，两种解析端都接得住。
pub async fn fetch_subscription(url: &str) -> Result<FetchedSubscription, ApiError> {
    let client = reqwest::Client::builder()
        .timeout(FETCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(USER_AGENT)
        // 订阅端点常是裸 IP + 自签证书，与桌面客户端同待遇
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|error| {
            tracing::error!(error = %error, "订阅抓取客户端构建失败");
            ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
        })?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "订阅源请求失败");
            ApiError::new("订阅源不可达", 502, "upstream_bad")
        })?;
    let status = response.status();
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
    // 流式读，超限即断，不等它慢慢吐完
    let mut body: Vec<u8> = Vec::new();
    let mut stream = response;
    while let Some(chunk) = stream
        .chunk()
        .await
        .map_err(|_| ApiError::new("订阅内容读取失败", 502, "upstream_bad"))?
    {
        if body.len() + chunk.len() > MAX_BODY_BYTES {
            return Err(ApiError::new("订阅内容超出 2MB 上限", 502, "upstream_bad"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(FetchedSubscription { body, userinfo })
}
