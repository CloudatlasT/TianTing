//! mihomo 延迟巡测：定时经内核控制器逐节点探测，中位数落库。
//!
//! 省流配置（与用户约定）：15 分钟一轮、每节点 3 次采样、
//! 目标走 HTTP 204（省掉对目标站的 TLS 握手）、节点间并发 6。
//! 一轮 18 节点约 200KB 原始流量；结果只存中位数，老数据按保留期修剪。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, Notify, Semaphore};
use tokio::task::JoinSet;
use tokio::time::sleep;

use super::core::CoreSupervisor;
use super::store::{MihomoStore, ProbeOutcome};

const PROBE_INTERVAL: Duration = Duration::from_secs(15 * 60);
const SAMPLES_PER_NODE: usize = 3;
const SAMPLE_GAP: Duration = Duration::from_millis(200);
const NODE_CONCURRENCY: usize = 6;
const PROBE_TIMEOUT_MS: u64 = 3000;
const REQUEST_TIMEOUT: Duration = Duration::from_millis(PROBE_TIMEOUT_MS + 1000);
/// HTTP 目标：省掉对目标站的 TLS 握手，单次探测流量减半以上
const PROBE_TARGET: &str = "http://www.gstatic.com/generate_204";
/// 内核还没起来时等它就绪的上限；等不到就跳过本轮，不产生流量
const FIRST_ROUND_GRACE: Duration = Duration::from_secs(90);
/// 订阅变更后给内核热重载留的时间
const SUB_CHANGE_GRACE: Duration = Duration::from_secs(2);
/// 巡测结果保留期，超期修剪
const RETENTION_DAYS: i64 = 14;

pub struct ProbeScheduler {
    store: Arc<MihomoStore>,
    core: Arc<CoreSupervisor>,
    client: reqwest::Client,
    notify: Notify,
    stopping: AtomicBool,
    /// 全量轮的串行锁：手动触发与定时轮不重叠
    round_lock: Mutex<()>,
    enabled: bool,
}

/// 一轮巡测的摘要。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeRoundSummary {
    pub nodes: usize,
    pub ok: usize,
}

impl ProbeScheduler {
    pub fn new(store: Arc<MihomoStore>, core: Arc<CoreSupervisor>) -> Self {
        Self::build(store, core, true)
    }

    /// 测试与未启用内核的装配：不跑循环、不发请求。
    pub fn disabled(store: Arc<MihomoStore>) -> Self {
        let core = Arc::new(CoreSupervisor::disabled(store.clone()));
        Self::build(store, core, false)
    }

    fn build(store: Arc<MihomoStore>, core: Arc<CoreSupervisor>, enabled: bool) -> Self {
        Self {
            store,
            core,
            client: reqwest::Client::builder()
                .no_proxy()
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            notify: Notify::new(),
            stopping: AtomicBool::new(false),
            round_lock: Mutex::new(()),
            enabled,
        }
    }

    /// 订阅变更后由 handler 调用：尽快补一轮，不等下一个 15 分钟。
    pub fn request_round(&self) {
        if !self.enabled {
            return;
        }
        self.notify.notify_one();
    }

    /// 启动巡测循环（幂等：只应在装配期调用一次）。
    pub fn spawn(self: &Arc<Self>) {
        if !self.enabled {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move { this.run().await });
    }

    pub async fn shutdown(&self) {
        if !self.enabled {
            return;
        }
        self.stopping.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    async fn run(self: Arc<Self>) {
        tracing::info!(
            interval_min = PROBE_INTERVAL.as_secs() / 60,
            samples = SAMPLES_PER_NODE,
            target = PROBE_TARGET,
            "mihomo 延迟巡测已启动"
        );
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            if self.wait_for_core().await {
                let _ = self.run_round().await;
            }
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            tokio::select! {
                _ = self.notify.notified() => {
                    // 订阅刚变更：给内核热重载留一点时间再测
                    sleep(SUB_CHANGE_GRACE).await;
                }
                _ = sleep(PROBE_INTERVAL) => {}
            }
        }
        tracing::info!("mihomo 延迟巡测已退出");
    }

    /// 内核就绪才探测；等不到就跳过本轮（90s 上限防止卡死循环）。
    async fn wait_for_core(&self) -> bool {
        let deadline = Instant::now() + FIRST_ROUND_GRACE;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return false;
            }
            if self.core.status().await.state == "running" {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_secs(1)).await;
        }
    }

    async fn run_round(&self) -> Result<ProbeRoundSummary, String> {
        let _guard = self.round_lock.lock().await;
        let Some((port, secret)) = self.core.controller_endpoint().await else {
            return Err("mihomo 内核未运行".to_string()); // 本轮跳过，不产生流量
        };
        let (subscription_id, names) = match self.load_nodes().await {
            Ok(Some(pair)) => pair,
            Ok(None) => return Ok(ProbeRoundSummary { nodes: 0, ok: 0 }),
            Err(message) => {
                tracing::warn!(error = %message, "mihomo 延迟巡测读取节点失败");
                return Err(message);
            }
        };
        // 只测内核已真正应用的那套配置。数据库 active 已经切到新订阅、
        // 内核还在旧配置时，整轮跳过，绝不把旧结果记到新订阅。
        let Some((applied_id, generation)) = self.core.applied_snapshot().await else {
            return Err("mihomo 内核未应用配置".to_string());
        };
        if applied_id != subscription_id {
            tracing::info!(
                active = %subscription_id,
                applied = %applied_id,
                "mihomo 延迟巡测跳过：内核尚未应用当前订阅"
            );
            return Ok(ProbeRoundSummary { nodes: 0, ok: 0 });
        }
        if names.is_empty() {
            return Ok(ProbeRoundSummary { nodes: 0, ok: 0 });
        }

        let started = Instant::now();
        let permits = Arc::new(Semaphore::new(NODE_CONCURRENCY));
        let mut tasks = JoinSet::new();
        for name in names {
            let Ok(permit) = permits.clone().acquire_owned().await else {
                break;
            };
            let client = self.client.clone();
            let secret = secret.clone();
            tasks.spawn(async move {
                let _permit = permit;
                probe_node(&client, port, &secret, &name).await
            });
        }
        let mut results = Vec::new();
        while let Some(joined) = tasks.join_next().await {
            if let Ok(outcome) = joined {
                results.push(outcome);
            }
        }
        if results.is_empty() {
            return Ok(ProbeRoundSummary { nodes: 0, ok: 0 });
        }

        let ok_count = results
            .iter()
            .filter(|item| item.delay_ms.is_some())
            .count();
        let node_count = results.len();
        // 探测期间订阅/内核代次变了：这轮结果已经失去归属，丢弃不落库。
        if self.core.applied_snapshot().await != Some((subscription_id.clone(), generation)) {
            tracing::warn!(
                subscription = %subscription_id,
                "mihomo 延迟巡测结果已过期（订阅/配置代次变化），丢弃"
            );
            return Ok(ProbeRoundSummary { nodes: 0, ok: 0 });
        }
        let ts = chrono::Utc::now().timestamp();
        let store = self.store.clone();
        let sub = subscription_id;
        let prune_before = ts - RETENTION_DAYS * 86_400;
        let stored = tokio::task::spawn_blocking(move || {
            store.save_probe_results(&sub, ts, &results)?;
            store.prune_probe_results(prune_before)?;
            Ok::<(), rusqlite::Error>(())
        })
        .await;
        match stored {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(error = %error, "mihomo 延迟巡测结果落库失败"),
            Err(_) => tracing::warn!("mihomo 延迟巡测结果落库任务失败"),
        }
        tracing::info!(
            nodes = node_count,
            ok = ok_count,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "mihomo 延迟巡测完成"
        );
        Ok(ProbeRoundSummary {
            nodes: node_count,
            ok: ok_count,
        })
    }

    /// 立即跑一轮全量巡测（与定时轮共用一把锁，串行不重叠）。
    pub async fn probe_round_now(&self) -> Result<ProbeRoundSummary, String> {
        if !self.enabled {
            return Err("延迟巡测未启用".to_string());
        }
        self.run_round().await
    }

    /// 立即复测单个节点：3 次采样取中位数并落库。
    /// Ok(None) 表示该节点不在激活订阅里。
    pub async fn probe_node_now(&self, name: &str) -> Result<Option<ProbeOutcome>, String> {
        let Some((subscription_id, names)) = self.load_nodes().await? else {
            return Ok(None);
        };
        if !names.iter().any(|item| item == name) {
            return Ok(None);
        }
        if !self.enabled {
            return Err("延迟巡测未启用".to_string());
        }
        let Some((port, secret)) = self.core.controller_endpoint().await else {
            return Err("mihomo 内核未运行".to_string());
        };
        let Some((applied_id, generation)) = self.core.applied_snapshot().await else {
            return Err("mihomo 内核未应用配置".to_string());
        };
        if applied_id != subscription_id {
            return Err("订阅正在切换，请稍后重试".to_string());
        }
        let outcome = probe_node(&self.client, port, &secret, name).await;
        if self.core.applied_snapshot().await != Some((subscription_id.clone(), generation)) {
            return Err("订阅正在切换，复测结果已丢弃".to_string());
        }
        let ts = chrono::Utc::now().timestamp();
        let store = self.store.clone();
        let sub = subscription_id;
        let row = outcome.clone();
        let stored = tokio::task::spawn_blocking(move || {
            store.save_probe_results(&sub, ts, std::slice::from_ref(&row))?;
            Ok::<(), rusqlite::Error>(())
        })
        .await;
        match stored {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(error = %error, "mihomo 单节点复测落库失败"),
            Err(_) => tracing::warn!("mihomo 单节点复测落库任务失败"),
        }
        Ok(Some(outcome))
    }

    async fn load_nodes(&self) -> Result<Option<(String, Vec<String>)>, String> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            let Some(id) = store.active_id().map_err(|error| error.to_string())? else {
                return Ok(None);
            };
            let row = store
                .get_subscription(&id)
                .map_err(|error| error.to_string())?;
            let Some(row) = row else {
                return Ok(None);
            };
            let payload = row.payload.as_deref().unwrap_or("[]");
            let value: serde_json::Value =
                serde_json::from_str(payload).map_err(|error| error.to_string())?;
            let names = value
                .get("nodes")
                .and_then(serde_json::Value::as_array)
                .map(|nodes| {
                    nodes
                        .iter()
                        .filter_map(|node| {
                            node.get("name")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(Some((row.id, names)))
        })
        .await
        .map_err(|_| "读取巡测节点任务失败".to_string())?
    }
}

async fn probe_node(client: &reqwest::Client, port: u16, secret: &str, name: &str) -> ProbeOutcome {
    let url = format!(
        "http://127.0.0.1:{port}/proxies/{}/delay?timeout={PROBE_TIMEOUT_MS}&url={}&expected=204",
        percent_encode(name),
        percent_encode(PROBE_TARGET),
    );
    let mut samples: Vec<u64> = Vec::with_capacity(SAMPLES_PER_NODE);
    for index in 0..SAMPLES_PER_NODE {
        if index > 0 {
            sleep(SAMPLE_GAP).await;
        }
        let delay = match client
            .get(&url)
            .bearer_auth(secret)
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                let value: serde_json::Value = response.json().await.unwrap_or_default();
                value.get("delay").and_then(serde_json::Value::as_u64)
            }
            _ => None,
        };
        if let Some(delay) = delay {
            samples.push(delay);
        }
    }
    samples.sort_unstable();
    let median = match samples.len() {
        0 => None,
        odd if odd % 2 == 1 => Some(samples[odd / 2]),
        even => Some((samples[even / 2 - 1] + samples[even / 2]) / 2),
    };
    ProbeOutcome {
        node: name.to_string(),
        delay_ms: median.map(|value| value.min(i64::MAX as u64) as i64),
        ok_count: samples.len() as i64,
        total_count: SAMPLES_PER_NODE as i64,
    }
}

/// 路径/查询都按 RFC 3986 unreserved 编码：节点名里的空格、emoji、
/// `/`、中文都能安全塞进 URL。
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let character = *byte as char;
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '.' | '_' | '~') {
            out.push(character);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
