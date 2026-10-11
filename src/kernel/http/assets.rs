//! 静态资源伺服：白名单路径、媒体类型、ETag/Last-Modified 与 304。
//! 整站发送 `Cache-Control: no-store`，
//! ETag 只为条件请求（If-None-Match）服务。

use crate::kernel::http::errors::ApiError;
use axum::body::Body;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use crate::kernel::crypto::sha256;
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

/// 静态资产单一事实源：路由、文件、媒体类型一张表说了算。
/// handler 与路由的生成在 app.rs（组装层），测试清单也从这张表推导——
/// 新增/改名一个资产只许动这里。
pub struct Asset {
    pub route: &'static str,
    pub file: &'static str,
    pub media: &'static str,
}

pub const ASSETS: &[Asset] = &[
    // 共享布景（三页同款）
    Asset { route: "/assets/login-background.css", file: "login-background.css", media: "text/css; charset=utf-8" },
    Asset { route: "/assets/login-background.js", file: "login-background.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/loading-overlay.css", file: "loading-overlay.css", media: "text/css; charset=utf-8" },
    Asset { route: "/assets/loading-overlay.js", file: "loading-overlay.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/identity-badge.js", file: "identity-badge.js", media: "text/javascript; charset=utf-8" },
    // 登录/卡页（frontend 构建产物）
    Asset { route: "/assets/comet-card.css", file: "comet-card.css", media: "text/css; charset=utf-8" },
    Asset { route: "/assets/comet-card.js", file: "comet-card.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/comet-day.webp", file: "comet-day.webp", media: "image/webp" },
    Asset { route: "/assets/comet-night.webp", file: "comet-night.webp", media: "image/webp" },
    Asset { route: "/assets/card-avatar.png", file: "card-avatar.png", media: "image/png" },
    Asset { route: "/assets/card-data/corpus.json", file: "card-data/corpus.json", media: "application/json" },
    Asset { route: "/assets/card-data/events.json", file: "card-data/events.json", media: "application/json" },
    Asset { route: "/assets/card-data/settings.json", file: "card-data/settings.json", media: "application/json" },
    // docs
    Asset { route: "/assets/docs.css", file: "docs.css", media: "text/css; charset=utf-8" },
    Asset { route: "/assets/docs-boot.js", file: "docs-boot.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/docs-live-preview.js", file: "docs-live-preview.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/vendor/cm-core.js", file: "vendor/cm-core.js", media: "text/javascript; charset=utf-8" },
    // plove
    Asset { route: "/assets/plove.css", file: "plove.css", media: "text/css; charset=utf-8" },
    Asset { route: "/assets/plove-blank.js", file: "plove-blank.js", media: "text/javascript; charset=utf-8" },
    Asset { route: "/assets/plove-idle.js", file: "plove-idle.js", media: "text/javascript; charset=utf-8" },
];

pub async fn serve_public(
    public_dir: &std::path::Path,
    relative: &str,
    media_type: &'static str,
    if_none_match: Option<&str>,
) -> Response {
    let path = public_dir.join(relative);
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
