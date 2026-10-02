//! 静态资源伺服：白名单路径、媒体类型、ETag/Last-Modified 与 304。
//! 整站仍发送 `Cache-Control: no-store`（与 Python 版契约一致），
//! ETag 只为条件请求（If-None-Match）服务。

use crate::http::errors::ApiError;
use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use crate::crypto::sha256;
use std::time::UNIX_EPOCH;

fn compute_etag(metadata: &std::fs::Metadata) -> String {
    let fingerprint = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let digest = sha256(format!("{fingerprint:x}-{:x}", metadata.len()).as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).take(16).collect();
    format!("\"{hex}\"")
}

fn http_date(metadata: &std::fs::Metadata) -> Option<String> {
    let modified = metadata.modified().ok()?;
    Some(httpdate::fmt_http_date(modified))
}

fn not_modified(etag: &str) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NOT_MODIFIED;
    if let Ok(value) = HeaderValue::from_str(etag) {
        response.headers_mut().insert(header::ETAG, value);
    }
    response
}

pub async fn serve_public(
    state: &crate::http::AppState,
    relative: &str,
    media_type: &'static str,
    if_none_match: Option<&str>,
) -> Response {
    let path = state.public_dir.join(relative);
    let metadata = match tokio::fs::metadata(&path).await {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => return ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error").into_response(),
    };
    let etag = compute_etag(&metadata);
    if let Some(header_value) = if_none_match {
        let matches = header_value
            .split(',')
            .map(|candidate| candidate.trim().trim_start_matches("W/"))
            .any(|candidate| candidate == etag || candidate == "*");
        if matches {
            return not_modified(&etag);
        }
    }
    match tokio::fs::read(&path).await {
        Ok(content) => {
            let mut response = Response::new(Body::from(content));
            let headers = response.headers_mut();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(media_type));
            if let Ok(value) = HeaderValue::from_str(&etag) {
                headers.insert(header::ETAG, value);
            }
            if let Some(date) = http_date(&metadata) {
                if let Ok(value) = HeaderValue::from_str(&date) {
                    headers.insert(header::LAST_MODIFIED, value);
                }
            }
            response
        }
        Err(_) => ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error").into_response(),
    }
}
