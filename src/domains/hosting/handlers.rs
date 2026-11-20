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
        .route("/api/hosting/keepalive", get(keepalive_status))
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

/// GET /api/hosting/keepalive：保活状态（每账号最近一次心跳、会话短名、错误）。
async fn keepalive_status(
    State(state): State<AppState>,
    _admin: Admin,
) -> Result<Json<Value>, ApiError> {
    let snapshot = state.hosting.keepalive.snapshot();
    let accounts: Vec<Value> = snapshot
        .iter()
        .map(|(id, entry)| {
            json!({
                "id": id,
                "alive": entry.alive,
                "lastTick": entry.last_tick,
                "lastError": entry.last_error,
                "sessions": entry.sessions,
            })
        })
        .collect();
    Ok(Json(json!({
        "intervalSecs": super::keepalive::KEEPALIVE_INTERVAL_SECS,
        "accounts": accounts,
    })))
}

async fn list(State(state): State<AppState>, _admin: Admin) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let accounts = hosting
        .store
        .list()
        .map_err(|error| storage_failed(&error))?;
    // 并行探端口：6 个账号串行探活最坏 6×2s=12s，首屏会明显卡。
    // 每个账号一次 GET /json/version（2s 超时），并发后总耗时 = 最慢那一个。
    let items = futures_util::future::join_all(
        accounts.iter().map(|account| account_json(hosting, account)),
    )
    .await;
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
        // **账号浏览器一律不注入 jar**（2026-11-18 审出的坑）：
        // 1. 注入的明文 cookie 缺 Chrome 的一致性标记，Google 判 CookieMismatch
        //    （11-17 实证：清场注入 = 把好登录态换成坏的）；
        // 2. 旧实现靠 has_live_session 决定注不注，但那个判断有启动时序问题——
        //    刚 spawn 时 CDP 可能还没就绪，误判「没登录」就去注入。
        // profile 是唯一权威：有登录态就直接用，没有就让接屏开登录页让用户重登。
        // jar 只作为「曾经登录过」的线索与协议层续杯燃料，不再往 profile 里灌。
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
    if let Err(error) = hosting
        .runtime
        .spawn(&profile, port, false, proxy.as_deref())
        .await
    {
        // 拉起失败：槽位内核已接上（ensure_running 在前），必须收摊，
        // 否则内核进程挂着一个没人用的代理端口
        state.mihomo_slots.release(&format!("tmp:{id}")).await;
        let _ = std::fs::remove_dir_all(&profile);
        return Err(runtime_failed("浏览器拉起失败", &error));
    }
    hosting.temp_sessions.lock().expect("temp lock").insert(
        id,
        super::TempSession {
            port,
            profile: profile.clone(),
            created_at: now_secs(),
            last_active_at: now_secs(),
            phase: super::TempPhase::Login,
            phase_since: now_secs(),
        },
    );
    tracing::info!(session = id, port, "临时登录会话开出");
    Ok(Json(json!({ "sessionId": id, "port": port })))
}

/// 轮询临时会话：查浏览器 cookies，三段齐（登录成功）即**后台转正**。
///
/// 2026-11-18 用户明确要求：登录完成后页面转后台，不让人盯着等。
/// 分两段：
/// 1. 首次检测到三段齐 → 标记 Saving、立刻回 `saving:true`，前端收起取景框；
/// 2. 落盘/关浏览器/建档在后台任务里跑（Chrome 的 cookie 是 30 秒一批，
///    等它写完再关，否则账号变空壳）。
/// 下一次轮询取最终结果：Promoted(账号) 或 Failed(原因)。
async fn poll_temp_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    let (phase, session) = {
        let mut map = hosting.temp_sessions.lock().expect("temp lock");
        let Some(session) = map.get_mut(&id) else {
            return Err(ApiError::new("临时会话不存在", 404, "session_missing"));
        };
        // 轮询即「人在场」：刷新活跃时间，孤儿收场任务就不会动它
        session.last_active_at = now_secs();
        (session.phase.clone(), session.clone())
    };

    match phase {
        // 后台转正进行中：立即回执（前端显示「正在保存」）。
        // **超时兜底**：后台任务 panic/卡死时不能永远"保存中"——
        // 正常最长约 90s（等落盘 60 + 关浏览器 25），超过 150s 判失败。
        super::TempPhase::Saving => {
            if now_secs().saturating_sub(session.phase_since) > 150 {
                let mut map = hosting.temp_sessions.lock().expect("temp lock");
                if let Some(entry) = map.get_mut(&id) {
                    entry.phase = super::TempPhase::Failed("保存超时，请重新登录".to_string());
                }
                return Err(ApiError::new(
                    "保存超时，请重新登录",
                    500,
                    "session_not_flushed",
                ));
            }
            Ok(Json(json!({ "promoted": false, "saving": true })))
        }
        // 转正完成：交付账号并从注册表移除
        super::TempPhase::Promoted(account_id) => {
            hosting.temp_sessions.lock().expect("temp lock").remove(&id);
            let account = load_account(hosting, account_id).await?;
            Ok(Json(json!({ "promoted": true, "account": account_json(hosting, &account).await })))
        }
        // 转正失败：交付原因并移除
        super::TempPhase::Failed(message) => {
            hosting.temp_sessions.lock().expect("temp lock").remove(&id);
            Err(ApiError::new(&message, 500, "session_not_flushed"))
        }
        super::TempPhase::Login => {
            match screen::harvest_cookies(session.port).await {
                Ok(Some(jar)) => {
                    // 三段齐：同一把锁内判重（防并发双转正），标记 Saving，
                    // 后台接管；本次立即回执，前端不再等落盘窗口
                    let started = {
                        let mut map = hosting.temp_sessions.lock().expect("temp lock");
                        match map.get_mut(&id) {
                            Some(entry) if entry.phase == super::TempPhase::Login => {
                                entry.phase = super::TempPhase::Saving;
                                entry.phase_since = now_secs();
                                true
                            }
                            _ => false,
                        }
                    };
                    if started {
                        let background = state.clone();
                        tokio::spawn(async move {
                            let outcome =
                                promote_temp_session(background.clone(), id, session, jar).await;
                            let mut map =
                                background.hosting.temp_sessions.lock().expect("temp lock");
                            if let Some(entry) = map.get_mut(&id) {
                                entry.phase_since = now_secs();
                                entry.phase = match outcome {
                                    Ok(account_id) => super::TempPhase::Promoted(account_id),
                                    Err(message) => super::TempPhase::Failed(message),
                                };
                            }
                        });
                    }
                    Ok(Json(json!({ "promoted": false, "saving": true })))
                }
                outcome => {
                    let error = match outcome {
                        Ok(Some(_)) => None,
                        Ok(None) => None,
                        Err(error) => Some(error),
                    };
                    let mut reply = json!({ "promoted": false });
                    if let Some(error) = error {
                        reply["harvestError"] = json!(error);
                    }
                    Ok(reply.into())
                }
            }
        }
    }
}

/// 后台转正：等 Chrome 把 cookie 落盘 → 关浏览器 → 建档 → profile 归位。
/// 返回账号 id；失败返回人话原因（前端下次轮询显示）。
async fn promote_temp_session(
    state: AppState,
    id: u32,
    session: super::TempSession,
    jar: super::model::CookieJar,
) -> Result<u32, String> {
    let hosting = &state.hosting;
    // 等 Chrome 批量落盘：cookie 约 30 秒一批（2026-11-18 实测），
    // 关早了那批就丢，账号变空壳
    let flush_deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < flush_deadline {
        if profile_session_flushed(&session.profile) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    if let Err(error) = BrowserRuntime::stop(&session.profile, session.port).await {
        tracing::warn!(%error, "转正关停浏览器失败");
        let _ = std::fs::remove_dir_all(&session.profile);
        return Err("浏览器关停失败".to_string());
    }
    state.mihomo_slots.release(&format!("tmp:{id}")).await;
    if !profile_session_flushed(&session.profile) {
        tracing::warn!(session = id, "profile 登录态未落盘，拒绝转正");
        // 落盘失败：临时 profile 已是废料（登录态没保存），清掉不留垃圾
        let _ = std::fs::remove_dir_all(&session.profile);
        return Err("登录态没有保存成功（浏览器未把 cookie 落盘），请重新登录".to_string());
    }
    let account = hosting.store.create(None).map_err(|error| {
        tracing::warn!(%error, "转正建档失败");
        "账号台账读写失败".to_string()
    })?;
    if let Err(error) =
        std::fs::rename(&session.profile, hosting.store.profile_dir(account.meta.id))
    {
        let _ = hosting.store.delete(account.meta.id);
        return Err(format!("profile 归位失败: {error}"));
    }
    hosting
        .store
        .write_jar(account.meta.id, &jar)
        .map_err(|error| {
            tracing::warn!(%error, "转正落罐失败");
            "cookie 落盘失败".to_string()
        })?;
    let mut meta = account.meta.clone();
    meta.last_alive = Some(true);
    meta.last_alive_at = Some(now_secs());
    let _ = hosting.store.save_meta(&meta);
    tracing::info!(session = id, account = account.meta.id, "临时会话转正（后台）");
    Ok(account.meta.id)
}

/// 关临时会话：杀浏览器 + 删临时 profile——即关即删，台账纹丝不动。
async fn close_temp_session(
    State(state): State<AppState>,
    _admin: Admin,
    Path(id): Path<u32>,
) -> Result<Json<Value>, ApiError> {
    let hosting = &state.hosting;
    // 先看一眼阶段：后台转正进行中（Saving）或已完成（Promoted）时不能
    // 「即关即删」——那会与后台任务的 rename/落罐撞车，或把刚转正的
    // profile 删掉。让前端等结果，或直接去看台账。
    {
        let map = hosting.temp_sessions.lock().expect("temp lock");
        match map.get(&id).map(|entry| entry.phase.clone()) {
            Some(super::TempPhase::Saving) => {
                return Err(ApiError::new(
                    "登录态正在保存，请稍候",
                    409,
                    "session_saving",
                ));
            }
            Some(super::TempPhase::Promoted(_)) => {
                return Err(ApiError::new(
                    "已转正为正式账号，请刷新台账",
                    409,
                    "session_promoted",
                ));
            }
            _ => {}
        }
    }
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

/// 转正前的硬校验：profile 的 Cookies 库必须真的含会话三段。
/// stop 走 CDP 优雅关是为了让 Chrome 落盘；落盘失败时账号会变成"面板亮着
/// 但浏览器打不开 colab"的空壳（2026-11-18 用户踩了三次）。这里读磁盘说话：
/// 没有会话段就把警告写进 meta，让面板能如实显示，而不是骗人。
fn profile_session_flushed(profile: &std::path::Path) -> bool {
    let db = profile.join("Default/Cookies");
    let Ok(connection) = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return false;
    };
    // Chrome 正在写 cookie 时持有写锁：只读打开也可能被挡。给 3 秒忙等，
    // 避免把「暂时锁着」误判成「没落盘」（会白拒一次转正）。
    let _ = connection.busy_timeout(std::time::Duration::from_secs(3));
    let count: i64 = connection
        .query_row(
            "SELECT count(*) FROM cookies WHERE name IN ('SAPISID','__Secure-1PSID','__Secure-3PSID')",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0);
    count >= 3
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
