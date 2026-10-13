//! hosting 域：账号托管（colab-pilot 的 Rust 化归位）。
//! 架构分工（用户钦定）：需要人的低频活（登录=cookie 搬家、机器分配=浏览器层）
//! 与高频机械活（验活/会话列表/杀会话=协议层）分层——daemon.rs 是前者与后者的
//! 桥（常驻 Chrome + 最小 CDP），protocol.rs 是纯协议。
//! 罐子是他人 Google 会话本体：全部端点 Admin 门槛，绝不裸奔。

pub mod accounts;
pub mod daemon;
pub mod error;
pub mod handlers;
pub mod protocol;
pub mod scheduler;
pub mod screen;

use std::path::PathBuf;

use axum::routing::{delete, get, post};
use axum::Router;

use crate::app::AppState;
use crate::kernel::http::method_not_allowed;
use accounts::AccountStore;
pub use error::RuntimeFailure;
use protocol::RuntimeService;

/// hosting 域运行状态：台账 + 协议客户端（带代理出口）+ 浏览器可执行文件。
#[derive(Clone)]
pub struct HostingState {
    pub accounts: AccountStore,
    pub runtime: RuntimeService,
    pub browser_exe: Option<String>,
}

/// hosting.json：{"proxy": "http://...", "browser": "C:\\...chrome.exe"}。
/// proxy 缺省退回 HTTPS_PROXY 环境变量；browser 缺省自动探测 Chrome/Edge。
struct HostingConfig {
    proxy: Option<String>,
    browser: Option<String>,
}

fn load_config() -> HostingConfig {
    let mut proxy = std::env::var("HTTPS_PROXY")
        .or_else(|_| std::env::var("https_proxy"))
        .ok();
    let mut browser = None;
    if let Ok(text) = std::fs::read_to_string(crate::kernel::config::config_path("hosting")) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(configured) = value.get("proxy").and_then(|v| v.as_str()) {
                if !configured.is_empty() {
                    proxy = Some(configured.to_string());
                }
            }
            browser = value
                .get("browser")
                .and_then(|v| v.as_str())
                .map(str::to_string);
        }
    }
    HostingConfig { proxy, browser }
}

impl HostingState {
    /// 装配：root = data/hosting。代理缺失时仍装配（无代理环境直连谷歌
    /// 会失败，但录入台账等本地能力照常），由 protocol 层报错如实上抛。
    pub fn init(root: PathBuf) -> Option<Self> {
        let config = load_config();
        match RuntimeService::new(config.proxy.as_deref(), 0) {
            Ok(runtime) => {
                let accounts = AccountStore::new(root);
                accounts.migrate_browser_profiles();
                Some(Self {
                    accounts,
                    runtime,
                    browser_exe: daemon::detect_browser(config.browser.as_deref()),
                })
            }
            Err(error) => {
                tracing::error!(error = %error, "hosting 域装配失败");
                None
            }
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/hosting/accounts",
            get(handlers::list_accounts).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/jar",
            post(handlers::upload_jar).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/profile-import",
            post(handlers::profile_import).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/refresh",
            post(handlers::refresh).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/runtime",
            get(handlers::runtime_list).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/runtime/{short}/stop",
            post(handlers::runtime_stop).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/daemon",
            post(handlers::start_daemon)
                .delete(handlers::stop_daemon)
                .fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}/screen",
            get(screen::screen_socket).fallback(method_not_allowed),
        )
        .route(
            "/api/hosting/accounts/{name}",
            delete(handlers::delete_account)
                .patch(handlers::rename_account)
                .fallback(method_not_allowed),
        )
}
