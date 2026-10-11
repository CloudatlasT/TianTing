//! hosting 域·端点：账号录入（cookie 搬家）、台账、续杯、删除、守护进程。
//! 全部管理员门槛（Admin 提取器，与 docs 域同款）——cookie 罐是他人 Google
//! 会话本体，绝不裸奔。面板（plove）经同源 /api/hosting/* 调用。
//!
//! 录入语义与 colab-pilot 现版逐条对齐（同邮箱合并等），三色灯契约不变。

use super::accounts::{AccountMeta, AccountSummary};
use super::daemon::{self, CdpCookie};
use super::protocol::{CookieJar, RpcVerdict};
use crate::app::{Admin, AppState};
use crate::kernel::http::errors::ApiError;
use axum::extract::{Path, Request, State};
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::HostingState;

fn service_unavailable(detail: &str) -> ApiError {
    ApiError::new(detail, 503, "hosting_unavailable")
}

/// 扩展导出的 cookie 数组（Cookie-Editor 等）或已组好的罐对象 → 罐。
/// 域过滤从严：只要 .google.com 正主与 colab 本域——谷歌的 .google.com.sg
/// 寄生副本同名不同值，混进来必 401（plove 面板侧已滤一道，这里再滤一道）。
fn good_domain(domain: &str) -> bool {
    daemon::good_domain(domain)
}

pub fn build_jar(data: &serde_json::Value) -> Option<CookieJar> {
    let mut jar = CookieJar::default();
    if let Some(entries) = data.as_array() {
        for entry in entries {
            let name = entry.get("name")?.as_str()?;
            let value = entry.get("value").and_then(|v| v.as_str())?;
            let domain = entry.get("domain").and_then(|v| v.as_str()).unwrap_or("google.com");
            if !good_domain(domain) {
                continue;
            }
            match name {
                "SAPISID" => jar.SAPISID = value.to_string(),
                "__Secure-1PSID" => jar.__Secure_1PSID = value.to_string(),
                "__Secure-3PSID" => jar.__Secure_3PSID = value.to_string(),
                _ => jar.extra.push((name.to_string(), value.to_string())),
            }
        }
    } else if let Some(object) = data.as_object() {
        jar.SAPISID = object.get("SAPISID").and_then(|v| v.as_str()).unwrap_or_default().to_string();
        jar.__Secure_1PSID = object
            .get("__Secure-1PSID")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        jar.__Secure_3PSID = object
            .get("__Secure-3PSID")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(extra) = object.get("extra").and_then(|v| v.as_object()) {
            jar.extra = extra
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|value| (k.clone(), value.to_string())))
                .collect();
        }
    } else {
        return None;
    }
    jar.is_plausible().then_some(jar)
}

/// CDP 收割的 cookie → 罐（认账域过滤后三主力归位）。
pub fn jar_from_cookies(cookies: Vec<CdpCookie>) -> CookieJar {
    let mut jar = CookieJar::default();
    for cookie in cookies {
        if !good_domain(&cookie.domain) {
            continue;
        }
        match cookie.name.as_str() {
            "SAPISID" => jar.SAPISID = cookie.value,
            "__Secure-1PSID" => jar.__Secure_1PSID = cookie.value,
            "__Secure-3PSID" => jar.__Secure_3PSID = cookie.value,
            _ => jar.extra.push((cookie.name, cookie.value)),
        }
    }
    jar
}

/// 名称牌校验：去首尾空白、禁空、限长——它是短标签，不是档案名。
pub fn sanitize_display_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let len = trimmed.chars().count();
    (!trimmed.is_empty() && len <= 32).then(|| trimmed.to_string())
}

/// 改名（名称牌）：PATCH {"display_name": "..."}。只动显示名，目录名不变
/// （API 路径、同邮箱合并、罐子落盘全不受牵连）。
pub async fn rename_account(
    State(state): State<AppState>,
    _admin: Admin,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let body = match crate::kernel::http::extract::raw_body(request, 4096).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let requested = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|value| {
            value
                .get("display_name")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });
    let Some(display_name) = requested.as_deref().and_then(sanitize_display_name) else {
        return ApiError::new("名称要 1~32 个字", 400, "invalid_fields").into_response();
    };
    let mut meta = state
        .accounts
        .load_meta(&name)
        .unwrap_or_else(|| AccountMeta {
            name: name.clone(),
            ..Default::default()
        });
    meta.display_name = Some(display_name.clone());
    if let Err(detail) = state.accounts.save_meta(&meta) {
        return ApiError::new(&detail, 500, "internal_error").into_response();
    }
    Json(serde_json::json!({ "ok": true, "display_name": display_name })).into_response()
}

/// 验活：网络失败≠会话死亡，只认 AuthDead。
async fn jar_alive(state: &HostingState, jar: &CookieJar) -> Result<bool, String> {
    match state.runtime.user_info_alive(jar).await {
        RpcVerdict::Ok(_) => Ok(true),
        RpcVerdict::AuthDead => Ok(false),
        RpcVerdict::Failed(detail) => Err(detail),
    }
}

/// 续杯（静默保鲜）：该账号的常驻浏览器若活着，收新鲜罐入库并验活；
/// 浏览器没跑则退回罐子快照验活。谷歌轮换 cookie 很快，快照几分钟就陈——
/// 一切生死判断前先走这一步。端点与保鲜调度共用。
pub(crate) async fn refresh_and_validate(
    state: &HostingState,
    name: &str,
) -> Result<(bool, Option<String>, &'static str), ApiError> {
    let port = state.accounts.port_for(name);
    let source;
    let jar = if daemon::debug_alive(port).await {
        let cookies = daemon::harvest_cookies(port)
            .await
            .map_err(|detail| ApiError::new(&detail, 502, "daemon_error"))?;
        let jar = jar_from_cookies(cookies);
        if jar.is_plausible() {
            state
                .accounts
                .save_jar(name, &jar)
                .map_err(|detail| ApiError::new(&detail, 500, "internal_error"))?;
            source = "daemon";
            jar
        } else {
            source = "snapshot";
            state
                .accounts
                .load_jar(name)
                .ok_or_else(|| ApiError::new("该账号还没有罐子", 404, "not_found"))?
        }
    } else {
        source = "snapshot";
        state
            .accounts
            .load_jar(name)
            .ok_or_else(|| ApiError::new("该账号还没有罐子", 404, "not_found"))?
    };
    let alive = jar_alive(state, &jar)
        .await
        .map_err(|detail| ApiError::new(&detail, 502, "upstream_error"))?;
    let email = state.runtime.fetch_email(&jar).await;
    touch_meta(state, name, alive, email.clone());
    Ok((alive, email, source))
}

fn touch_meta(state: &HostingState, name: &str, alive: bool, email: Option<String>) {
    let mut meta = state
        .accounts
        .load_meta(name)
        .unwrap_or_else(|| AccountMeta {
            name: name.to_string(),
            ..Default::default()
        });
    meta.last_validated_at = Some(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    meta.last_alive = Some(alive);
    if email.is_some() {
        meta.email = email;
    }
    let _ = state.accounts.save_meta(&meta);
}

fn hosting<'s>(state: &'s AppState) -> Result<&'s HostingState, Response> {
    state
        .hosting
        .as_ref()
        .ok_or_else(|| service_unavailable("账号托管未初始化（hosting.json/目录缺失？）").into_response())
}

/// 罐子灌入常驻浏览器再收工（"导入即登录"，用户钦定的形态）：粘贴的 cookie
/// 视为一次性种子——开一下**headless** 浏览器把罐灌进 profile，登录态本体
/// 就此"备着"，零可见窗口、不占内存。浏览器已在跑就复用且不关（用户可能
/// 正在用）。幂等 best-effort。
async fn seed_browser(state: &HostingState, name: &str, jar: &CookieJar) -> Result<(), String> {
    let Some(browser) = state.browser_exe.clone() else {
        return Err("未找到 Chrome/Edge（hosting.json 的 browser 可指定路径）".to_string());
    };
    let port = state.accounts.port_for(name);
    let profile = state.accounts.browser_profile_dir(name);
    let was_running = daemon::debug_alive(port).await;
    if !was_running {
        daemon::spawn_daemon(&browser, &profile, port, true).await?;
    }
    daemon::inject_cookies(port, jar).await?;
    if !was_running {
        // 缓一拍再优雅关：给 cookie 落盘留时间
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        daemon::close_daemon(port).await?;
    }
    Ok(())
}

/// 录入（cookie 搬家的落点）：粘贴的罐 → 验活 → 建档/刷新。
/// 同邮箱合并（用户钦定）：库里已有活着的同邮箱账号 → 指认既有账号不新建；
/// 已失效 → 新鲜 incoming 顶上刷新既有账号。灯永远绿在面板指定的条目或
/// 已托管它的条目（面板按 existing 找）。
pub async fn upload_jar(
    State(state): State<AppState>,
    _admin: Admin,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    let body = match crate::kernel::http::extract::raw_body(request, 256 * 1024).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let data: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(data) => data,
        Err(_) => return ApiError::new("cookie 格式不对", 400, "invalid_fields").into_response(),
    };
    let jar = match build_jar(&data) {
        Some(jar) => jar,
        None => {
            return Json(serde_json::json!({
                "ok": false, "alive": false, "detail": "cookie 三主力不全（SAPISID/__Secure-1PSID）",
            }))
            .into_response()
        }
    };

    // 身份：活着才取得到邮箱（网络失败 = None，不阻塞录入）
    let email = state.runtime.fetch_email(&jar).await;
    if let Some(email) = &email {
        let duplicate = state
            .accounts
            .list()
            .into_iter()
            .find(|meta| meta.email.as_deref() == Some(email) && meta.name != name);
        if let Some(dupe) = duplicate {
            // 既有账号的常驻浏览器若活着先续杯（快照几分钟就陈，不能拿旧罐判生死）
            let (dupe_alive, refreshed) = match refresh_and_validate(state, &dupe.name).await {
                Ok((alive, _, source)) => (alive, source == "daemon"),
                Err(_) => (false, false),
            };
            if dupe_alive {
                return Json(serde_json::json!({
                    "ok": true, "alive": true, "duplicate": true,
                    "existing": dupe.name, "email": email,
                }))
                .into_response();
            }
            // 既有账号已死：新鲜罐顶上刷新，顺手把种子灌进它的 profile
            if state.accounts.save_jar(&dupe.name, &jar).is_ok() {
                touch_meta(state, &dupe.name, true, Some(email.clone()));
                if let Err(detail) = seed_browser(state, &dupe.name, &jar).await {
                    tracing::warn!(account = %dupe.name, %detail, "复活灌种失败");
                }
                return Json(serde_json::json!({
                    "ok": true, "alive": true, "duplicate": true,
                    "existing": dupe.name, "email": email, "refreshed": true,
                }))
                .into_response();
            }
            let _ = refreshed;
        }
    }
    let was_new = !state.accounts.has(&name);
    if was_new {
        if let Err(detail) = state.accounts.create(&name) {
            return ApiError::new(&detail, 500, "internal_error").into_response();
        }
    }
    if let Err(detail) = state.accounts.save_jar(&name, &jar) {
        return ApiError::new(&detail, 500, "internal_error").into_response();
    }
    match jar_alive(state, &jar).await {
        Ok(alive) => {
            touch_meta(state, &name, alive, email.clone());
            if was_new {
                // 首次导入：默认名 = 邮箱前缀（没认出邮箱就退回槽位名）
                let mut meta = state.accounts.load_meta(&name).unwrap_or_else(|| AccountMeta {
                    name: name.clone(),
                    ..Default::default()
                });
                if meta.display_name.is_none() {
                    meta.display_name = Some(
                        email
                            .as_ref()
                            .map(|e| e.split('@').next().unwrap_or(&name).to_string())
                            .unwrap_or_else(|| name.clone()),
                    );
                    let _ = state.accounts.save_meta(&meta);
                }
            }
            let mut payload = serde_json::json!({ "ok": true, "alive": alive });
            if alive {
                // 导入即登录（best-effort）：失败不拦录入，登录态本体下次拉起时再补
                match seed_browser(state, &name, &jar).await {
                    Ok(()) => payload["seeded"] = serde_json::json!(true),
                    Err(detail) => {
                        tracing::warn!(account = %name, %detail, "罐子灌入浏览器失败")
                    }
                }
            } else {
                payload["detail"] = serde_json::json!("会话已失效");
            }
            if let Some(email) = email {
                payload["email"] = serde_json::json!(email);
            }
            Json(payload).into_response()
        }
        // 网络问题不当生死判据：如实 502，面板白灯由响应失败路径走
        Err(detail) => ApiError::new(&detail, 502, "upstream_error").into_response(),
    }
}

/// 台账：面板六条槽位的状态灯数据源。
pub async fn list_accounts(State(state): State<AppState>, _admin: Admin) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    let mut summaries = Vec::new();
    for meta in state.accounts.list() {
        let daemon_alive = match meta.debug_port {
            Some(port) => daemon::debug_alive(port).await,
            None => false,
        };
        let state_lamp = if state.accounts.load_jar(&meta.name).is_none() {
            "none"
        } else {
            match meta.last_alive {
                Some(true) => "ready",
                Some(false) => "cooldown",
                None => "unknown",
            }
        };
        summaries.push(AccountSummary {
            name: meta.name,
            email: meta.email,
            display_name: meta.display_name,
            state: state_lamp,
            debug_port: meta.debug_port,
            jar_saved_at: meta.jar_saved_at,
            daemon_alive,
        });
    }
    Json(serde_json::json!({ "accounts": summaries })).into_response()
}

/// 续杯：守护进程活着就收新鲜罐，否则退回快照；各自验活后回灯。
pub async fn refresh(State(state): State<AppState>, _admin: Admin, Path(name): Path<String>) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    match refresh_and_validate(state, &name).await {
        Ok((alive, email, source)) => {
            let mut payload = serde_json::json!({ "ok": true, "alive": alive, "source": source });
            if let Some(email) = email {
                payload["email"] = serde_json::json!(email);
            }
            Json(payload).into_response()
        }
        Err(error) => error.into_response(),
    }
}

/// 删除整套：先优雅关守护进程（profile 落盘），再连根拔目录。
pub async fn delete_account(State(state): State<AppState>, _admin: Admin, Path(name): Path<String>) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let port = state.accounts.port_for(&name);
    if daemon::debug_alive(port).await {
        if let Err(detail) = daemon::close_daemon(port).await {
            return ApiError::new(&detail, 502, "daemon_error").into_response();
        }
        // 给进程一点收尾时间
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    if let Err(detail) = state.accounts.remove(&name) {
        return ApiError::new(&detail, 500, "internal_error").into_response();
    }
    // 浏览器资料住在与账号名解耦的 ASCII 路径，一并连根拔（已在跑的上面关过了）
    let hashed = state.accounts.browser_profile_dir(&name);
    let _ = std::fs::remove_dir_all(hashed.parent().unwrap_or(&hashed));
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// 拉起常驻浏览器（唤醒语义：幂等，已在跑就原样返回端口）。
pub async fn start_daemon(State(state): State<AppState>, _admin: Admin, Path(name): Path<String>) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let Some(browser) = state.browser_exe.clone() else {
        return ApiError::new("未找到 Chrome/Edge（hosting.json 的 browser 可指定路径）", 503, "browser_missing")
            .into_response();
    };
    let port = state.accounts.port_for(&name);
    let profile = state.accounts.browser_profile_dir(&name);
    match daemon::spawn_daemon(&browser, &profile, port, false).await {
        Ok(()) => {
            // 拉起即登录：profile 若还空着（导入时灌种失败/老账号），把当前罐补灌进去
            if let Some(jar) = state.accounts.load_jar(&name) {
                if let Err(detail) = daemon::inject_cookies(port, &jar).await {
                    tracing::warn!(account = %name, %detail, "拉起后补灌罐子失败");
                }
            }
            Json(serde_json::json!({ "ok": true, "port": port })).into_response()
        }
        Err(detail) => ApiError::new(&detail, 502, "daemon_error").into_response(),
    }
}
