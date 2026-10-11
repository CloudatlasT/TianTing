//! JSON 请求体校验：来源、媒体类型、长度上限、超时、形状。

use crate::kernel::http::errors::ApiError;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::time::Duration;

const MAX_BODY_BYTES: usize = 4096;
const BODY_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn json_payload(
    mut request: Request,
    site_origin: &str,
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
        if value as usize > MAX_BODY_BYTES {
            return Err(ApiError::new("请求内容过大", 413, "payload_too_large"));
        }
    }
    let mut buffered: Vec<u8> = Vec::new();
    let mut body = std::mem::take(&mut request).into_body();
    let collect = async {
        while let Some(frame) = body.frame().await {
            let bytes = frame
                .map_err(|_| {
                    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
                })?
                .into_data()
                .map_err(|_| {
                    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
                })?;
            if buffered.len() + bytes.len() > MAX_BODY_BYTES {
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
