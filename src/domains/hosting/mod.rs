//! hosting 域：账号托管。
//! 三块基石：浏览器运行时（Chrome for Testing + 自包含 Xvfb）、账号存储
//! （data/hosting 目录台账）、登录窗（CDP screencast 接屏）。
//! 接口一律 Admin——机房是管理员的地盘。

pub mod browser;
pub mod handlers;
pub mod model;
pub mod screen;
pub mod store;

use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;

use crate::app::AppState;

/// hosting 域运行状态：账号台账 + 浏览器运行时。
pub struct HostingState {
    pub store: Arc<store::AccountStore>,
    pub runtime: Arc<browser::BrowserRuntime>,
}

impl HostingState {
    /// 组装即 init 台账：索引丢失/被改小都从磁盘现实重建（store::init 幂等）。
    /// 初始化失败不炸进程——磁盘故障会在第一个请求上如实报错。
    pub fn new(store_root: PathBuf, browser_root: PathBuf) -> Self {
        let store = store::AccountStore::new(store_root);
        if let Err(error) = store.init() {
            tracing::warn!(error = %error, "hosting 台账初始化失败（请求时再报错）");
        }
        Self {
            store: Arc::new(store),
            runtime: Arc::new(browser::BrowserRuntime::new(browser_root)),
        }
    }
}

pub fn router() -> Router<AppState> {
    handlers::router()
}
