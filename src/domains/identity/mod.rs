//! 身份域：注册、登录、会话、邮箱验证码。全站会话的唯一权威，
//! 对外经 [`crate::kernel::http::auth::SessionAuthority`] 端口供别的域问询。

pub mod error;
pub mod handlers;
pub mod model;
pub mod store;
pub mod validation;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;

use crate::app::AppState;
use crate::domains::mail::Mailer;
use crate::kernel::http::auth::{Principal, SessionAuthority};
use crate::kernel::http::errors::ApiError;
use crate::kernel::http::method_not_allowed;
use crate::kernel::limiter::AuthRateLimiter;
use tokio::sync::Semaphore;

pub use error::{IdentityFailure, IdentityInitError};
pub use model::{AuthSuccess, PublicUser};
pub use store::{IdentityStore, StoreError, EMAIL_CODE_TTL};

/// 身份域运行状态：存储 + 限流 + 发信端口 + 并发闸。
pub struct IdentityState {
    pub store: Arc<IdentityStore>,
    pub limiter: Arc<AuthRateLimiter>,
    pub username_limiter: Arc<AuthRateLimiter>,
    pub mailer: Arc<dyn Mailer>,
    pub password_slots: Arc<Semaphore>,
    pub mail_slots: Arc<Semaphore>,
}

impl IdentityState {
    pub fn new(
        store: Arc<IdentityStore>,
        limiter: Arc<AuthRateLimiter>,
        mailer: Arc<dyn Mailer>,
    ) -> Self {
        Self {
            store,
            limiter,
            // 用户名查重是纯读接口，独立限流（30 次/分/IP），
            // 不与登录注册共享预算，避免打字查重把真实注册挤出配额。
            username_limiter: Arc::new(AuthRateLimiter::new(30, 60.0)),
            mailer,
            password_slots: Arc::new(Semaphore::new(2)),
            mail_slots: Arc::new(Semaphore::new(2)),
        }
    }
}

/// 会话权威端口实现：别的域由此问询登录态，永远摸不到本域 store。
impl SessionAuthority for IdentityStore {
    fn user_by_token(&self, token: &str) -> Result<Option<Principal>, ApiError> {
        Ok(self.get_user(token)?.map(|user| Principal {
            id: user.id,
            username: user.username,
            created_at: user.created_at,
            is_admin: user.role == "admin",
        }))
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/auth/email-code",
            post(handlers::email_code).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/username-check",
            post(handlers::username_check).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/register",
            post(handlers::register).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/login",
            post(handlers::login).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/me",
            get(handlers::me).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/logout",
            post(handlers::logout).fallback(method_not_allowed),
        )
}
