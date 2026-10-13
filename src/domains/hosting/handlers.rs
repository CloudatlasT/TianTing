//! hosting 域·端点：账号录入（cookie 搬家）、台账、续杯、删除、守护进程。
//! 全部管理员门槛（Admin 提取器，与 docs 域同款）——cookie 罐是他人 Google
//! 会话本体，绝不裸奔。面板（plove）经同源 /api/hosting/* 调用。
//!
//! 录入语义与 colab-pilot 现版逐条对齐（同邮箱合并等），三色灯契约不变。

use super::accounts::{AccountMeta, AccountSummary};
use super::daemon::{self, CdpCookie};
use super::error::RuntimeFailure;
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

/// 验活 + 续命（续杯 2.0）：请求本身就会收到谷歌下发的新票，接住回写罐子——
/// 罐子从此自己参与轮换，死卡变活卡。网络失败≠会话死亡，只认 AuthDead。
/// 判死不回写：覆盖掉快照等于销毁"最后已知好票"，排障少一条线索。
pub(crate) async fn jar_alive(
    state: &HostingState,
    name: &str,
    jar: &CookieJar,
) -> Result<(bool, CookieJar), RuntimeFailure> {
    let (verdict, updated) = state.runtime.user_info_alive(jar).await;
    let alive = match verdict {
        RpcVerdict::Ok(_) => {
            if updated != *jar {
                let _ = state.accounts.save_jar(name, &updated);
            }
            true
        }
        RpcVerdict::AuthDead => false,
        RpcVerdict::Failed(detail) => return Err(RuntimeFailure::Upstream(detail)),
    };
    Ok((alive, updated))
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
            .map_err(|error| error.to_api())?;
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
    let (alive, jar) = jar_alive(state, name, &jar)
        .await
        .map_err(|error| error.to_api())?;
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

pub(crate) fn hosting<'s>(state: &'s AppState) -> Result<&'s HostingState, Response> {
    state
        .hosting
        .as_ref()
        .ok_or_else(|| service_unavailable("账号托管未初始化（hosting.json/目录缺失？）").into_response())
}

/// 导入事件流的一行（NDJSON）。前端条目逐行吃进当"正在干什么"的日志。
fn emit(tx: &tokio::sync::mpsc::UnboundedSender<String>, step: &str, extra: serde_json::Value) {
    let mut value = serde_json::json!({ "step": step });
    if let (Some(object), Some(rest)) = (value.as_object_mut(), extra.as_object()) {
        for (key, val) in rest {
            object.insert(key.clone(), val.clone());
        }
    }
    let _ = tx.send(value.to_string());
}

/// 常见中文姓单字（默认名去姓用；两段名去尾/首单字姓，三字名去首字姓）
const SURNAME_CHARS: &str = "王李张刘陈杨黄赵吴周徐孙马朱胡郭何高林罗郑梁谢宋唐许韩冯邓曹彭曾肖田董袁潘于蒋蔡余杜叶程苏魏吕丁任沈姚卢姜崔钟谭陆汪范金石廖贾夏傅方白邹孟熊秦邱江尹薛闫段雷侯龙史陶黎贺顾毛郝龚邵万钱严覃武戴莫孔向汤温";

/// 从谷歌资料名里取名（去姓）：「沐雪 苏」去尾字单姓、「苏沐雪」去首字单姓。
/// 拿不准就原样返回——它本来就是用户自己起的名字，去错了比不去糟。
pub fn given_name(profile_name: &str) -> String {
    let tokens: Vec<&str> = profile_name.split_whitespace().collect();
    if tokens.len() == 2 {
        let (first, second) = (tokens[0], tokens[1]);
        let last_char = |s: &str| s.chars().next();
        if second.chars().count() == 1 && last_char(second).is_some_and(|c| SURNAME_CHARS.contains(c))
        {
            return first.to_string();
        }
        if first.chars().count() == 1 && last_char(first).is_some_and(|c| SURNAME_CHARS.contains(c))
        {
            return second.to_string();
        }
        return profile_name.to_string();
    }
    let chars: Vec<char> = profile_name.chars().collect();
    if chars.len() == 3 && SURNAME_CHARS.contains(chars[0]) {
        return chars[1..].iter().collect();
    }
    profile_name.to_string()
}

/// 罐子灌入常驻浏览器再收工（"导入即登录"，用户钦定的形态）：粘贴的 cookie
/// 视为一次性种子——开一下**headless** 浏览器把罐灌进 profile，登录态本体
/// 就此"备着"，零可见窗口、不占内存。顺路去谷歌账号页把用户自己起的名字
/// 读回来（带姓），作为默认名的原料。浏览器已在跑就复用且不关。幂等 best-effort。
async fn seed_browser(
    state: &HostingState,
    name: &str,
    jar: &CookieJar,
    tx: &tokio::sync::mpsc::UnboundedSender<String>,
) -> Result<Option<String>, RuntimeFailure> {
    let Some(browser) = state.browser_exe.clone() else {
        return Err(RuntimeFailure::Daemon(
            "未找到 Chrome/Edge（hosting.json 的 browser 可指定路径）".to_string(),
        ));
    };
    let port = state.accounts.port_for(name);
    let profile = state.accounts.browser_profile_dir(name);
    let was_running = daemon::debug_alive(port).await;
    if !was_running {
        daemon::spawn_daemon(&browser, &profile, port, true).await?;
    }
    daemon::inject_cookies(port, jar).await?;
    // 谷歌账号页只对真实浏览器给真页（纯协议请求被反爬壳打发去登录页），
    // 趁灌完新鲜罐的浏览器还在，把用户自己起的名字读回来
    emit(tx, "harvesting-identity", serde_json::json!({}));
    let pairs = match daemon::page_inner_text(
        port,
        "https://accounts.google.com/SignOutOptions?hl=zh",
    )
    .await
    {
        Ok(text) => daemon::parse_account_pairs(&text),
        Err(_) => Vec::new(),
    };
    if !was_running {
        // 缓一拍再优雅关：给 cookie 落盘留时间
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        daemon::close_daemon(port).await?;
    }
    Ok(pairs.into_iter().next().map(|(display, _)| display).filter(|n| !n.is_empty()))
}

/// 录入流水线（cookie 搬家的落点）：粘贴的罐 → 验活 → 建档/刷新 → 灌种 →
/// 认名。全程经 `tx` 吐 NDJSON 事件（每行一个 JSON），前端条目逐行吃进当
/// "正在干什么"的日志；最终事件 step=done 携带完整契约字段（ok/alive/...）。
/// 同邮箱合并：库里已有活着的同邮箱账号 → 指认既有账号不新建；已失效 →
/// 新鲜 incoming 顶上刷新既有账号。
async fn run_import(
    state: HostingState,
    name: String,
    body: Vec<u8>,
    tx: tokio::sync::mpsc::UnboundedSender<String>,
) {
    let data: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(data) => data,
        Err(_) => {
            emit(&tx, "error", serde_json::json!({ "message": "cookie 格式不对" }));
            emit(&tx, "done", serde_json::json!({ "ok": false, "alive": false, "detail": "cookie 格式不对" }));
            return;
        }
    };
    let Some(jar) = build_jar(&data) else {
        emit(&tx, "error", serde_json::json!({ "message": "cookie 三主力不全（SAPISID/__Secure-1PSID）" }));
        emit(&tx, "done", serde_json::json!({ "ok": false, "alive": false, "detail": "cookie 三主力不全（SAPISID/__Secure-1PSID）" }));
        return;
    };

    emit(&tx, "validating", serde_json::json!({}));
    // 身份：活着才取得到邮箱（网络失败 = None，不阻塞录入）
    let email = state.runtime.fetch_email(&jar).await;
    if let Some(email) = &email {
        let duplicate = state
            .accounts
            .list()
            .into_iter()
            .find(|meta| meta.email.as_deref() == Some(email) && meta.name != name);
        if let Some(dupe) = duplicate {
            emit(&tx, "merged", serde_json::json!({ "existing": dupe.name }));
            // 既有账号的常驻浏览器若活着先续杯（快照几分钟就陈，不能拿旧罐判生死）
            let (dupe_alive, dupe_renewing) = match refresh_and_validate(&state, &dupe.name).await {
                Ok((alive, _, source)) => (alive, source == "daemon"),
                Err(_) => (false, false),
            };
            if dupe_alive {
                emit(&tx, "done", serde_json::json!({
                    "ok": true, "alive": true, "duplicate": true,
                    "existing": dupe.name, "email": email, "renewing": dupe_renewing,
                }));
                return;
            }
            // 既有账号已死：新鲜罐顶上刷新，顺手把种子灌进它的 profile
            if state.accounts.save_jar(&dupe.name, &jar).is_ok() {
                touch_meta(&state, &dupe.name, true, Some(email.clone()));
                if let Err(error) = seed_browser(&state, &dupe.name, &jar, &tx).await {
                    tracing::warn!(account = %dupe.name, error = %error, "复活灌种失败");
                }
                emit(&tx, "done", serde_json::json!({
                    "ok": true, "alive": true, "duplicate": true,
                    "existing": dupe.name, "email": email, "refreshed": true,
                }));
                return;
            }
        }
    }
    let was_new = !state.accounts.has(&name);
    if was_new {
        if let Err(detail) = state.accounts.create(&name) {
            emit(&tx, "error", serde_json::json!({ "message": detail }));
            emit(&tx, "done", serde_json::json!({ "ok": false, "alive": false, "detail": detail }));
            return;
        }
    }
    emit(&tx, "saving", serde_json::json!({}));
    if let Err(detail) = state.accounts.save_jar(&name, &jar) {
        emit(&tx, "error", serde_json::json!({ "message": detail }));
        emit(&tx, "done", serde_json::json!({ "ok": false, "alive": false, "detail": detail }));
        return;
    }
    match jar_alive(&state, &name, &jar).await {
        Ok((alive, fresh_jar)) => {
            touch_meta(&state, &name, alive, email.clone());
            let mut payload = serde_json::json!({ "ok": true, "alive": alive });
            if alive {
                // 导入即登录（best-effort）：失败不拦录入，登录态本体下次拉起时再补。
                // 顺路带回谷歌账号页上用户自己起的名字，给默认名用。
                // 灌的是 jar_alive 回写新票后的罐（最新鲜）
                match seed_browser(&state, &name, &fresh_jar, &tx).await {
                    Ok(profile_name) => {
                        payload["seeded"] = serde_json::json!(true);
                        if was_new {
                            let mut meta = state.accounts.load_meta(&name).unwrap_or_else(|| AccountMeta {
                                name: name.clone(),
                                ..Default::default()
                            });
                            if meta.display_name.is_none() {
                                let derived = profile_name
                                    .map(|full| given_name(&full))
                                    .unwrap_or_else(|| name.clone());
                                meta.display_name = Some(derived.clone());
                                let _ = state.accounts.save_meta(&meta);
                                payload["display_name"] = serde_json::json!(derived);
                            }
                        }
                    }
                    Err(error) => {
                        payload["seeded"] = serde_json::json!(false);
                        tracing::warn!(account = %name, error = %error, "罐子灌入浏览器失败");
                    }
                }
            } else {
                payload["detail"] = serde_json::json!("会话已失效");
            }
            if let Some(email) = email {
                payload["email"] = serde_json::json!(email);
            }
            // 名字绿白的判据（用户钦定的"自产自销"）：罐子刚验活+续命成功 =
            // 天庭在养它（调度器每 20 分钟回写新票），绿；死罐/没养上，白
            payload["renewing"] = serde_json::json!(alive);
            emit(&tx, "done", payload);
        }
        // 网络问题不当生死判据：如实上抛，面板白灯由响应失败路径走
        Err(error) => {
            let detail = error.to_string();
            emit(&tx, "error", serde_json::json!({ "message": detail }));
            emit(&tx, "done", serde_json::json!({ "ok": false, "alive": false, "detail": detail }));
        }
    }
}

/// 从包导入 profile（开通工具的交付物）：请求体 = base64(tgz) 原文。
/// 解包到 .browser/<哈希>/profile（整替换），建档（若无）。NDJSON 同款。
pub async fn profile_import(
    State(state): State<AppState>,
    _admin: Admin,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let hosting = match hosting(&state) {
        Ok(hosting) => hosting.clone(),
        Err(response) => return response,
    };
    let body = match crate::kernel::http::extract::raw_body(request, 64 * 1024 * 1024).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        use base64::Engine as _;
        let text = String::from_utf8_lossy(&body);
        let decoded = match base64::engine::general_purpose::STANDARD.decode(text.trim()) {
            Ok(decoded) => decoded,
            Err(_) => {
                emit(&tx, "error", serde_json::json!({ "message": "包不是合法的 base64" }));
                emit(&tx, "done", serde_json::json!({ "ok": false, "detail": "包不是合法的 base64" }));
                return;
            }
        };
        emit(&tx, "unpacking", serde_json::json!({}));
        // 先解包到旁边的临时目录，成了才换位——直接 remove_dir_all 旧账再解包，
        // 中途失败（磁盘满/包截断）就把账号本体（真登录 profile）毁没了。
        let profile_dir = hosting.accounts.browser_profile_dir(&name);
        let staging = profile_dir.with_extension("importing");
        let _ = std::fs::remove_dir_all(&staging);
        match hosting.accounts.unpack_profile(&decoded, &staging) {
            Ok(count) => {
                let _ = std::fs::remove_dir_all(&profile_dir); // 重导 = 整替换（此刻新账已在手）
                match std::fs::rename(&staging, &profile_dir) {
                    Ok(()) => {
                        if !hosting.accounts.has(&name) {
                            let _ = hosting.accounts.create(&name);
                        }
                        emit(&tx, "done", serde_json::json!({ "ok": true, "imported": count }));
                    }
                    Err(error) => {
                        // 换位失败（极少见）：把新包挪回去，别留 staging 垃圾
                        let detail = format!("profile 换位失败: {error}");
                        match std::fs::rename(&staging, &profile_dir) {
                            Ok(()) => {}
                            Err(_) => {
                                let _ = std::fs::remove_dir_all(&staging);
                            }
                        }
                        emit(&tx, "error", serde_json::json!({ "message": detail }));
                        emit(&tx, "done", serde_json::json!({ "ok": false, "detail": detail }));
                    }
                }
            }
            Err(detail) => {
                let _ = std::fs::remove_dir_all(&staging); // 旧账原地不动
                emit(&tx, "error", serde_json::json!({ "message": detail }));
                emit(&tx, "done", serde_json::json!({ "ok": false, "detail": detail }));
            }
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|line| {
            (
                Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(format!("{line}\n"))),
                rx,
            )
        })
    });
    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
}

/// 录入（cookie 搬家的落点）：NDJSON 事件流响应——每行一个 JSON 事件，
/// 终局事件 step=done 带完整契约。管理员门槛照旧在提取器上。
pub async fn upload_jar(
    State(state): State<AppState>,
    _admin: Admin,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let hosting = match hosting(&state) {
        Ok(hosting) => hosting.clone(),
        Err(response) => return response,
    };
    let body = match crate::kernel::http::extract::raw_body(request, 256 * 1024).await {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    tokio::spawn(run_import(hosting, name, body, tx));
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|line| {
            (
                Ok::<_, std::convert::Infallible>(axum::body::Bytes::from(format!("{line}\n"))),
                rx,
            )
        })
    });
    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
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
        let profile_login = state.accounts.profile_login(&meta.name);
        summaries.push(AccountSummary {
            name: meta.name,
            email: meta.email,
            display_name: meta.display_name,
            state: state_lamp,
            debug_port: meta.debug_port,
            jar_saved_at: meta.jar_saved_at,
            daemon_alive,
            profile_login,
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
        if let Err(error) = daemon::close_daemon(port).await {
            return error.to_api().into_response();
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
    let port = state.accounts.port_for(&name);
    let profile = state.accounts.browser_profile_dir(&name);
    let needs_login = !state.accounts.profile_login(&name);

    // 单一路径：browser 由配置/探测决定（服务器=本机 chrome，开发机=wsl:发行版）
    let Some(browser) = state.browser_exe.clone() else {
        return ApiError::new(
            "浏览器未定位（hosting.json 的 browser：服务器写 google-chrome 路径，开发机写 wsl:发行版）",
            503,
            "browser_missing",
        )
        .into_response();
    };
    match daemon::spawn_daemon(&browser, &profile, port, false).await {
        Ok(()) => {
            // 拉起即登录：profile 还空着（没登录过）才把当前罐补灌进去——
            // profile 里若已有登录痕迹，那是真登录的活卡，拿死罐覆盖等于杀号
            if needs_login {
                if let Some(jar) = state.accounts.load_jar(&name) {
                    if let Err(error) = daemon::inject_cookies(port, &jar).await {
                        tracing::warn!(account = %name, error = %error, "拉起后补灌罐子失败");
                    }
                }
            } else {
                tracing::info!(account = %name, "profile 已有登录痕迹，跳过补灌（保真登录）");
            }
            tracing::info!(account = %name, port, browser = %browser, "守护浏览器拉起");
            // needs_login=true = 该账号还没在"它自己的守护浏览器"里真登录过——
            // 持久化的正道是人在这个窗口里登录一次（私钥落在服务器上，活卡永生）
            Json(
                serde_json::json!({ "ok": true, "port": port, "needs_login": needs_login, "kind": "daemon" }),
            )
            .into_response()
        }
        Err(error) => error.to_api().into_response(),
    }
}

/// 关停常驻浏览器（不删账号）：优雅关 + 兜底清理，profile 照常落盘。
pub async fn stop_daemon(State(state): State<AppState>, _admin: Admin, Path(name): Path<String>) -> Response {
    let state = match hosting(&state) {
        Ok(hosting) => hosting,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let port = state.accounts.port_for(&name);
    let profile = state.accounts.browser_profile_dir(&name);
    if let Err(error) = daemon::stop_daemon(state.browser_exe.as_deref(), &profile, port).await {
        return error.to_api().into_response();
    }
    Json(serde_json::json!({ "ok": true })).into_response()
}

// ── 运行时（第三层·操作层）：colab VM 的列与杀。开机（CreateAssignment）
//    需要 reCAPTCHA 一次性令牌，只有真浏览器+人在场才产得出——它住 screen.rs
//    的登录窗（人在场通道），不在这两个端点的辖区。 ──

fn fresh_jar(state: &HostingState, name: &str) -> Result<CookieJar, ApiError> {
    state
        .accounts
        .load_jar(name)
        .filter(|jar| jar.is_plausible())
        .ok_or_else(|| ApiError::new("该账号还没有可用的罐子（先让管家呼吸一次或导入）", 409, "no_jar"))
}

/// 运行时台账：该账号名下 colab VM 全列（ListAssignments 解析成面板行）。
pub async fn runtime_list(State(state): State<AppState>, _admin: Admin, Path(name): Path<String>) -> Response {
    let state = match hosting(&state) {
        Ok(state) => state,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let jar = match fresh_jar(&state, &name) {
        Ok(jar) => jar,
        Err(response) => return response.into_response(),
    };
    match state.runtime.list_assignments(&jar).await {
        RpcVerdict::Ok(raw) => {
            let rows: Vec<serde_json::Value> = super::protocol::assignments_from_raw(&raw)
                .iter()
                .map(|assignment| {
                    serde_json::json!({
                        "short": assignment.short_name,
                        "name": assignment.name,
                        "runtimeUrl": assignment.runtime_url,
                    })
                })
                .collect();
            Json(serde_json::json!({ "ok": true, "runtimes": rows })).into_response()
        }
        RpcVerdict::AuthDead => ApiError::new("会话已死（罐子过期）——让管家呼吸一次复话", 401, "session_dead").into_response(),
        RpcVerdict::Failed(detail) => RuntimeFailure::Upstream(detail).to_api().into_response(),
    }
}

/// 杀运行时：DeleteAssignment（短名=钥匙，实捕获校准）。幂等——
/// 谷歌对不存在的会话杀第二次也回成功。
pub async fn runtime_stop(
    State(state): State<AppState>,
    _admin: Admin,
    Path((name, short)): Path<(String, String)>,
) -> Response {
    let state = match hosting(&state) {
        Ok(state) => state,
        Err(response) => return response,
    };
    if !state.accounts.has(&name) {
        return ApiError::new("账号不存在", 404, "not_found").into_response();
    }
    let jar = match fresh_jar(&state, &name) {
        Ok(jar) => jar,
        Err(response) => return response.into_response(),
    };
    match state.runtime.delete_assignment(&jar, &short).await {
        RpcVerdict::Ok(_) => {
            tracing::info!(account = %name, runtime = %short, "运行时已杀");
            Json(serde_json::json!({ "ok": true })).into_response()
        }
        RpcVerdict::AuthDead => ApiError::new("会话已死（罐子过期）", 401, "session_dead").into_response(),
        RpcVerdict::Failed(detail) => RuntimeFailure::Upstream(detail).to_api().into_response(),
    }
}
