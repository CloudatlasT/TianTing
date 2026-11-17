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
    /// 最后一次有人在场（接屏 WS 或轮询）的时刻。孤儿判定就靠它：
    /// 页面刷新会把前端手里的会话号丢掉，没人再轮询/接屏，这个时间
    /// 停在最后一次接触——超过 TEMP_IDLE_SECS 就由后台任务收场。
    pub last_active_at: u64,
}

/// 临时会话闲置超时（秒）：登录动作本身以分钟计，10 分钟没人碰
/// 只可能是页面刷新/关闭留下的孤儿。到期自动停浏览器 + 删临时
/// profile + 收槽位——与服务重启时清空 tmp 目录同一语义，只是提前了。
pub const TEMP_IDLE_SECS: u64 = 600;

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

    /// 孤儿会话收场：找出闲置超时的临时会话，按「即关即删」同一套收
    /// （停浏览器 + 删临时 profile + 收槽位内核）。返回被收掉的会话号。
    /// 浏览器/目录操作放锁外——收场慢不该挡新会话的开启与轮询。
    pub async fn reap_idle_temp_sessions(&self) -> Vec<u32> {
        let now = handlers::now_secs();
        let expired: Vec<(u32, TempSession)> = self
            .temp_sessions
            .lock()
            .expect("temp lock")
            .iter()
            .filter(|(_, session)| now.saturating_sub(session.last_active_at) > TEMP_IDLE_SECS)
            .map(|(id, session)| (*id, session.clone()))
            .collect();
        for (id, session) in &expired {
            let _ = browser::BrowserRuntime::stop(&session.profile, session.port).await;
            let _ = std::fs::remove_dir_all(&session.profile);
            tracing::info!(session = id, "临时登录会话闲置超时，自动收场");
        }
        if !expired.is_empty() {
            let ids: std::collections::HashSet<u32> = expired.iter().map(|(id, _)| *id).collect();
            self.temp_sessions
                .lock()
                .expect("temp lock")
                .retain(|id, _| !ids.contains(id));
        }
        expired.into_iter().map(|(id, _)| id).collect()
    }
}

pub fn router() -> Router<AppState> {
    handlers::router()
}
