//! 身份域端点：注册、登录、验证码、会话查询、退出。
//! 并发槽位与旧会话撤销的顺序固定。

use super::{StoreError, EMAIL_CODE_TTL};
use crate::app::AppState;
use crate::domains::identity::model::AuthSuccess;
use crate::domains::identity::validation::Username;
use crate::domains::mail::{resolve_display_name, MailDeliveryError, Mailer};
use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::extract::{ClientAddress, CookieToken, JsonPayload};
use crate::kernel::http::site::Site;
use crate::kernel::limiter::RateLimitError;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use std::collections::HashSet;
use std::sync::Arc;
use tokio::sync::Semaphore;

pub struct Session {
    pub store: Arc<super::IdentityStore>,
    pub limiter: Arc<crate::kernel::limiter::AuthRateLimiter>,
    pub mailer: Arc<dyn Mailer>,
    pub password_slots: Arc<Semaphore>,
    pub mail_slots: Arc<Semaphore>,
}

impl From<&AppState> for Session {
    fn from(state: &AppState) -> Self {
        let identity = state.identity.as_ref();
        Self {
            store: identity.store.clone(),
            limiter: identity.limiter.clone(),
            mailer: identity.mailer.clone(),
            password_slots: identity.password_slots.clone(),
            mail_slots: identity.mail_slots.clone(),
        }
    }
}

fn set_session_cookie(site: &Site, token: &str) -> HeaderValue {
    let mut value = format!(
        "{}={}; Max-Age={}; Path=/; HttpOnly; SameSite=Lax",
        site.cookie,
        token,
        super::store::SESSION_TTL as u64
    );
    if site.secure {
        value.push_str("; Secure");
    }
    HeaderValue::from_str(&value).expect("session cookie value is header-safe")
}

fn delete_session_cookie(site: &Site) -> HeaderValue {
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
    site: Site,
    client: ClientAddress,
    CookieToken(old_token): CookieToken,
    payload: JsonPayload,
    email_required: bool,
    success_status: StatusCode,
) -> Response {
    let client = client.0;
    let payload = payload.0;
    let required: HashSet<String> = if email_required {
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
    let allowed: HashSet<String> = if email_required {
        [
            "username",
            "password",
            "email",
            "code",
            "gender",
            "customGender",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    } else {
        required.clone()
    };
    let provided: HashSet<String> = payload
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default();
    if !required.is_subset(&provided) || !provided.is_subset(&allowed) {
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
    let gender_value = payload
        .get("gender")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let custom_gender_value = payload
        .get("customGender")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let outcome = tokio::task::spawn_blocking(move || -> Result<AuthSuccess, ApiError> {
        // 许可住进阻塞任务：请求 future 被客户端断连取消时，scrypt 仍会跑完，
        // 但槽位要等它跑完才释放，不能被取消路径提前回收。
        let _slot = slot;
        let result = if email_required {
            store.register_with_gender(
                &username_value,
                &password_value,
                &email_value,
                &code_value,
                &gender_value,
                &custom_gender_value,
            )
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

pub async fn register(
    State(state): State<AppState>,
    site: Site,
    client: ClientAddress,
    token: CookieToken,
    payload: JsonPayload,
) -> Response {
    authenticate(
        Session::from(&state),
        site,
        client,
        token,
        payload,
        true,
        StatusCode::CREATED,
    )
    .await
}

pub async fn login(
    State(state): State<AppState>,
    site: Site,
    client: ClientAddress,
    token: CookieToken,
    payload: JsonPayload,
) -> Response {
    authenticate(
        Session::from(&state),
        site,
        client,
        token,
        payload,
        false,
        StatusCode::OK,
    )
    .await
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
    State(state): State<AppState>,
    client: ClientAddress,
    payload: JsonPayload,
) -> Response {
    let client = client.0;
    let payload = payload.0;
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
    let email_value = payload
        .get("email")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let username_value = payload
        .get("username")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let delivery = tokio::task::spawn_blocking(move || {
        // 发信槽位同样跟随阻塞任务，断连取消不提前释放。
        let _slot = slot;
        if !mailer.ready() {
            return Err(DeliveryFailure::Mail(MailDeliveryError::default()));
        }
        let issued = store.issue_email_code(&email_value, &client)?;
        let issued_email = issued["email"].as_str().unwrap_or_default().to_string();
        let display_name = resolve_display_name(username_value.as_deref(), &issued_email);
        mailer.send_code(
            &issued_email,
            issued["code"].as_str().unwrap_or_default(),
            &display_name,
        )?;
        store.complete_email_delivery(issued["request_id"].as_str().unwrap_or_default(), true)?;
        Ok(())
    })
    .await;
    match delivery {
        Ok(Ok(())) => Json(serde_json::json!({
            "ok": true,
            "retryAfter": 60,
            "expiresIn": EMAIL_CODE_TTL as u64,
        }))
        .into_response(),
        Ok(Err(DeliveryFailure::Mail(error))) => {
            ApiError::new(&error.to_string(), 503, "email_unavailable")
                .with_header("Retry-After", error.retry_after.to_string())
                .into_response()
        }
        Ok(Err(DeliveryFailure::Store(error))) => ApiError::from(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

/// 用户名占用静默检索（注册表单防撞名）。只回答"是否已被占用"：
/// 形状不合法一律返回未占用——半截输入不亮红叉，完整校验由提交时负责。
pub async fn username_check(
    State(state): State<AppState>,
    client: ClientAddress,
    payload: JsonPayload,
) -> Response {
    let client = client.0;
    let payload = payload.0;
    let raw = payload
        .as_object()
        .filter(|object| object.len() == 1)
        .and_then(|object| object.get("username"))
        .and_then(serde_json::Value::as_str);
    let Some(raw) = raw else {
        return ApiError::new("请提供用户名", 400, "invalid_fields").into_response();
    };
    if let Err(error) = state.identity.username_limiter.check(&client) {
        return auth_rate_error(error).into_response();
    }
    let candidate = serde_json::Value::String(raw.to_string());
    let (available, reason) = match Username::parse(&candidate) {
        Ok(username) => {
            if username.display() == crate::kernel::config::ADMIN_USERNAME {
                (false, Some("该用户名为保留名称。"))
            } else {
                match state.identity.store.username_taken(username.key()) {
                    Ok(true) => (false, Some("该用户名已被使用。")),
                    Ok(false) => (true, None),
                    Err(error) => return ApiError::from(error).into_response(),
                }
            }
        }
        Err(_) => (true, None),
    };
    let mut body = serde_json::json!({ "ok": true, "available": available });
    if let Some(reason) = reason {
        body["reason"] = serde_json::json!(reason);
    }
    Json(body).into_response()
}

pub async fn me(State(state): State<AppState>, CookieToken(token): CookieToken) -> Response {
    let Some(token) = token else {
        return ApiError::new("请先登录", 401, "unauthenticated").into_response();
    };
    let store = state.identity.store.clone();
    match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
        Ok(Ok(Some(user))) => Json(serde_json::json!({ "user": user.to_json() })).into_response(),
        Ok(Ok(None)) | Ok(Err(StoreError::Domain(_))) => {
            ApiError::new("请先登录", 401, "unauthenticated").into_response()
        }
        Ok(Err(error)) => ApiError::from(error).into_response(),
        Err(_) => internal_error().into_response(),
    }
}

pub async fn logout(
    State(state): State<AppState>,
    site: Site,
    CookieToken(token): CookieToken,
    payload: JsonPayload,
) -> Response {
    let payload = payload.0;
    if payload.as_object().map(|object| object.len()) != Some(0) {
        return ApiError::new("退出请求应为空对象", 400, "invalid_fields").into_response();
    }
    if let Some(token) = token {
        let store = state.identity.store.clone();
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
