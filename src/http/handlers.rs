//! 业务端点：注册、登录、验证码、会话查询、退出。
//! 并发槽位与旧会话撤销的顺序固定。

use crate::domain::model::AuthSuccess;
use crate::http::errors::{internal_error, ApiError};
use crate::http::extract::json_payload;
use crate::http::site::{client_address, cookie_value};
use crate::limiter::RateLimitError;
use crate::mail::{MailDeliveryError, Mailer};
use crate::storage::{IdentityStore, StoreError};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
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

