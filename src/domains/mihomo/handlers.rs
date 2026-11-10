//! mihomo 域端点：订阅台账读写 + 抓取解析。
//! 接口一律登录（CurrentUser 提取器）；抓取、刷新按 IP 限流。

use super::storage_error;
use super::{fetcher, parse, SubscriptionRow, MihomoState};
use crate::app::{AppState, CurrentUser};
use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::extract::{ClientAddress, JsonPayload};
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::Json;

fn summary_json(row: &SubscriptionRow) -> serde_json::Value {
    serde_json::json!({
        "id": row.id,
        "name": row.name,
        "url": row.url,
        "nodeCount": row.node_count,
        "groupCount": row.group_count,
        "fetchedAt": row.fetched_at,
        "updatedAt": row.updated_at,
    })
}

/// 抓取/刷新共享一个 6 次/分/IP 的滑动窗口。
fn rate_limited(state: &MihomoState, address: &str) -> Option<ApiError> {
    state.fetch_limiter.check(address).err().map(|error| {
        ApiError::new("操作太频繁，请稍后再试", 429, "rate_limited")
            .with_header("Retry-After", error.retry_after.to_string())
    })
}

async fn store_result<T, F>(task: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, rusqlite::Error> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || task()).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(error)) => Err(storage_error(error)),
        Err(_) => Err(internal_error()),
    }
}

/// 订阅展示名：取主机名（去 userinfo/端口/www），空了给中性名。
fn host_label(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let authority = authority.rsplit_once('@').map(|(_, tail)| tail).unwrap_or(authority);
    let host = authority.rsplit_once(':').map(|(host, _)| host).unwrap_or(authority);
    let host = host.trim_matches(|c| c == '[' || c == ']');
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() {
        "订阅".to_string()
    } else {
        host.to_string()
    }
}

/// 订阅列表 + 当前激活 id。
pub async fn subs_list(State(state): State<AppState>, _user: CurrentUser) -> Response {
    let rows = match store_result({
        let store = state.mihomo.store.clone();
        move || store.list_subscriptions()
    })
    .await
    {
        Ok(rows) => rows,
        Err(error) => return error.into_response(),
    };
    let active = match store_result({
        let store = state.mihomo.store.clone();
        move || store.active_id()
    })
    .await
    {
        Ok(active) => active,
        Err(error) => return error.into_response(),
    };
    let subs: Vec<serde_json::Value> = rows.iter().map(summary_json).collect();
    Json(serde_json::json!({ "subs": subs, "activeId": active })).into_response()
}

/// 导入订阅：抓取 → 解析 → 落库（同 URL 幂等更新）。返回落库后的摘要。
pub async fn subs_create(
    State(state): State<AppState>,
    _user: CurrentUser,
    address: ClientAddress,
    JsonPayload(payload): JsonPayload,
) -> Response {
    if let Some(error) = rate_limited(&state.mihomo, &address.0) {
        return error.into_response();
    }
    let Some(raw_url) = payload.get("url").and_then(|value| value.as_str()) else {
        return ApiError::new("缺少 url 字段", 400, "invalid_fields").into_response();
    };
    let url = match fetcher::validate_url(raw_url) {
        Ok(url) => url,
        Err(error) => return error.into_response(),
    };
    let fetched = match fetcher::fetch_subscription(&url).await {
        Ok(fetched) => fetched,
        Err(error) => return error.into_response(),
    };
    let parsed = match parse::parse_subscription(&fetched.body) {
        Ok(parsed) => parsed,
        Err(message) => {
            return ApiError::new(&format!("订阅解析失败：{message}"), 502, "upstream_bad")
                .into_response()
        }
    };
    let node_count = parsed.nodes.len() as i64;
    let group_count = parsed.groups.len() as i64;
    let payload_text = match serde_json::to_string(&parsed) {
        Ok(text) => text,
        Err(_) => return internal_error().into_response(),
    };
    let name = host_label(&url);
    let id = uuid::Uuid::new_v4().to_string();
    let userinfo = fetched.userinfo.clone();
    let row = match store_result({
        let store = state.mihomo.store.clone();
        move || store.upsert_subscription(&id, &name, &url, userinfo.as_deref(), &payload_text, node_count, group_count)
    })
    .await
    {
        Ok(row) => row,
        Err(error) => return error.into_response(),
    };
    Json(serde_json::json!({ "sub": summary_json(&row) })).into_response()
}

/// 某订阅的节点与分组（读缓存，不重新抓取）。
pub async fn subs_nodes(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<String>,
) -> Response {
    let row = match store_result({
        let store = state.mihomo.store.clone();
        move || store.get_subscription(&id)
    })
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::new("订阅不存在", 404, "not_found").into_response(),
        Err(error) => return error.into_response(),
    };
    let Some(payload_text) = row.payload.as_deref() else {
        return ApiError::new("订阅尚未抓取到内容", 404, "not_found").into_response();
    };
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_text) else {
        return internal_error().into_response();
    };
    Json(serde_json::json!({
        "id": row.id,
        "name": row.name,
        "url": row.url,
        "nodes": payload.get("nodes").cloned().unwrap_or(serde_json::json!([])),
        "groups": payload.get("groups").cloned().unwrap_or(serde_json::json!([])),
        "userinfo": row.userinfo,
        "fetchedAt": row.fetched_at,
    }))
    .into_response()
}

/// 切换激活订阅。
pub async fn subs_select(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<String>,
) -> Response {
    let exists = match store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        move || store.get_subscription(&id)
    })
    .await
    {
        Ok(found) => found.is_some(),
        Err(error) => return error.into_response(),
    };
    if !exists {
        return ApiError::new("订阅不存在", 404, "not_found").into_response();
    }
    if let Err(error) = store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        move || store.set_active(Some(&id))
    })
    .await
    {
        return error.into_response();
    }
    Json(serde_json::json!({ "activeId": id })).into_response()
}

/// 重新抓取：成功才覆盖 payload，失败保留旧内容。
pub async fn subs_refresh(
    State(state): State<AppState>,
    _user: CurrentUser,
    address: ClientAddress,
    Path(id): Path<String>,
) -> Response {
    if let Some(error) = rate_limited(&state.mihomo, &address.0) {
        return error.into_response();
    }
    let row = match store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        move || store.get_subscription(&id)
    })
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::new("订阅不存在", 404, "not_found").into_response(),
        Err(error) => return error.into_response(),
    };
    let fetched = match fetcher::fetch_subscription(&row.url).await {
        Ok(fetched) => fetched,
        Err(error) => return error.into_response(),
    };
    let parsed = match parse::parse_subscription(&fetched.body) {
        Ok(parsed) => parsed,
        Err(message) => {
            return ApiError::new(&format!("订阅解析失败：{message}"), 502, "upstream_bad")
                .into_response()
        }
    };
    let node_count = parsed.nodes.len() as i64;
    let group_count = parsed.groups.len() as i64;
    let payload_text = match serde_json::to_string(&parsed) {
        Ok(text) => text,
        Err(_) => return internal_error().into_response(),
    };
    let userinfo = fetched.userinfo.clone();
    let name = row.name.clone();
    let url = row.url.clone();
    let updated = match store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        move || store.upsert_subscription(&id, &name, &url, userinfo.as_deref(), &payload_text, node_count, group_count)
    })
    .await
    {
        Ok(row) => row,
        Err(error) => return error.into_response(),
    };
    Json(serde_json::json!({ "sub": summary_json(&updated) })).into_response()
}

/// 重命名订阅（导入后的「起个名吧」一步）。
pub async fn subs_rename(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<String>,
    JsonPayload(payload): JsonPayload,
) -> Response {
    let Some(raw) = payload.get("name").and_then(|value| value.as_str()) else {
        return ApiError::new("缺少 name 字段", 400, "invalid_fields").into_response();
    };
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 24 {
        return ApiError::new("订阅名要 1 到 24 个字", 400, "invalid_fields").into_response();
    }
    let row = match store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        let name = name.to_string();
        move || store.rename_subscription(&id, &name)
    })
    .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return ApiError::new("订阅不存在", 404, "not_found").into_response(),
        Err(error) => return error.into_response(),
    };
    Json(serde_json::json!({ "sub": summary_json(&row) })).into_response()
}

/// 删除订阅；删的是激活订阅时自动回落到剩下最新的。
pub async fn subs_delete(
    State(state): State<AppState>,
    _user: CurrentUser,
    Path(id): Path<String>,
) -> Response {
    let (deleted, active) = match store_result({
        let store = state.mihomo.store.clone();
        let id = id.clone();
        move || store.delete_and_repoint_active(&id)
    })
    .await
    {
        Ok(pair) => pair,
        Err(error) => return error.into_response(),
    };
    if !deleted {
        return ApiError::new("订阅不存在", 404, "not_found").into_response();
    }
    Json(serde_json::json!({ "activeId": active })).into_response()
}
