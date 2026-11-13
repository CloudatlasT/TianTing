//! JSON 请求体校验：来源、媒体类型、长度上限、超时、形状。
//! 以及 handler 签名直用的提取器（开场白"site+地址+cookie+载荷"四件套归零）。

use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::site::{client_address_in, cookie_value_in, Site};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use std::time::Duration;

const MAX_BODY_BYTES: usize = 4096;
const BODY_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn json_payload(
    request: Request,
    site_origin: &str,
) -> Result<serde_json::Value, ApiError> {
    json_payload_with_limit(request, site_origin, MAX_BODY_BYTES).await
}

/// 带独立上限的 JSON 解析：docs 正文允许 100KB，不能卡在通用 4KB 上。
pub async fn json_payload_with_limit(
    mut request: Request,
    site_origin: &str,
    max_bytes: usize,
) -> Result<serde_json::Value, ApiError> {
    let origin_ok = request
        .headers()
        .get(axum::http::header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == site_origin);
    if !origin_ok {
        return Err(ApiError::new("请求来源不被允许", 403, "invalid_origin"));
    }
    let content_type_ok = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        .unwrap_or(false);
    if !content_type_ok {
        return Err(ApiError::new(
            "请使用 JSON 请求",
            415,
            "unsupported_media_type",
        ));
    }
    if let Some(length) = request.headers().get(axum::http::header::CONTENT_LENGTH) {
        let text = length
            .to_str()
            .map_err(|_| ApiError::new("无效的请求长度", 400, "invalid_request"))?;
        let value: i64 = text
            .parse()
            .map_err(|_| ApiError::new("无效的请求长度", 400, "invalid_request"))?;
        if value < 0 {
            return Err(ApiError::new("无效的请求长度", 400, "invalid_request"));
        }
        if value as usize > max_bytes {
            return Err(ApiError::new("请求内容过大", 413, "payload_too_large"));
        }
    }
    let mut buffered: Vec<u8> = Vec::new();
    let mut body = std::mem::take(&mut request).into_body();
    let collect = async {
        while let Some(frame) = body.frame().await {
            let bytes = frame
                .map_err(|_| ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error"))?
                .into_data()
                .map_err(|_| {
                    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
                })?;
            if buffered.len() + bytes.len() > max_bytes {
                return Err(ApiError::new("请求内容过大", 413, "payload_too_large"));
            }
            buffered.extend_from_slice(&bytes);
        }
        Ok(buffered)
    };
    let payload_bytes = tokio::time::timeout(BODY_TIMEOUT, collect)
        .await
        .map_err(|_| ApiError::new("请求超时", 408, "request_timeout"))??;
    let payload: serde_json::Value = serde_json::from_slice(&payload_bytes)
        .map_err(|_| ApiError::new("无效的 JSON", 400, "invalid_json"))?;
    if !payload.is_object() {
        return Err(ApiError::new("请求内容必须是对象", 400, "invalid_request"));
    }
    Ok(payload)
}

/// 原始请求体收集（非 JSON 端点用）：上限内流式累计，超限即拒。
pub async fn raw_body(mut request: Request, max_bytes: usize) -> Result<Vec<u8>, ApiError> {
    let mut buffered: Vec<u8> = Vec::new();
    let mut body = std::mem::take(&mut request).into_body();
    while let Some(frame) = body.frame().await {
        let bytes = frame
            .map_err(|_| ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error"))?
            .into_data()
            .map_err(|_| ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error"))?;
        if buffered.len() + bytes.len() > max_bytes {
            return Err(ApiError::new("请求内容过大", 413, "payload_too_large"));
        }
        buffered.extend_from_slice(&bytes);
    }
    Ok(buffered)
}

// ---- 提取器：origin/媒体类型/形状校验与地址、cookie 解析焊进类型 ----
// 新 handler 一律走这里；漏掉 origin 校验这类安全要求从此不可能（不声明
// JsonPayload 就拿不到 body）。三个都不依赖组装层，纯 Site + 解析规则。

/// 已过 origin/媒体类型/长度/超时/形状校验的 JSON 请求体。
/// 只能做 handler 的最后一个参数（它消费 body）。
pub struct JsonPayload(pub serde_json::Value);

impl<S> FromRequest<S> for JsonPayload
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request(request: Request, _state: &S) -> Result<Self, Self::Rejection> {
        let Some(site) = request.extensions().get::<Site>().cloned() else {
            return Err(internal_error().into_response());
        };
        match json_payload(request, &site.origin).await {
            Ok(payload) => Ok(Self(payload)),
            Err(error) => Err(error.into_response()),
        }
    }
}

/// 客户端地址（限流记账用）。解析规则住 site::client_address_in：
/// ConnectInfo 对端，安全站点下本机回环才认 cf-connecting-ip。
pub struct ClientAddress(pub String);

impl<S> FromRequestParts<S> for ClientAddress
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let Some(site) = parts.extensions.get::<Site>().cloned() else {
            return Err(internal_error().into_response());
        };
        Ok(Self(client_address_in(
            &parts.extensions,
            &parts.headers,
            &site,
        )))
    }
}

/// 会话 cookie 里的原始 token（缺席是 None——语义由 handler 定：
/// logout 对 None 无害，/me 对 None 答 401）。
pub struct CookieToken(pub Option<String>);

impl<S> FromRequestParts<S> for CookieToken
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let Some(site) = parts.extensions.get::<Site>().cloned() else {
            return Err(internal_error().into_response());
        };
        Ok(Self(cookie_value_in(&parts.headers, site.cookie)))
    }
}
