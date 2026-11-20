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
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::Mutex;

use super::core::{CoreOptions, CoreStatus, CoreSupervisor};
use super::parse;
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
    /// 就绪后顺手钉节点（固定 JP/US 绑定，见下方 pin 一节）——钉失败
    /// 只 warn 不拦：内核照跑，走的是 SLOT 组当前默认节点。
    /// None = 超时/未启用（调用方直连降级）。
    pub async fn ensure_running(&self, key: &str) -> Option<u16> {
        let core = self.supervisor(key).await?;
        core.set_active(true);
        let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if let Some(port) = core.mixed_endpoint().await {
                pin_slot_node(&self.store, &core, key).await;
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

/// ===== 固定节点绑定（2026-11-18 用户钦定）=====
///
/// 六个槽位各钉一个日本/美国出口，暂不做灵活切换：JP/US 各取倍率最低的
/// 三个节点，按 [JP,US,JP,US,JP,US] 交错分配给槽位序号 0..5（槽位键
/// acc:8 / tmp:3 的数字 % 6）。持久化交给内核本尊：config 的
/// `profile.store-selected` 把 select 结果写进工作目录 cache.db，内核重启
/// 自动回放；这里每次 ensure_running 只负责「选对 + 纠偏」。钉失败只
/// warn——内核照跑，走 SLOT 组当前默认节点，登录流程不被卡死。
const PIN_SLOTS: usize = 6;

/// 槽位键（acc:8 / tmp:3）→ 槽位序号。解析不出数字按 0。
fn slot_number(key: &str) -> usize {
    key.rsplit(':')
        .next()
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(0)
}

/// 节点名 → 区域归类：JP / US / 其它。认节点名开头的区域码
/// （JP-A-ANYTLS-…、US-TEST-…）与中日文名（日本/美国）。
fn region_of(name: &str) -> Option<&'static str> {
    let upper = name.to_uppercase();
    if upper.starts_with("JP") || name.contains("日本") {
        Some("JP")
    } else if upper.starts_with("US") || name.contains("美国") {
        Some("US")
    } else {
        None
    }
}

/// 从节点列表选六个钉住的节点：JP/US 各按倍率升序（缺倍率排最后）取前三，
/// 两区交错排布——相邻槽位不同区，避免一条线路故障带走半壁机房。
/// 某区不足三个用另一个区补满；总节点不足六个时循环复用。
fn pick_pinned(nodes: &[parse::NodeOut]) -> Vec<String> {
    let mut jp: Vec<&parse::NodeOut> = nodes
        .iter()
        .filter(|n| region_of(&n.name) == Some("JP"))
        .collect();
    let mut us: Vec<&parse::NodeOut> = nodes
        .iter()
        .filter(|n| region_of(&n.name) == Some("US"))
        .collect();
    let by_rate = |a: &&parse::NodeOut, b: &&parse::NodeOut| {
        a.rate.unwrap_or(f64::INFINITY)
            .partial_cmp(&b.rate.unwrap_or(f64::INFINITY))
            .unwrap_or(std::cmp::Ordering::Equal)
    };
    jp.sort_by(by_rate);
    us.sort_by(by_rate);
    let mut pools = [jp, us];
    // 交错取用：每轮先 JP 后 US；某区耗尽就跳过它，另一区接着补满
    let mut pinned = Vec::with_capacity(PIN_SLOTS);
    for round in 0..PIN_SLOTS {
        let pool = &mut pools[round % 2];
        if pool.is_empty() {
            continue;
        }
        pinned.push(pool.remove(0).name.clone());
    }
    let rest: Vec<String> = pools.iter().flat_map(|p| p.iter().map(|n| n.name.clone())).collect();
    while pinned.len() < PIN_SLOTS && !rest.is_empty() {
        pinned.push(rest[pinned.len() % rest.len()].clone());
    }
    while pinned.len() < PIN_SLOTS && !nodes.is_empty() {
        pinned.push(nodes[pinned.len() % nodes.len()].name.clone());
    }
    pinned
}

/// 槽位钉节点：目标 = 钉表[槽位序号]；控制器里 SLOT 组当前不是目标就
/// select 过去（内核的 store-selected 负责记住，重启自动回放）。
/// 用控制器测某节点的真实延迟（mihomo 会真的拨号一次）。返回是否可用。
/// 探测目标用 gstatic generate_204（mihomo 部署脚本里的标准健康检查地址）。
async fn slot_delay_ok(
    client: &reqwest::Client,
    base: &str,
    secret: &str,
    name: &str,
) -> bool {
    let url = format!(
        "{base}/proxies/{}/delay?url={}&timeout=4000",
        super::probe::percent_encode(name),
        super::probe::percent_encode("http://www.gstatic.com/generate_204"),
    );
    match client
        .get(&url)
        .bearer_auth(secret)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        Ok(response) => response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|value| value.get("delay").and_then(|d| d.as_u64()))
            .map(|delay| delay > 0)
            .unwrap_or(false),
        Err(_) => false,
    }
}

async fn pin_slot_node(store: &Arc<MihomoStore>, core: &Arc<CoreSupervisor>, key: &str) {
    // 订阅原文 → 节点列表（含倍率）。拿不到就放过：内核用默认节点。
    let raw = {
        let store = store.clone();
        tokio::task::spawn_blocking(move || {
            let active = store.active_id().ok().flatten()?;
            store
                .get_subscription(&active)
                .ok()
                .flatten()
                .and_then(|row| row.raw)
        })
        .await
        .ok()
        .flatten()
    };
    let Some(raw) = raw else {
        tracing::warn!(slot = %key, "钉节点跳过：拿不到活动订阅原文");
        return;
    };
    let nodes = match parse::parse_subscription(raw.as_bytes()) {
        Ok(payload) if !payload.nodes.is_empty() => payload.nodes,
        _ => {
            tracing::warn!(slot = %key, "钉节点跳过：订阅解析不出节点");
            return;
        }
    };
    let pinned = pick_pinned(&nodes);
    if pinned.is_empty() {
        return;
    }
    let index = slot_number(key) % pinned.len();
    let target = &pinned[index];
    let Some((port, secret)) = core.controller_endpoint().await else {
        tracing::warn!(slot = %key, "钉节点跳过：控制器未就绪");
        return;
    };
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let client = CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .no_proxy()
            .build()
            .ok()
    });
    let Some(client) = client else { return };
    let base = format!("http://127.0.0.1:{port}");
    // 当前选择已是目标就不动（幂等；也省一次 select 的控制器写）
    let current = match client
        .get(format!("{base}/proxies/{group}", group = super::config::SLOT_GROUP))
        .bearer_auth(&secret)
        .send()
        .await
    {
        Ok(response) => response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|v| v.get("now").and_then(|n| n.as_str()).map(str::to_string)),
        Err(_) => None,
    };
    // **先验连通再钉**（2026-11-18 用户踩过）：只按倍率排序会选中挂掉的
    // 线路（US-A-ANYTLS-0倍率 实测 i/o timeout），浏览器直接 ERR_CONNECTION_CLOSED。
    // 用控制器的 delay 接口逐个探测，第一个能通的才钉；全都不通才退回默认。
    let mut chosen = target.clone();
    let mut verified = false;
    for offset in 0..pinned.len().min(4) {
        let candidate = &pinned[(index + offset) % pinned.len()];
        if slot_delay_ok(client, &base, &secret, candidate).await {
            chosen = candidate.clone();
            verified = true;
            break;
        }
        tracing::warn!(slot = %key, node = %candidate, "候选节点不通，试下一个");
    }
    if !verified {
        tracing::warn!(slot = %key, "所有候选节点都不通，保持当前选择（登录可能受阻）");
    }
    if current.as_deref() == Some(chosen.as_str()) {
        return;
    }
    let response = client
        .put(format!("{base}/proxies/{group}", group = super::config::SLOT_GROUP))
        .bearer_auth(&secret)
        .json(&serde_json::json!({ "name": chosen }))
        .send()
        .await;
    match response {
        Ok(r) if r.status().is_success() => {
            tracing::info!(slot = %key, node = %chosen, "槽位已钉住出口节点");
        }
        Ok(r) => {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            tracing::warn!(slot = %key, node = %chosen, %status, body = %body, "钉节点失败");
        }
        Err(error) => {
            tracing::warn!(slot = %key, node = %chosen, error = %error, "钉节点请求失败");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, rate: Option<f64>) -> parse::NodeOut {
        parse::NodeOut {
            name: name.to_string(),
            protocol: "AnyTLS".to_string(),
            server: "example.com".to_string(),
            port: 443,
            rate,
        }
    }

    #[test]
    fn slot_number_reads_tail_digits() {
        assert_eq!(slot_number("acc:8"), 8);
        assert_eq!(slot_number("tmp:3"), 3);
        assert_eq!(slot_number("acc"), 0);
    }

    #[test]
    fn region_matches_prefix_and_cjk() {
        assert_eq!(region_of("JP-A-ANYTLS-0.3倍率"), Some("JP"));
        assert_eq!(region_of("US-A-ANYTLS-0.5倍率"), Some("US"));
        assert_eq!(region_of("日本节点"), Some("JP"));
        assert_eq!(region_of("美国 BGP"), Some("US"));
        assert_eq!(region_of("HK-TEST-02-1.0倍率"), None);
        // US 前缀匹配不吃 STATUS 这类尾巴——认开头
        assert_eq!(region_of("STATUS-CHECK"), None);
    }

    #[test]
    fn pick_pinned_interleaves_regions_by_rate() {
        let nodes = vec![
            node("HK-TEST-02-1.0倍率", Some(1.0)),
            node("JP-A-ANYTLS-0.3倍率", Some(0.3)),
            node("JP-A-ANYTLS-5.0倍率", Some(5.0)),
            node("US-A-ANYTLS-0倍率", Some(0.0)),
            node("US-A-ANYTLS-0.5倍率", Some(0.5)),
            node("US-A-ANYTLS-1.5倍率", Some(1.5)),
        ];
        let pinned = pick_pinned(&nodes);
        assert_eq!(pinned.len(), PIN_SLOTS);
        // 交错：偶数位 JP（只有 0.3 与 5.0），奇数位 US（0 → 0.5 → 1.5）；
        // JP 耗尽后由 US 接着补满
        assert_eq!(pinned[0], "JP-A-ANYTLS-0.3倍率");
        assert_eq!(pinned[1], "US-A-ANYTLS-0倍率");
        assert_eq!(pinned[2], "JP-A-ANYTLS-5.0倍率");
        assert_eq!(pinned[3], "US-A-ANYTLS-0.5倍率");
        assert_eq!(pinned[4], "US-A-ANYTLS-1.5倍率");
    }

    #[test]
    fn pick_pinned_recycles_when_short() {
        let nodes = vec![node("JP-A-ANYTLS-0.3倍率", Some(0.3)), node("US-A-ANYTLS-0倍率", Some(0.0))];
        let pinned = pick_pinned(&nodes);
        assert_eq!(pinned.len(), PIN_SLOTS);
        assert_eq!(pinned[0], pinned[2]);
        assert_eq!(pinned[1], pinned[3]);
    }
}
