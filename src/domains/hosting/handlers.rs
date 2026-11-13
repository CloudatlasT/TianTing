//! hosting 域端点：账号台账读写 + 会话（浏览器进程）生命周期。
//! 接口一律 Admin（`Admin` 提取器随握手跑，cookie 会带上来）——
//! 账号托管是机房管理员功能，普通用户 403。

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::browser::BrowserRuntime;
use super::model::{Account, AccountState};
use super::{screen, HostingState};
use crate::app::{Admin, AppState};
use crate::kernel::http::errors::ApiError;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/hosting/accounts", get(list).post(create))
        .route(
            "/api/hosting/accounts/{id}/session",
            post(start_session).delete(stop_session),
        )
        .route(
            "/api/hosting/accounts/{id}/screen",
            get(screen::screen_socket),
        )
}

/// 账号 JSON：meta + 派生状态。Running 由这里按调试口现探覆盖（不落盘），
/// 探不活的按 meta 里的派生态回。
async fn account_json(hosting: &HostingState, account: &Account) -> Value {
    let mut state = account.state;
    if let Some(port) = account.meta.debug_port {
        if BrowserRuntime::alive(port).await {
            state = AccountState::Running;
        }
    }
    json!({
        "id": account.meta.id,
        "state": state.as_str(),
        "profileLogin": account.profile_login,
        "hasJar": account.has_jar,
        "meta": {
            "displayName": account.meta.display_name,
            "email": account.meta.email,
            "createdAt": account.meta.created_at,
            "debugPort": account.meta.debug_port,
            "lastAlive": account.meta.last_alive,
            "lastAliveAt": account.meta.last_alive_at,
            "lastError": account.meta.last_error,
        },
    })
}

async fn list(State(state): State<AppState>, _admin: Admin) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let accounts = hosting
        .store
        .list()
        .map_err(|error| storage_failed(&error))?;
    let mut items = Vec::with_capacity(accounts.len());
    for account in &accounts {
        items.push(account_json(hosting, account).await);
    }
    Ok(Json(json!({ "accounts": items })))
}

/// 新建账号：分配递增号、建目录。POST 无 body——名字等认领后再补。
async fn create(State(state): State<AppState>, _admin: Admin) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let account = hosting
        .store
        .create(None)
        .map_err(|error| storage_failed(&error))?;
    Ok(Json(
        json!({ "account": account_json(hosting, &account).await }),
    ))
}

/// 会话调试口：按账号 id 派生（9300 起），id 唯一 ⇒ 端口唯一。
/// screen 桥也用它寻址（同一账号同一端口，重启后沿用避免漂移）。
pub(crate) fn session_port(id: u32) -> u16 {
    9300u16.saturating_add((id % 60_000) as u16)
}

async fn load_account(hosting: &HostingState, id: u32) -> Result<Account, ApiError> {
    hosting
        .store
        .get(id)
        .map_err(|error| storage_failed(&error))?
        .ok_or_else(|| ApiError::new("账号不存在", 404, "account_missing"))
}

/// 拉起（或复用）账号的浏览器实例：虚拟屏 + 独立 profile + 独立调试口。
/// 返回时调试口已可达，screen WS 随时能连。
async fn start_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let account = load_account(hosting, id).await?;
    if !hosting.runtime.available() {
        return Err(ApiError::new(
            "浏览器运行时未就绪（先运行 tools/fetch-browser.sh）",
            503,
            "runtime_missing",
        ));
    }
    let port = session_port(id);
    if !BrowserRuntime::alive(port).await {
        hosting
            .runtime
            .ensure_display()
            .await
            .map_err(|error| runtime_failed("虚拟屏未就绪", &error))?;
        let profile = hosting.store.profile_dir(id);
        hosting
            .runtime
            .spawn(&profile, port, false)
            .await
            .map_err(|error| runtime_failed("浏览器拉起失败", &error))?;
    }
    let mut meta = account.meta.clone();
    meta.debug_port = Some(port);
    meta.last_alive = Some(true);
    meta.last_alive_at = Some(now_secs());
    hosting
        .store
        .save_meta(&meta)
        .map_err(|error| storage_failed(&error))?;
    Ok(Json(
        json!({ "ok": true, "port": port, "state": "running" }),
    ))
}

/// 关停账号的浏览器实例（SIGTERM，Chrome 正常落盘后退出）。
async fn stop_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let account = load_account(hosting, id).await?;
    let port = account.meta.debug_port.unwrap_or_else(|| session_port(id));
    let profile = hosting.store.profile_dir(id);
    BrowserRuntime::stop(&profile, port)
        .await
        .map_err(|error| runtime_failed("浏览器关停失败", &error))?;
    let mut meta = account.meta.clone();
    meta.debug_port = None;
    hosting
        .store
        .save_meta(&meta)
        .map_err(|error| storage_failed(&error))?;
    Ok(Json(json!({ "ok": true })))
}

fn storage_failed(error: &super::store::StoreError) -> ApiError {
    tracing::warn!(error = %error, "hosting 存储故障");
    ApiError::new("账号台账读写失败", 500, "storage_error")
}

fn runtime_failed(what: &str, error: &str) -> ApiError {
    tracing::warn!(error = %error, what, "hosting 运行时故障");
    ApiError::new(what, 500, "runtime_error")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
