//! 槽位内核池：每个会话槽位（正式账号 acc:{id} / 临时登录会话 tmp:{id}）
//! 一个独立的 mihomo 内核实例——独立代理端口（mixed-port）、独立节点选择，
//! 账号浏览器的流量各走各的内核（防关联）。生命周期跟会话走：
//! ensure_running 在拉起浏览器时接通，release 在真关时收摊。
//!
//! 与全局巡测内核（mod.rs 的 `core`）完全独立：巡测内核 mixed-port 恒 0、
//! 只当控制器用；槽位内核 mixed-port 按槽位固定派生并持久化——内核重启
//! 端口不变，已接线的浏览器不断代理。内核起不来（二进制缺失/订阅没配）
//! 时 ensure_running 返回 None，调用方直连降级，登录流程不被卡死。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Mutex;

use super::core::{CoreOptions, CoreStatus, CoreSupervisor};
use super::store::MihomoStore;

/// 槽位代理端口分配起点（本机回环，逐个向上找空闲）。
const PORT_BASE: u16 = 29200;
/// 端口分配上限（约 500 个槽位余量，够用且避开临时端口区）。
const PORT_LIMIT: u16 = 29699;
/// ensure_running 等内核 Running 的超时（首次冷起 = 内核 ~1-2s + 配置构建）。
const READY_TIMEOUT: Duration = Duration::from_secs(10);

pub struct SlotCores {
    store: Arc<MihomoStore>,
    bin: PathBuf,
    work_root: PathBuf,
    map: Mutex<HashMap<String, Arc<CoreSupervisor>>>,
    enabled: bool,
}

impl SlotCores {
    pub fn new(store: Arc<MihomoStore>, bin: PathBuf, work_root: PathBuf) -> Self {
        Self {
            store,
            bin,
            work_root,
            map: Mutex::new(HashMap::new()),
            enabled: true,
        }
    }

    /// 测试装配：零进程零状态，所有方法安全 no-op。
    pub fn disabled(store: Arc<MihomoStore>) -> Self {
        Self {
            store,
            bin: PathBuf::new(),
            work_root: PathBuf::new(),
            map: Mutex::new(HashMap::new()),
            enabled: false,
        }
    }

    /// 槽位内核（惰性创建 + 起托管循环）。active 初始 false——
    /// ensure_running 才接通；created 后空转循环每 15s 一次轻查询，无害。
    pub async fn supervisor(&self, key: &str) -> Option<Arc<CoreSupervisor>> {
        if !self.enabled {
            return None;
        }
        let mut map = self.map.lock().await;
        if let Some(core) = map.get(key) {
            return Some(core.clone());
        }
        let port = self.allocate_port(key).await?;
        let core = Arc::new(CoreSupervisor::new(
            self.store.clone(),
            CoreOptions {
                bin: self.bin.clone(),
                work_dir: self.work_root.join(key),
                mixed_port: Some(port),
                slot_key: Some(key.to_string()),
            },
        ));
        core.spawn();
        map.insert(key.to_string(), core.clone());
        Some(core)
    }

    /// 接通槽位内核：active 开 + 唤醒对账，等内核 Running 拿代理端口。
    /// None = 超时/未启用（调用方直连降级）。
    pub async fn ensure_running(&self, key: &str) -> Option<u16> {
        let core = self.supervisor(key).await?;
        core.set_active(true);
        let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if let Some(port) = core.mixed_endpoint().await {
                return Some(port);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        tracing::warn!(slot = %key, "槽位内核就绪超时，浏览器直连降级");
        None
    }

    /// 收摊槽位内核（X 真关浏览器 / 转正迁 profile / 关临时会话）。
    /// map 里没有 = 这条槽位从没接过屏，不动。
    pub async fn release(&self, key: &str) {
        let core = {
            let map = self.map.lock().await;
            map.get(key).cloned()
        };
        if let Some(core) = core {
            core.set_active(false);
        }
    }

    pub async fn shutdown_all(&self) {
        let cores: Vec<Arc<CoreSupervisor>> = self.map.lock().await.values().cloned().collect();
        for core in cores {
            core.shutdown().await;
        }
    }

    /// 给槽位分一个固定代理端口：settings 记账（`slot:{key}:port`），
    /// 分过的沿用——内核重启端口不变，浏览器代理不断线。
    /// 新分配走 settings 单计数器（`slot:port_next`）递增，调用方持池锁，
    /// 不会撞号；系统占用（宿主服务）的端口跳过。
    async fn allocate_port(&self, key: &str) -> Option<u16> {
        let store = self.store.clone();
        let key = key.to_string();
        tokio::task::spawn_blocking(move || {
            if let Ok(Some(existing)) = store.get_setting(&format!("slot:{key}:port")) {
                if let Ok(port) = existing.trim().parse::<u16>() {
                    return Some(port);
                }
            }
            let mut next: usize = store
                .get_setting("slot:port_next")
                .ok()
                .flatten()
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            let span = (PORT_LIMIT - PORT_BASE) as usize;
            while next < span {
                let port = PORT_BASE + next as u16;
                if std::net::TcpListener::bind(("127.0.0.1", port)).is_err() {
                    next += 1; // 被系统别的服务占了：跳过
                    continue;
                }
                store
                    .set_setting(&format!("slot:{key}:port"), Some(&port.to_string()))
                    .ok()?;
                store
                    .set_setting("slot:port_next", Some(&(next + 1).to_string()))
                    .ok()?;
                return Some(port);
            }
            None
        })
        .await
        .ok()
        .flatten()
    }
}
