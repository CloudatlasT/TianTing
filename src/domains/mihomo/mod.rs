//! mihomo 域：订阅导入与节点/分组展示的后端。
//! 台账全站共享一份（登录用户共见），接口一律登录；
//! 抓取、刷新共享 6 次/分/IP 的限流窗口。

pub mod fetcher;
pub mod handlers;
pub mod parse;
pub mod store;

use std::sync::Arc;

use axum::routing::{delete, get, post};
use axum::Router;

use crate::app::AppState;
use crate::kernel::http::errors::ApiError;
use crate::kernel::http::method_not_allowed;
use crate::kernel::limiter::AuthRateLimiter;

pub use store::{MihomoInitError, MihomoStore, SubscriptionRow};

/// mihomo 域运行状态：存储 + 抓取限流。
pub struct MihomoState {
    pub store: Arc<MihomoStore>,
    pub fetch_limiter: Arc<AuthRateLimiter>,
}

impl MihomoState {
    pub fn new(store: Arc<MihomoStore>) -> Self {
        Self {
            store,
            fetch_limiter: Arc::new(AuthRateLimiter::new(6, 60.0)),
        }
    }
}

/// 存储错误统一出口：mihomo 域不向外泄漏 rusqlite 细节，一律 500 契约。
pub fn storage_error(error: rusqlite::Error) -> ApiError {
    tracing::error!(error = %error, "mihomo storage failure; responding 500");
    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/mihomo/subs",
            get(handlers::subs_list)
                .post(handlers::subs_create)
                .fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/subs/{id}/nodes",
            get(handlers::subs_nodes).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/subs/{id}/select",
            post(handlers::subs_select).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/subs/{id}/rename",
            post(handlers::subs_rename).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/subs/{id}/refresh",
            post(handlers::subs_refresh).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/subs/{id}",
            delete(handlers::subs_delete).fallback(method_not_allowed),
        )
}
