//! hosting 域端点：账号台账读写 + 会话（浏览器进程）生命周期。
//! 接口一律 Admin（`Admin` 提取器随握手跑，cookie 会带上来）——
//! 账号托管是机房管理员功能，普通用户 403。

use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

use super::browser::BrowserRuntime;
use super::model::{Account, AccountState};
use super::{screen, HostingState};
use crate::app::{Admin, AppState};
use crate::kernel::http::errors::ApiError;
use crate::kernel::http::method_not_allowed;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/hosting/accounts", get(list).post(create))
        .route("/api/hosting/accounts/{id}", delete(delete_account))
        .route(
            "/api/hosting/accounts/{id}/session",
            post(start_session).delete(stop_session),
        )
        .route(
            "/api/hosting/accounts/{id}/screen",
            get(screen::account_screen_socket),
        )
        .route("/api/hosting/sessions", post(open_temp_session))
        .route(
            "/api/hosting/sessions/{id}",
            get(poll_temp_session).delete(close_temp_session),
        )
        .route(
            "/api/hosting/sessions/{id}/screen",
            get(screen::temp_screen_socket),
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
    // 存活中的临时登录会话一并提供：页面刷新会把前端手里的会话号丢掉
    // （只存在 DOM dataset 里），没有这份名单，孤儿会话就再没人认领、
    // 再没人轮询转正，只能等超时收场。前端按 sessionId 恢复绑定。
    let temp_sessions: Vec<u32> = hosting
        .temp_sessions
        .lock()
        .expect("temp lock")
        .keys()
        .copied()
        .collect();
    Ok(Json(
        json!({ "accounts": items, "tempSessions": temp_sessions }),
    ))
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

/// 拉起（或复用）账号的浏览器实例：虚拟屏 + 独立 profile + 独立调试口 + 罐注入。
/// 返回调试口；POST /session 与接屏入口共用——点条目就是要看画面，不该先
/// 让前端「知道状态」再决定拉不拉（缓存状态一脏就只剩一句错误提示）。
pub(crate) async fn ensure_browser(state: &AppState, id: u32) -> Result<u16, ApiError> {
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
    // 槽位内核先接通（跟会话走）：拿到代理端口就接线，起不来直连降级
    let proxy = state
        .mihomo_slots
        .ensure_running(&format!("acc:{id}"))
        .await
        .map(|mixed| format!("127.0.0.1:{mixed}"));
    if !BrowserRuntime::alive(port).await {
        hosting
            .runtime
            .ensure_display()
            .await
            .map_err(|error| runtime_failed("虚拟屏未就绪", &error))?;
        let profile = hosting.store.profile_dir(id);
        hosting
            .runtime
            .spawn(&profile, port, false, proxy.as_deref())
            .await
            .map_err(|error| runtime_failed("浏览器拉起失败", &error))?;
        // 罐注入只在 profile 自己救不回来时才做：spawn 后先探 CDP，profile
        // 已有活的 Google 会话（SID + SAPISID）就跳过——那份是 Chrome 维护的
        // 加密 cookie，带一致性标记；硬注入明文会把好的换成坏的（CookieMismatch）。
        if let Ok(Some(jar)) = hosting.store.read_jar(id) {
            if screen::has_live_session(port).await {
                tracing::info!(account = id, "profile 自带登录态，跳过罐注入");
            } else if let Err(error) = screen::inject_jar(port, &jar).await {
                tracing::warn!(account = id, %error, "cookie 注入失败（继续，靠 profile 兜底）");
            }
        }
    }
    let mut meta = account.meta.clone();
    meta.debug_port = Some(port);
    meta.last_alive = Some(true);
    meta.last_alive_at = Some(now_secs());
    hosting
        .store
        .save_meta(&meta)
        .map_err(|error| storage_failed(&error))?;
    Ok(port)
}

/// POST /accounts/{id}/session：显式拉起（与接屏入口共用同一套）。
async fn start_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let port = ensure_browser(&state, id).await?;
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
    state.mihomo_slots.release(&format!("acc:{id}")).await;
    Ok(Json(json!({ "ok": true })))
}

/// DELETE /api/hosting/accounts/{id}：**归档**（不是物理删除）。
///
/// 语义：这条空间从台账消失，但 profile、jar、meta 原样留在磁盘上，将来取消
/// 归档就能回来。登录不是一次性的成本，误删要能挽回。
/// 先停浏览器再打标记——归档的账号不该继续占进程和槽位。
async fn delete_account(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let account = load_account(hosting, id).await?;
    let port = account.meta.debug_port.unwrap_or_else(|| session_port(id));
    let profile = hosting.store.profile_dir(id);
    // 浏览器没跑时 stop 是幂等的（按 profile 匹配进程，匹配不到直接返回）
    BrowserRuntime::stop(&profile, port)
        .await
        .map_err(|error| runtime_failed("浏览器关停失败", &error))?;
    state.mihomo_slots.release(&format!("acc:{id}")).await;
    hosting
        .store
        .archive(id)
        .map_err(|error| storage_failed(&error))?;
    tracing::info!(account = id, "账号已归档（磁盘保留可以恢复）");
    Ok(Json(json!({ "ok": true, "archived": id })))
}

// ---- 临时登录会话：即关即删，登录成功才转正 ----
// 递增主键只属于正式录入的账号；试登录的浏览器用临时 profile + 独立端口池
// （9500 起），关掉就删干净——不预占槽位、不给未登录的东西发代码名。

/// 临时会话端口：9500 起独立池（正式账号 9300+号，互不相扰）。
fn temp_port(id: u32) -> u16 {
    9500u16.saturating_add((id % 60_000) as u16)
}

/// 开临时登录会话：临时 profile + 独立端口 + 登录页，不碰台账。
async fn open_temp_session(
    State(state): State<AppState>,
    _admin: Admin,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    if !hosting.runtime.available() {
        return Err(ApiError::new(
            "浏览器运行时未就绪（先运行 tools/fetch-browser.sh）",
            503,
            "runtime_missing",
        ));
    }
    hosting
        .runtime
        .ensure_display()
        .await
        .map_err(|error| runtime_failed("虚拟屏未就绪", &error))?;
    let id = hosting.allocate_temp_id();
    let port = temp_port(id);
    // 临时会话同样接内核（登录谷歌本身可能就需要代理）；关会话即关即删
    let proxy = state
        .mihomo_slots
        .ensure_running(&format!("tmp:{id}"))
        .await
        .map(|mixed| format!("127.0.0.1:{mixed}"));
    let profile = hosting.tmp_root().join(id.to_string());
    hosting
        .runtime
        .spawn(&profile, port, false, proxy.as_deref())
        .await
        .map_err(|error| runtime_failed("浏览器拉起失败", &error))?;
    hosting.temp_sessions.lock().expect("temp lock").insert(
        id,
        super::TempSession {
            port,
            profile: profile.clone(),
            created_at: now_secs(),
            last_active_at: now_secs(),
        },
    );
    tracing::info!(session = id, port, "临时登录会话开出");
    Ok(Json(json!({ "sessionId": id, "port": port })))
}

/// 轮询临时会话：查浏览器 cookies，三段齐（登录成功）即转正——
/// 停浏览器 → 分配号 → profile 归位 → 落罐写台账。此刻账号才算「录入」。
/// 轮询间隔钦定 8s：登录动作以分钟计，每次轮询都要开一条 CDP 短连做
/// 全量 Storage.getCookies，多会话并行时成本相乘——3s 没有收益。
async fn poll_temp_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    // 轮询即「人在场」：刷新活跃时间，孤儿收场任务就不会动这个会话。
    // 原子地取出并从注册表移除——三段齐的转正与并发轮询的判重都在这一步
    // 完成：拿不到 = 会话已被并发请求收走（转正/关闭/超时），如实 404。
    // 旧实现「读走判定、转正完才 remove」存在竞态：两个并发轮询同时看到
    // 三段齐，各自 create 账号、各自迁 profile，第二个在 rename 上失败。
    let session = {
        let mut map = hosting.temp_sessions.lock().expect("temp lock");
        map.remove(&id).ok_or_else(|| {
            ApiError::new("临时会话不存在", 404, "session_missing")
        })?
    };

    // 仍在登录中：放回注册表（刷活跃时间），如实回报未转正
    let jar = match screen::harvest_cookies(session.port).await {
        Ok(Some(jar)) => jar,
        outcome => {
            hosting
                .temp_sessions
                .lock()
                .expect("temp lock")
                .insert(id, super::TempSession { last_active_at: now_secs(), ..session });
            let error = match outcome {
                Ok(Some(_)) => unreachable!(),
                Ok(None) => None,
                Err(error) => Some(error),
            };
            let mut reply = json!({ "promoted": false });
            if let Some(error) = error {
                reply["harvestError"] = json!(error);
            }
            return Ok(reply.into());
        }
    };

    // 三段齐 = 登录成功，转正。先停浏览器（SIGTERM，Chrome 落盘后退出）
    BrowserRuntime::stop(&session.profile, session.port)
        .await
        .map_err(|error| runtime_failed("浏览器关停失败", &error))?;
    state.mihomo_slots.release(&format!("tmp:{id}")).await;
    let account = hosting
        .store
        .create(None)
        .map_err(|error| storage_failed(&error))?;
    std::fs::rename(&session.profile, hosting.store.profile_dir(account.meta.id)).map_err(
        |error| {
            let _ = hosting.store.delete(account.meta.id);
            ApiError::new(&format!("profile 归位失败: {error}"), 500, "promote_failed")
        },
    )?;
    hosting
        .store
        .write_jar(account.meta.id, &jar)
        .map_err(|error| storage_failed(&error))?;
    let mut meta = account.meta.clone();
    meta.last_alive = Some(true);
    meta.last_alive_at = Some(now_secs());
    hosting
        .store
        .save_meta(&meta)
        .map_err(|error| storage_failed(&error))?;
    tracing::info!(session = id, account = account.meta.id, "临时会话转正");
    let promoted = load_account(hosting, account.meta.id).await?;
    Ok(Json(
        json!({ "promoted": true, "account": account_json(hosting, &promoted).await }),
    ))
}

/// 关临时会话：杀浏览器 + 删临时 profile——即关即删，台账纹丝不动。
async fn close_temp_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let session = hosting
        .temp_sessions
        .lock()
        .expect("temp lock")
        .remove(&id)
        .ok_or_else(|| ApiError::new("临时会话不存在", 404, "session_missing"))?;
    let _ = BrowserRuntime::stop(&session.profile, session.port).await;
    let _ = std::fs::remove_dir_all(&session.profile);
    state.mihomo_slots.release(&format!("tmp:{id}")).await;
    tracing::info!(session = id, "临时登录会话关闭（即关即删）");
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

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
