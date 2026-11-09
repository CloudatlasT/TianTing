//! 签到域：卡片快照、签到发奖、每日结算。一域一库（data/checkin.db），
//! 规则是纯函数（rules），存储自带迁移与历史搬迁（store）。

pub mod handlers;
pub mod rules;
pub mod scheduler;
pub mod store;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;

use crate::app::AppState;
use crate::kernel::http::method_not_allowed;
use crate::kernel::limiter::AuthRateLimiter;

pub use store::{CheckinInitError, CheckinStore};

/// 签到域运行状态：存储 + 写接口限流（发奖励，独立小预算防连点/脚本）。
pub struct CheckinState {
    pub store: Arc<CheckinStore>,
    pub limiter: Arc<AuthRateLimiter>,
}

impl CheckinState {
    pub fn new(store: Arc<CheckinStore>) -> Self {
        Self {
            store,
            // 签到是写接口（发奖励），10 次/分/IP。
            limiter: Arc::new(AuthRateLimiter::new(10, 60.0)),
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/card/snapshot",
            get(handlers::card_snapshot).fallback(method_not_allowed),
        )
        .route(
            "/api/card/checkin",
            post(handlers::card_checkin).fallback(method_not_allowed),
        )
        .route(
            "/api/card/wallpaper",
            get(handlers::wallpaper).fallback(method_not_allowed),
        )
}
