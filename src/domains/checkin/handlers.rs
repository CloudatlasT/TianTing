//! 签到域端点：卡片快照与签到。限流先行于会话判定（原顺序保留），
//! 会话经 SessionAuthority 端口问询，不摸身份域 store。

use super::rules;
use crate::app::AppState;
use crate::kernel::http::auth::unauthenticated;
use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::extract::json_payload;
use crate::kernel::http::site::{client_address, cookie_value, Site};
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::Json;


fn storage_error(error: rusqlite::Error) -> ApiError {
    tracing::error!(error = %error, "checkin storage failure; responding 500");
    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
}

fn auth_rate_error(error: crate::kernel::limiter::RateLimitError) -> ApiError {
    ApiError::new("请求过于频繁，请稍后再试", 429, "rate_limited")
        .with_header("Retry-After", error.retry_after.max(1).to_string())
}

/// 卡片快照（GET /api/card/snapshot）：签到域全量一次聚合——档案
/// （钱包/银行/经验/称号）+ 今日签到（运势/事件/时间）。字段名与前端
/// CardSnapshot 逐一对齐；未登录 401，与会话域同款契约。
pub async fn card_snapshot(
    State(state): State<AppState>,
    site: Site,
    request: Request,
) -> Response {
    let Some(token) = cookie_value(&request, site.cookie) else {
        return unauthenticated().into_response();
    };
    let user = match state.sessions.user_by_token(&token) {
        Ok(Some(user)) => user,
        Ok(None) => return unauthenticated().into_response(),
        Err(error) => return error.into_response(),
    };
    snapshot_with(&state, &user.id, &user.username).await
}

async fn snapshot_with(state: &AppState, user_id: &str, username: &str) -> Response {
    let store = state.checkin.store.clone();
    let user_id = user_id.to_string();
    let username = username.to_string();
    let today = rules::beijing_today();
    let snapshot =
        tokio::task::spawn_blocking(move || store.snapshot(&user_id, &username, &today)).await;
    match snapshot {
        Ok(Ok(snapshot)) => Json(snapshot).into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 签到（POST /api/card/checkin，体为空对象）：幂等——同日重复请求返回
/// alreadySigned 而非报错，前端照常揭幕。运势按 (用户, 北京日) 确定性生成
/// （原身 fortune.js 种子算法），奖励随当前等级与运势即时结算（signin.js 全语义：
/// 基础区间 × 等级倍率 → 高斯随机；连签跨断即重置、≥3 天有奖金）。
pub async fn card_checkin(State(state): State<AppState>, site: Site, request: Request) -> Response {
    let client = client_address(&request, &site);
    let token = cookie_value(&request, site.cookie);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    if payload.as_object().map(|object| object.len()) != Some(0) {
        return ApiError::new("签到请求应为空对象", 400, "invalid_fields").into_response();
    }
    if let Err(error) = state.checkin.limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let Some(token) = token else {
        return unauthenticated().into_response();
    };
    let user = match state.sessions.user_by_token(&token) {
        Ok(Some(user)) => user,
        Ok(None) => return unauthenticated().into_response(),
        Err(error) => return error.into_response(),
    };
    let store = state.checkin.store.clone();
    let today = rules::beijing_today();
    let midnight = rules::beijing_midnight_ms(&today).unwrap_or_default();
    let luck = rules::daily_luck(&user.id, midnight);
    // signTime 对外契约是 ISO Z 串（前端 cardDate 只认这个形状）；
    // 市场与档案时间戳用北京 RFC3339（市场补偿判断取前 10 位日历日）。
    let signed_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let now_beijing = rules::beijing_now().to_rfc3339();
    let outcome = tokio::task::spawn_blocking(move || {
        store.sign(&user.id, &user.username, &today, &signed_at, &now_beijing, luck)
    })
    .await;
    match outcome {
        Ok(Ok((snapshot, already))) => Json(serde_json::json!({
            "alreadySigned": already,
            "snapshot": snapshot,
        }))
        .into_response(),
        Ok(Err(error)) => storage_error(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 壁纸代理（GET /api/card/wallpaper）：浏览器侧到图源 CDN 可能断（代理/
/// 网络环境各异），服务端取图后同源回传——前端不再依赖第三方域名可达性。
/// 无鉴权（随机装饰图）；失败 502，前端按原契约把壁纸落空、背景留空。
pub async fn wallpaper() -> Response {
    const API: &str = "https://api.yppp.net/pc?return=json";
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        Ok(client) => client,
        Err(error) => {
            tracing::error!(error = %error, "壁纸代理客户端构建失败");
            return internal_error().into_response();
        }
    };
    let meta: serde_json::Value = match client.get(API).send().await {
        Ok(response) if response.status().is_success() => {
            match response.json().await {
                Ok(value) => value,
                Err(_) => {
                    return ApiError::new("壁纸源响应异常", 502, "upstream_bad").into_response()
                }
            }
        }
        _ => return ApiError::new("壁纸源不可达", 502, "upstream_bad").into_response(),
    };
    let Some(image_url) = meta.get("acgurl").and_then(|value| value.as_str()) else {
        return ApiError::new("壁纸源缺少图片地址", 502, "upstream_bad").into_response();
    };
    let image = match client
        .get(image_url)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => response,
        _ => return ApiError::new("壁纸图片不可达", 502, "upstream_bad").into_response(),
    };
    let content_type = image
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.starts_with("image/"))
        .unwrap_or("image/webp")
        .to_string();
    match image.bytes().await {
        Ok(bytes) => (
            [
                (axum::http::header::CONTENT_TYPE, content_type),
                (
                    axum::http::header::CACHE_CONTROL,
                    "no-store".to_string(),
                ),
            ],
            bytes,
        )
            .into_response(),
        Err(error) => {
            tracing::warn!(error = %error, "壁纸图片读取失败");
            ApiError::new("壁纸图片读取失败", 502, "upstream_bad").into_response()
        }
    }
}
