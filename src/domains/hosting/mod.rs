//! hosting 域：账号托管。
//! 三块基石：浏览器运行时（Chrome for Testing + 自包含 Xvfb）、账号存储
//! （data/hosting 目录台账）、登录窗（CDP screencast 接屏）。
//! 接口一律 Admin——机房是管理员的地盘。
//!
//! 会话分两种：
//! - 正式账号会话：9300+号 端口、台账 profile——点已录入条目即切屏
//! - 临时登录会话：9500+序号 端口、临时 profile（data/hosting/tmp/）——
//!   点空条目开出，登录成功（三段 cookie 齐）才转正分配号；关掉即删，
//!   一个号都不占（递增主键只属于正式录入，不给试登录的浏览器预发）

pub mod browser;
pub mod handlers;
pub mod model;
pub mod screen;
pub mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;

use crate::app::AppState;

/// 临时登录会话（未转正的试登录浏览器）：即关即删，不碰台账。
#[derive(Clone)]
pub struct TempSession {
    pub port: u16,
    pub profile: PathBuf,
    pub created_at: u64,
}

/// hosting 域运行状态：账号台账 + 浏览器运行时 + 临时会话注册表。
pub struct HostingState {
    pub store: Arc<store::AccountStore>,
    pub runtime: Arc<browser::BrowserRuntime>,
    /// 内存态临时会话：重启即清（启动时 tmp 目录一并清空）。
    pub temp_sessions: Mutex<HashMap<u32, TempSession>>,
    next_temp_id: AtomicU32,
}

impl HostingState {
    /// 组装即 init 台账：索引丢失/被改小都从磁盘现实重建（store::init 幂等）。
    /// 初始化失败不炸进程——磁盘故障会在第一个请求上如实报错。
    pub fn new(store_root: PathBuf, browser_root: PathBuf) -> Self {
        let store = store::AccountStore::new(store_root);
        if let Err(error) = store.init() {
            tracing::warn!(error = %error, "hosting 台账初始化失败（请求时再报错）");
        }
        // 临时会话目录整体清空：进程死了的临时 profile 是垃圾，不留
        let tmp_root = store.root().join("tmp");
        if tmp_root.exists() {
            let _ = std::fs::remove_dir_all(&tmp_root);
        }
        std::fs::create_dir_all(&tmp_root).ok();
        Self {
            store: Arc::new(store),
            runtime: Arc::new(browser::BrowserRuntime::new(browser_root)),
            temp_sessions: Mutex::new(HashMap::new()),
            next_temp_id: AtomicU32::new(1),
        }
    }

    pub fn tmp_root(&self) -> PathBuf {
        self.store.root().join("tmp")
    }

    pub fn allocate_temp_id(&self) -> u32 {
        self.next_temp_id.fetch_add(1, Ordering::Relaxed)
    }
}

pub fn router() -> Router<AppState> {
    handlers::router()
}
