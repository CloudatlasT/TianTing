//! mihomo 域：订阅导入、节点/分组展示，以及受管的 mihomo 内核。
//! 台账全站共享一份（登录用户共见），接口一律登录；
//! 抓取、刷新共享 6 次/分/IP 的限流窗口。

pub mod config;
pub mod core;
pub mod fetcher;
pub mod handlers;
pub mod parse;
pub mod probe;
pub mod slot;
pub mod store;

use std::sync::Arc;

use axum::routing::{delete, get, post};
use axum::Router;

use crate::app::AppState;
use crate::kernel::http::errors::ApiError;
use crate::kernel::http::method_not_allowed;
use crate::kernel::limiter::AuthRateLimiter;

pub use core::{CoreOptions, CoreStatus, CoreSupervisor};
pub use fetcher::FetchPolicy;
pub use probe::ProbeScheduler;
pub use slot::SlotCores;
pub use store::{MihomoInitError, MihomoStore, ProbeOutcome, ProbeSample, SubscriptionRow};

/// mihomo 域运行状态：存储、抓取限流、受管内核、延迟巡测。
pub struct MihomoState {
    pub store: Arc<MihomoStore>,
    pub fetch_limiter: Arc<AuthRateLimiter>,
    pub probe_limiter: Arc<AuthRateLimiter>,
    pub core: Arc<CoreSupervisor>,
    pub probe: Arc<ProbeScheduler>,
    pub fetch_policy: FetchPolicy,
}

impl MihomoState {
    /// 缺省内核与巡测都是 disabled：测试与未装配内核的调用方不会产生任何进程。
    pub fn new(store: Arc<MihomoStore>) -> Self {
        Self {
            core: Arc::new(CoreSupervisor::disabled(store.clone())),
            probe: Arc::new(ProbeScheduler::disabled(store.clone())),
            store,
            fetch_limiter: Arc::new(AuthRateLimiter::new(6, 60.0)),
            probe_limiter: Arc::new(AuthRateLimiter::new(30, 60.0)),
            fetch_policy: FetchPolicy::from_env(),
        }
    }

    /// 装配受管内核（main 启动时调用）；巡测器随内核一起接线。
    pub fn with_core(store: Arc<MihomoStore>, core: Arc<CoreSupervisor>) -> Self {
        Self {
            probe: Arc::new(ProbeScheduler::new(store.clone(), core.clone())),
            store,
            fetch_limiter: Arc::new(AuthRateLimiter::new(6, 60.0)),
            probe_limiter: Arc::new(AuthRateLimiter::new(30, 60.0)),
            core,
            fetch_policy: FetchPolicy::from_env(),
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
        .route(
            "/api/mihomo/core",
            get(handlers::core_status).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/metrics",
            get(handlers::metrics).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/probe",
            post(handlers::probe_now).fallback(method_not_allowed),
        )
        .route(
            "/api/mihomo/probe/node",
            post(handlers::probe_node).fallback(method_not_allowed),
        )
}
