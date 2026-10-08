//! 业务端点：注册、登录、验证码、会话查询、退出。
//! 并发槽位与旧会话撤销的顺序固定。

use crate::domain::model::AuthSuccess;
use crate::http::errors::{internal_error, ApiError};
use crate::http::extract::json_payload;
use crate::http::picgo;
use crate::http::site::{client_address, cookie_value};
use crate::limiter::RateLimitError;
use crate::mail::{MailDeliveryError, Mailer};
use crate::storage::{IdentityStore, StoreError};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use http_body_util::BodyExt;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Semaphore;

const SESSION_TTL: f64 = 7.0 * 24.0 * 60.0 * 60.0;

pub struct Session {
    pub store: Arc<IdentityStore>,
    pub limiter: Arc<crate::limiter::AuthRateLimiter>,
    pub mailer: Arc<dyn Mailer>,
    pub password_slots: Arc<Semaphore>,
    pub mail_slots: Arc<Semaphore>,
}

impl From<&crate::http::AppState> for Session {
    fn from(state: &crate::http::AppState) -> Self {
        Self {
            store: state.store.clone(),
            limiter: state.limiter.clone(),
            mailer: state.mailer.clone(),
            password_slots: state.password_slots.clone(),
            mail_slots: state.mail_slots.clone(),
        }
    }
}

fn set_session_cookie(site: &crate::http::site::Site, token: &str) -> HeaderValue {
    let mut value = format!(
        "{}={}; Max-Age={}; Path=/; HttpOnly; SameSite=Lax",
        site.cookie, token, SESSION_TTL as u64
    );
    if site.secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("session cookie value is header-safe")
}

fn delete_session_cookie(site: &crate::http::site::Site) -> HeaderValue {
    let mut value = format!(
        "{}=; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=0; Path=/; HttpOnly; SameSite=Lax",
        site.cookie
    );
    if site.secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("cookie deletion value is header-safe")
}

fn auth_rate_error(error: RateLimitError) -> ApiError {
    ApiError::new("请求过于频繁，请稍后再试", 429, "rate_limited")
        .with_header("Retry-After", error.retry_after.max(1).to_string())
}

async fn authenticate(
    session: Session,
    request: Request,
    email_required: bool,
    success_status: StatusCode,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let client = client_address(&request, &site);
    let old_token = cookie_value(&request, site.cookie);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    let expected: HashSet<String> = if email_required {
        ["username", "password", "email", "code"]
            .into_iter()
            .map(String::from)
            .collect()
    } else {
        ["username", "password"]
            .into_iter()
            .map(String::from)
            .collect()
    };
    let provided: HashSet<String> = payload
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default();
    if provided != expected {
        let message = if email_required {
            "请提供用户名、QQ 邮箱、验证码和密码"
        } else {
            "请提供用户名或邮箱，以及密码"
        };
        return ApiError::new(message, 400, "invalid_fields").into_response();
    }
    if let Err(error) = session.limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let slot = match session.password_slots.clone().try_acquire_owned() {
        Ok(slot) => slot,
        Err(_) => {
            return ApiError::new("服务繁忙，请稍后重试。", 503, "auth_busy")
                .with_header("Retry-After", "1".to_string())
                .into_response()
        }
    };
    let store = session.store.clone();
    let null = serde_json::Value::Null;
    let email_value = payload.get("email").cloned().unwrap_or(null.clone());
    let code_value = payload.get("code").cloned().unwrap_or(null.clone());
    let username_value = payload.get("username").cloned().unwrap_or(null.clone());
    let password_value = payload.get("password").cloned().unwrap_or(null);
    let outcome = tokio::task::spawn_blocking(move || -> Result<AuthSuccess, ApiError> {
        let result = if email_required {
            store.register(&username_value, &password_value, &email_value, &code_value)
        } else {
            store.login(&username_value, &password_value)
        };
        let success = result.map_err(ApiError::from)?;
        if let Some(old) = old_token {
            store.logout(&old)?;
        }
        Ok(success)
    })
    .await;
    drop(slot);
    match outcome {
        Ok(Ok(success)) => {
            let AuthSuccess { user, token } = success;
            let mut response =
                (success_status, Json(serde_json::json!({ "user": user }))).into_response();
            response
                .headers_mut()
                .insert(header::SET_COOKIE, set_session_cookie(&site, &token));
            response
        }
        Ok(Err(error)) => error.into_response(),
        Err(_) => internal_error().into_response(),
    }
}

pub async fn register(State(state): State<crate::http::AppState>, request: Request) -> Response {
    authenticate(Session::from(&state), request, true, StatusCode::CREATED).await
}

pub async fn login(State(state): State<crate::http::AppState>, request: Request) -> Response {
    authenticate(Session::from(&state), request, false, StatusCode::OK).await
}

enum DeliveryFailure {
    Mail(MailDeliveryError),
    Store(StoreError),
}

impl From<MailDeliveryError> for DeliveryFailure {
    fn from(error: MailDeliveryError) -> Self {
        DeliveryFailure::Mail(error)
    }
}

impl From<StoreError> for DeliveryFailure {
    fn from(error: StoreError) -> Self {
        DeliveryFailure::Store(error)
    }
}

pub async fn email_code(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let client = client_address(&request, &site);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    // 允许 {"email"} 或 {"email","username"}：username 仅用于邮件内展示名。
    let keys = payload.as_object().map(|object| object.len());
    let has_email = payload.get("email").is_some();
    let valid = match keys {
        Some(1) => has_email,
        Some(2) => has_email && payload.get("username").is_some(),
        _ => false,
    };
    if !valid {
        return ApiError::new("请提供 QQ 邮箱", 400, "invalid_fields").into_response();
    }
    if let Err(error) = Session::from(&state).limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let session = Session::from(&state);
    let slot = match session.mail_slots.clone().try_acquire_owned() {
        Ok(slot) => slot,
        Err(_) => {
            return ApiError::new("发送繁忙，请稍后重试。", 503, "email_busy")
                .with_header("Retry-After", "10".to_string())
                .into_response()
        }
    };
    let store = session.store.clone();
    let mailer = session.mailer.clone();
    let email_value = payload.get("email").cloned().unwrap_or(serde_json::Value::Null);
    let username_value = payload
        .get("username")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let delivery = tokio::task::spawn_blocking(move || {
        if !mailer.ready() {
            return Err(DeliveryFailure::Mail(MailDeliveryError::default()));
        }
        let issued = store.issue_email_code(&email_value, &client)?;
        let issued_email = issued["email"].as_str().unwrap_or_default().to_string();
        let display_name =
            crate::mail::resolve_display_name(username_value.as_deref(), &issued_email);
        mailer.send_code(
            &issued_email,
            issued["code"].as_str().unwrap_or_default(),
            &display_name,
        )?;
        store.complete_email_delivery(issued["request_id"].as_str().unwrap_or_default(), true)?;
        Ok(())
    })
    .await;
    drop(slot);
    match delivery {
        Ok(Ok(())) => Json(serde_json::json!({
            "ok": true,
            "retryAfter": 60,
            "expiresIn": crate::storage::EMAIL_CODE_TTL as u64,
        }))
        .into_response(),
        Ok(Err(DeliveryFailure::Mail(error))) => ApiError::new(&error.to_string(), 503, "email_unavailable")
            .with_header("Retry-After", error.retry_after.to_string())
            .into_response(),
        Ok(Err(DeliveryFailure::Store(error))) => ApiError::from(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 用户名占用静默检索（注册表单防撞名）。只回答"是否已被占用"：
/// 形状不合法一律返回未占用——半截输入不亮红叉，完整校验由提交时负责。
pub async fn username_check(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let client = client_address(&request, &site);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    let raw = payload
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("username"))
        .and_then(serde_json::Value::as_str);
    let Some(raw) = raw else {
        return ApiError::new("请提供用户名", 400, "invalid_fields").into_response();
    };
    if let Err(error) = state.username_limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let candidate = serde_json::Value::String(raw.to_string());
    let (available, reason) = match crate::domain::validation::Username::parse(&candidate) {
        Ok(username) => match state.store.username_taken(username.key()) {
            Ok(true) => (false, Some("该用户名已被使用。")),
            Ok(false) => (true, None),
            Err(error) => return ApiError::from(error).into_response(),
        },
        Err(_) => (true, None),
    };
    let mut body = serde_json::json!({ "ok": true, "available": available });
    if let Some(reason) = reason {
        body["reason"] = serde_json::json!(reason);
    }
    Json(body).into_response()
}

pub async fn me(State(state): State<crate::http::AppState>, request: Request) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };
    let store = state.store.clone();
    match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => Json(serde_json::json!({ "user": user.to_json() })).into_response(),
        Ok(Ok(None)) | Ok(Err(StoreError::Domain(_))) => {
            ApiError::new("请先登录", 401, "unauthenticated").into_response()
        }
        Ok(Err(error)) => ApiError::from(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

pub async fn logout(State(state): State<crate::http::AppState>, request: Request) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let token = cookie_value(&request, site.cookie);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    if payload.as_object().map(|object| object.len()) != Some(0) {
        return ApiError::new("退出请求应为空对象", 400, "invalid_fields").into_response();
    }
    if let Some(token) = token {
        let store = state.store.clone();
        let removal = tokio::task::spawn_blocking(move || store.logout(&token)).await;
        match removal {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return ApiError::from(error).into_response(),
            Err(_) => return internal_error().into_response(),
        }
    }
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, delete_session_cookie(&site));
    response
}

/// 卡片快照（GET /api/card/snapshot）：签到域全量一次聚合——档案
/// （钱包/银行/经验/称号）+ 今日签到（运势/事件/时间）。字段名与前端
/// CardSnapshot 逐一对齐；未登录 401，与会话域同款契约。
pub async fn card_snapshot(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };
    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        Ok(Ok(None)) | Ok(Err(StoreError::Domain(_))) => {
            return ApiError::new("请先登录", 401, "unauthenticated").into_response();
        }
        Ok(Err(error)) => return ApiError::from(error).into_response(),
        Err(_) => return internal_error().into_response(),
    };
    let fortune = state.fortune.clone();
    let today = crate::domain::fortune::beijing_today();
    let snapshot =
        tokio::task::spawn_blocking(move || fortune.snapshot(&user.id, &user.username, &today))
            .await;
    match snapshot {
        Ok(Ok(snapshot)) => Json(snapshot).into_response(),
        Ok(Err(error)) => ApiError::from(StoreError::from(error)).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 签到（POST /api/card/checkin，体为空对象）：幂等——同日重复请求返回
/// alreadySigned 而非报错，前端照常揭幕。运势按 (用户, 北京日) 确定性生成
/// （原身 fortune.js 种子算法），奖励随当前等级与运势即时结算（signin.js 全语义：
/// 基础区间 × 等级倍率 → 高斯随机；连签跨断即重置、≥3 天有奖金）。
pub async fn card_checkin(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let client = client_address(&request, &site);
    let token = cookie_value(&request, site.cookie);
    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };
    if payload.as_object().map(|object| object.len()) != Some(0) {
        return ApiError::new("签到请求应为空对象", 400, "invalid_fields").into_response();
    }
    if let Err(error) = state.card_limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let Some(token) = token else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };
    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        Ok(Ok(None)) | Ok(Err(StoreError::Domain(_))) => {
            return ApiError::new("请先登录", 401, "unauthenticated").into_response();
        }
        Ok(Err(error)) => return ApiError::from(error).into_response(),
        Err(_) => return internal_error().into_response(),
    };
    let fortune = state.fortune.clone();
    let today = crate::domain::fortune::beijing_today();
    let midnight = crate::domain::fortune::beijing_midnight_ms(&today).unwrap_or_default();
    let luck = crate::domain::fortune::daily_luck(&user.id, midnight);
    // signTime 对外契约是 ISO Z 串（前端 cardDate 只认这个形状）；
    // 市场与档案时间戳用北京 RFC3339（市场补偿判断取前 10 位日历日）。
    let signed_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let now_beijing = crate::domain::fortune::beijing_now().to_rfc3339();
    let outcome = tokio::task::spawn_blocking(move || {
        fortune.sign(&user.id, &user.username, &today, &signed_at, &now_beijing, luck)
    })
    .await;
    match outcome {
        Ok(Ok((snapshot, already))) => Json(serde_json::json!({
            "alreadySigned": already,
            "snapshot": snapshot,
        }))
        .into_response(),
        Ok(Err(error)) => ApiError::from(StoreError::from(error)).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 获取中枢台栏目列表（公开可读，附带当前用户是否为管理员的权限指示）
pub async fn plove_get_content(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let site = request.extensions().get::<crate::http::site::Site>().cloned();
    let is_admin = if let Some(site) = site {
        if let Some(token) = cookie_value(&request, site.cookie) {
            let store = state.store.clone();
            tokio::task::spawn_blocking(move || store.get_user(&token))
                .await
                .ok()
                .and_then(|res| res.ok().flatten())
                .map(|user| user.username == crate::storage::ADMIN_USERNAME)
                .unwrap_or(false)
        } else {
            false
        }
    } else {
        false
    };

    let plove = state.plove.clone();
    let sections = tokio::task::spawn_blocking(move || plove.list_sections())
        .await
        .ok()
        .and_then(|res| res.ok())
        .unwrap_or_default();

    let sections: Vec<serde_json::Value> = sections
        .into_iter()
        .map(|section| {
            serde_json::json!({
                "id": section.id,
                "title": section.title,
                "subtitle": section.subtitle,
                "content": section.content,
            })
        })
        .collect();

    Json(serde_json::json!({
        "sections": sections,
        "can_edit": is_admin,
    }))
    .into_response()
}

/// 保存中枢台栏目（仅管理员苏迁安硬鉴权可写）：
/// 带 id 更新已有栏目，不带 id（或 id 不存在）新建并返回真实 id
pub async fn plove_save_content(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };

    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(content) = payload.get("content").and_then(|v| v.as_str()) else {
        return ApiError::new("缺少 content 字段", 400, "invalid_fields").into_response();
    };
    let content = content.to_string();
    let title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let subtitle = payload
        .get("subtitle")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let section_id = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string());
    // 新建栏目可带插入位（前端拖拽排序后首存落位用）
    let position = payload
        .get("position")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize);

    if content.len() > 100_000 {
        return ApiError::new("内容超出最大长度限制", 400, "content_too_large").into_response();
    }
    if title.chars().count() > 100 || subtitle.chars().count() > 100 {
        return ApiError::new("标题或副标题过长", 400, "invalid_fields").into_response();
    }

    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        _ => return ApiError::new("用户状态无效", 401, "unauthenticated").into_response(),
    };

    // 硬鉴权：仅苏迁安可写
    if user.username != crate::storage::ADMIN_USERNAME {
        return ApiError::new("仅管理员拥有中枢台编辑权限", 403, "forbidden").into_response();
    }

    let plove = state.plove.clone();
    let save_res = tokio::task::spawn_blocking(move || {
        if let Some(id) = section_id {
            if plove.update_section(&id, &title, &subtitle, &content)? {
                return Ok(id);
            }
        }
        plove.create_section(&title, &subtitle, &content, position)
    })
    .await;

    match save_res {
        Ok(Ok(id)) => Json(serde_json::json!({ "ok": true, "id": id })).into_response(),
        Ok(Err(_)) | Err(_) => {
            ApiError::new("保存失败，请稍后重试", 500, "save_error").into_response()
        }
    }
}

/// 重排中枢台栏目（仅管理员）：按给定 id 顺序落 position
pub async fn plove_reorder_sections(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };

    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(raw_ids) = payload.get("ids").and_then(|v| v.as_array()) else {
        return ApiError::new("缺少 ids 字段", 400, "invalid_fields").into_response();
    };
    let ids: Vec<String> = raw_ids
        .iter()
        .filter_map(|v| v.as_str().map(|s| s.to_string()))
        .collect();

    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        _ => return ApiError::new("用户状态无效", 401, "unauthenticated").into_response(),
    };

    // 硬鉴权：仅苏迁安可写
    if user.username != crate::storage::ADMIN_USERNAME {
        return ApiError::new("仅管理员拥有中枢台编辑权限", 403, "forbidden").into_response();
    }

    let plove = state.plove.clone();
    let reorder_res = tokio::task::spawn_blocking(move || plove.reorder_sections(&ids)).await;

    match reorder_res {
        Ok(Ok(())) => Json(serde_json::json!({ "ok": true })).into_response(),
        _ => ApiError::new("重排失败，请稍后重试", 500, "save_error").into_response(),
    }
}

/// 删除中枢台栏目（仅管理员苏迁安硬鉴权可删）：底层归档并非真删——
/// 数据留底（archived=1），uuid 行各归各、同名栏互不覆盖；可走 restore 解档。
/// id 不存在视作已删成（幂等，重复拽删不报错）
pub async fn plove_delete_section(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };

    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(section_id) = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 id 字段", 400, "invalid_fields").into_response();
    };

    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        _ => return ApiError::new("用户状态无效", 401, "unauthenticated").into_response(),
    };

    // 硬鉴权：仅苏迁安可写
    if user.username != crate::storage::ADMIN_USERNAME {
        return ApiError::new("仅管理员拥有中枢台编辑权限", 403, "forbidden").into_response();
    }

    let plove = state.plove.clone();
    let delete_res = tokio::task::spawn_blocking(move || plove.archive_section(&section_id)).await;

    match delete_res {
        Ok(Ok(_)) => Json(serde_json::json!({ "ok": true })).into_response(),
        _ => ApiError::new("删除失败，请稍后重试", 500, "save_error").into_response(),
    }
}

/// 解档归档栏目（仅管理员）：按 id 解档并放回指定位，返回该栏身份。
/// 撤回窗口内原行原样找回，不产生新 id
pub async fn plove_restore_section(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };

    let payload = match json_payload(request, &site.origin).await {
        Ok(payload) => payload,
        Err(error) => return error.into_response(),
    };

    let Some(section_id) = payload
        .get("id")
        .and_then(|v| v.as_str())
        .map(|v| v.to_string())
    else {
        return ApiError::new("缺少 id 字段", 400, "invalid_fields").into_response();
    };
    let position = payload.get("position").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        _ => return ApiError::new("用户状态无效", 401, "unauthenticated").into_response(),
    };

    // 硬鉴权：仅苏迁安可写
    if user.username != crate::storage::ADMIN_USERNAME {
        return ApiError::new("仅管理员拥有中枢台编辑权限", 403, "forbidden").into_response();
    }

    let plove = state.plove.clone();
    let restore_id = section_id.clone();
    let restore_res =
        tokio::task::spawn_blocking(move || plove.restore_section(&restore_id, position)).await;

    match restore_res {
        Ok(Ok(true)) => {
            Json(serde_json::json!({ "ok": true, "id": section_id })).into_response()
        }
        Ok(Ok(false)) => {
            // 已不在档（从未归档或再次解档）：让客户端走新建兜底
            Json(serde_json::json!({ "ok": false })).into_response()
        }
        _ => ApiError::new("找回失败，请稍后重试", 500, "save_error").into_response(),
    }
}


// ---------- 图片域：上传转传 + 中转分发 ----------

/// 图片上传单图上限 8MB（登录管理员，服务端转传图床，浏览器不直连）
const IMAGE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// 魔数校验：png / jpeg / gif / webp 四种，不信请求头自报的 Content-Type
fn sniff_image_mime(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(("image/png", "png")),
        [0xFF, 0xD8, 0xFF, ..] => Some(("image/jpeg", "jpg")),
        [b'G', b'I', b'F', b'8', ..] => Some(("image/gif", "gif")),
        [b'R', b'I', b'F', b'F', .., b'W', b'E', b'B', b'P'] => Some(("image/webp", "webp")),
        _ => None,
    }
}

/// 名字净化：字母/数字/中文/连字符/下划线/点，1..=60 字符；空缺则自动命名
fn sanitize_image_name(raw: Option<&str>) -> String {
    let cleaned: String = raw
        .unwrap_or("")
        .chars()
        .filter(|c| {
            c.is_alphanumeric() || matches!(c, '-' | '_' | '.')
        })
        .take(60)
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| matches!(c, '-' | '.' | '_')).to_string();
    if trimmed.is_empty() {
        format!("图-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"))
    } else {
        trimmed
    }
}

/// 上传图片（仅管理员）：收图字节 → 登记（查重定名）→ 服务端转传图床 →
/// 补链激活 → 返回最终名字与站内短链。图字节经 localhost/家宽上行，
/// 服务器公网带宽与图床直链分发互不沾边。
pub async fn plove_upload_image(
    State(state): State<crate::http::AppState>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let origin_ok = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == site.origin);
    if !origin_ok {
        return ApiError::new("请求来源不被允许", 403, "invalid_origin").into_response();
    }
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };
    let store = state.store.clone();
    let user = match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => user,
        _ => return ApiError::new("用户状态无效", 401, "unauthenticated").into_response(),
    };
    if user.username != crate::storage::ADMIN_USERNAME {
        return ApiError::new("仅管理员拥有中枢台编辑权限", 403, "forbidden").into_response();
    }

    // 宽高由前端首次接触时读出（createImageBitmap），此后渲染只查库
    let query = request.uri().query().unwrap_or("");
    let mut name_raw = None;
    let mut width = 0i64;
    let mut height = 0i64;
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        match key {
            "name" => name_raw = Some(percent_decode(value)),
            "width" => width = value.parse().unwrap_or(0),
            "height" => height = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if !(1..=20000).contains(&width) || !(1..=20000).contains(&height) {
        return ApiError::new("缺少有效的图片宽高", 400, "invalid_fields").into_response();
    }

    // 收图字节（上限 8MB，流式累计即断即拒）
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let mut buffered: Vec<u8> = Vec::new();
    let mut body = request.into_body();
    let collect = async {
        while let Some(frame) = body.frame().await {
            let bytes = frame
                .map_err(|_| ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error"))?
                .into_data()
                .map_err(|_| {
                    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
                })?;
            if buffered.len() + bytes.len() > IMAGE_MAX_BYTES {
                return Err(ApiError::new("图片超出 8MB 上限", 413, "payload_too_large"));
            }
            buffered.extend_from_slice(&bytes);
        }
        Ok(buffered)
    };
    let image_bytes = match tokio::time::timeout(std::time::Duration::from_secs(30), collect).await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return error.into_response(),
        Err(_) => return ApiError::new("上传超时", 408, "request_timeout").into_response(),
    };

    let Some((sniffed_mime, ext)) = sniff_image_mime(&image_bytes) else {
        return ApiError::new("只支持 PNG/JPEG/GIF/WebP 图片", 400, "invalid_image").into_response();
    };
    if !content_type.is_empty()
        && !content_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case(sniffed_mime)
    {
        return ApiError::new("Content-Type 与图片实际格式不符", 400, "invalid_image")
            .into_response();
    }

    let digest = crate::crypto::sha256(&image_bytes);
    let sha256_hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let requested_name = sanitize_image_name(name_raw.as_deref());
    let byte_len = image_bytes.len() as i64;

    // 内容指纹去重：同一张图粘 N 次只有第一次真的上传图床
    // （图床对重复上传会直接拒绝，本地复用才是根治）
    {
        let plove = state.plove.clone();
        let digest_hex = sha256_hex.clone();
        let reused = match tokio::task::spawn_blocking(move || plove.find_active_by_sha256(&digest_hex)).await {
            Ok(Ok(Some(record))) => Some(record),
            _ => None,
        };
        if let Some(record) = reused {
            return Json(serde_json::json!({
                "name": record.name,
                "url": format!("/i/{}", record.name),
                "reused": true,
            }))
            .into_response();
        }
    }

    let plove = state.plove.clone();
    let (record_id, final_name) = match tokio::task::spawn_blocking(move || {
        plove.register_image(
            &requested_name,
            width,
            height,
            byte_len,
            sniffed_mime,
            "picgo",
            &sha256_hex,
        )
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        _ => return internal_error().into_response(),
    };

    // 转传图床（服务端持有 key）；失败留 failed 痕，前端零插入
    let Some(config) = state.picgo.clone() else {
        let plove = state.plove.clone();
        let _ = tokio::task::spawn_blocking(move || plove.mark_image_failed(&record_id)).await;
        return ApiError::new("图床未配置（secrets/picgo.json）", 503, "picgo_unconfigured")
            .into_response();
    };
    let direct_url = match picgo::upload_to_picgo(
        &config,
        image_bytes,
        sniffed_mime,
        &format!("{final_name}.{ext}"),
    )
    .await
    {
        Ok(url) => url,
        Err(error) => {
            tracing::warn!(error = %error, "图片转传图床失败");
            let plove = state.plove.clone();
            let _ = tokio::task::spawn_blocking(move || plove.mark_image_failed(&record_id)).await;
            return ApiError::new("图床转传失败", 502, "picgo_upload_failed").into_response();
        }
    };

    let plove = state.plove.clone();
    let linked =
        tokio::task::spawn_blocking(move || plove.link_image(&record_id, &direct_url)).await;
    match linked {
        Ok(Ok(true)) => Json(serde_json::json!({
            "name": final_name,
            "url": format!("/i/{final_name}"),
        }))
        .into_response(),
        _ => internal_error().into_response(),
    }
}

/// 百分号解码（名字走 query）：%XX 还原 + '+' 视作空格，UTF-8 安全
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let hex = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    let mut output: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied().and_then(hex);
            let low = bytes.get(index + 2).copied().and_then(hex);
            if let (Some(h), Some(l)) = (high, low) {
                output.push(h * 16 + l);
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'+' {
            output.push(b' ');
        } else {
            output.push(bytes[index]);
        }
        index += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// 中转分发：站内短链 /i/{名字} → 302 到图床直链。
/// 三道门：地址栏直开（Sec-Fetch-Dest: document）404、无登录 404、
/// 记录非 active（未补链/失败）404。指路不搬字节，图片流量直连图床。
pub async fn plove_image_redirect(
    State(state): State<crate::http::AppState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    // 浏览器 <img> 加载 = image；地址栏直接打开/下载 = document。
    // document 一律 404：链接本身是死的，网页里嵌着才活着。
    if let Some(dest) = request
        .headers()
        .get("sec-fetch-dest")
        .and_then(|value| value.to_str().ok())
    {
        if dest.eq_ignore_ascii_case("document") {
            return ApiError::new("资源不存在", 404, "not_found").into_response();
        }
    }

    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    };
    let store = state.store.clone();
    let authenticated = matches!(
        tokio::task::spawn_blocking(move || store.get_user(&token)).await,
        Ok(Ok(Some(_)))
    );
    if !authenticated {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    }

    let plove = state.plove.clone();
    let record = match tokio::task::spawn_blocking(move || plove.lookup_image(&name)).await {
        Ok(Ok(Some(record))) => record,
        _ => return ApiError::new("资源不存在", 404, "not_found").into_response(),
    };
    if record.status != "active" || record.direct_url.is_empty() {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    }

    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::FOUND;
    if let Ok(value) = header::HeaderValue::from_str(&record.direct_url) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}

/// 图片元数据（登录即可读）：宽高给占位容器等尺寸撑住用，
/// 渲染现场只查这里，不再碰图本体
pub async fn plove_image_meta(
    State(state): State<crate::http::AppState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    request: Request,
) -> Response {
    let Some(site) = request.extensions().get::<crate::http::site::Site>().cloned() else {
        return internal_error().into_response();
    };
    let Some(token) = cookie_value(&request, site.cookie) else {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    };
    let store = state.store.clone();
    let authenticated = matches!(
        tokio::task::spawn_blocking(move || store.get_user(&token)).await,
        Ok(Ok(Some(_)))
    );
    if !authenticated {
        return ApiError::new("资源不存在", 404, "not_found").into_response();
    }
    let plove = state.plove.clone();
    let record = match tokio::task::spawn_blocking(move || plove.lookup_image(&name)).await {
        Ok(Ok(Some(record))) => record,
        _ => return ApiError::new("资源不存在", 404, "not_found").into_response(),
    };
    Json(serde_json::json!({
        "name": record.name,
        "width": record.width,
        "height": record.height,
        "mime": record.mime,
        "status": record.status,
    }))
    .into_response()
}

