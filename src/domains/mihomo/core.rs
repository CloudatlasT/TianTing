//! mihomo 内核托管：订阅原文 → 最小配置 → 受管子进程。
//!
//! 只开回环控制器（随机端口 + 随机 secret），不开 TUN、不接管系统代理、
//! 不继承宿主代理环境变量。页面和后续测速都只是控制器的消费者；
//! 进程的拉起、健康检查、配置热重载与退出都在这里收口。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;

use super::config::{build_config, server_domains};
use super::fetcher::{self, FetchPolicy};
use super::store::{MihomoStore, SubscriptionRow};

const RECONCILE_INTERVAL: Duration = Duration::from_secs(15);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);
const START_TIMEOUT: Duration = Duration::from_secs(10);
const BACKOFF_SECONDS: [u64; 5] = [1, 2, 5, 10, 30];
const LOG_TAIL_BYTES: usize = 2048;
/// 入口解析缓存的复用时长：到期才重新问兜底源（机场换入口 IP 时能跟上）
const HOSTS_TTL: Duration = Duration::from_secs(30 * 60);
/// 入口解析缓存存 settings 的键
const HOSTS_CACHE_KEY: &str = "probe_hosts_cache";

#[derive(Clone, Debug)]
pub struct CoreOptions {
    pub bin: PathBuf,
    pub work_dir: PathBuf,
    /// 槽位内核：Some(端口) = 开本地代理入站（账号浏览器拨出）；
    /// None = 全局巡测内核，入站全关只当控制器用
    pub mixed_port: Option<u16>,
    /// 槽位键（acc:{id} / tmp:{id}）。Some = per-slot 模式：active 开关有意义
    pub slot_key: Option<String>,
}

/// 启动前解析出的绝对路径。子进程会先 chdir 再 exec，相对程序路径会以
/// 新 cwd 解析；控制器热重载的 config path 也按内核自己的 cwd 解释，
/// 所以内核相关的路径一律转绝对。
struct CorePaths {
    bin: PathBuf,
    work_dir: PathBuf,
    config_path: PathBuf,
    log_path: PathBuf,
}

fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CoreState {
    Disabled,
    Unavailable,
    Idle,
    Starting,
    Running,
    Error,
}

impl CoreState {
    fn label(self) -> &'static str {
        match self {
            CoreState::Disabled => "disabled",
            CoreState::Unavailable => "unavailable",
            CoreState::Idle => "idle",
            CoreState::Starting => "starting",
            CoreState::Running => "running",
            CoreState::Error => "error",
        }
    }
}

/// 给页面看的内核状态：不含 secret、不含控制器端口。
#[derive(Clone, Serialize)]
pub struct CoreStatus {
    pub state: &'static str,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub subscription_id: Option<String>,
    pub subscription_name: Option<String>,
    pub error: Option<String>,
}

struct Controller {
    port: u16,
    secret: String,
    version: String,
}

struct Applied {
    hash: String,
}

struct Runtime {
    state: CoreState,
    child: Option<Child>,
    pid: Option<u32>,
    controller: Option<Controller>,
    applied: Option<Applied>,
    /// 已生效配置对应的订阅原文指纹：原文没变就不重建配置
    applied_raw: Option<String>,
    /// 已真正生效的订阅 id 与代次。巡测只认这组值，避免把旧配置结果
    /// 记到刚切换的新订阅上。
    applied_subscription_id: Option<String>,
    applied_generation: u64,
    /// 上次向宿主控制器解析节点入口的时刻。与健康心跳分离，
    /// 否则 15s 心跳会把 30 分钟 TTL 永远重置。
    hosts_resolved_at: Option<Instant>,
    subscription_id: Option<String>,
    subscription_name: Option<String>,
    error: Option<String>,
    next_attempt: Option<Instant>,
    backoff_index: usize,
    health_failures: u32,
}

impl Runtime {
    fn new(state: CoreState) -> Self {
        Self {
            state,
            child: None,
            pid: None,
            controller: None,
            applied: None,
            applied_raw: None,
            applied_subscription_id: None,
            applied_generation: 0,
            hosts_resolved_at: None,
            subscription_id: None,
            subscription_name: None,
            error: None,
            next_attempt: None,
            backoff_index: 0,
            health_failures: 0,
        }
    }
}

pub struct CoreSupervisor {
    store: Arc<MihomoStore>,
    options: CoreOptions,
    runtime: Mutex<Runtime>,
    notify: Notify,
    sync_requested: AtomicBool,
    stopping: AtomicBool,
    /// 会话开关（跟会话走）：槽位内核只在 active=true 时拉起进程；
    /// 全局巡测内核恒 true。false 时 reconcile 直接 go_idle
    active: AtomicBool,
    client: reqwest::Client,
    enabled: bool,
    fetch_policy: FetchPolicy,
}

impl CoreSupervisor {
    pub fn new(store: Arc<MihomoStore>, options: CoreOptions) -> Self {
        Self::build(store, options, true)
    }

    /// 测试与未启用内核的装配：只保留状态，不产生任何进程/线程。
    pub fn disabled(store: Arc<MihomoStore>) -> Self {
        Self::build(
            store,
            CoreOptions {
                bin: PathBuf::new(),
                work_dir: PathBuf::new(),
                mixed_port: None,
                slot_key: None,
            },
            false,
        )
    }

    /// 会话开关（跟会话走）。false 后对账会把进程停掉（go_idle）。
    pub fn set_active(&self, active: bool) {
        if !self.enabled || self.options.slot_key.is_none() {
            return; // 全局巡测内核恒活动，开关无意义
        }
        self.active.store(active, Ordering::SeqCst);
        self.request_sync();
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// 槽位代理端口（mixed-port）。Running 才有；None = 未跑/巡测内核。
    pub async fn mixed_endpoint(&self) -> Option<u16> {
        let runtime = self.runtime.lock().await;
        if runtime.state != CoreState::Running {
            return None;
        }
        self.options.mixed_port
    }

    fn build(store: Arc<MihomoStore>, options: CoreOptions, enabled: bool) -> Self {
        let client = reqwest::Client::builder()
            .timeout(HEALTH_TIMEOUT)
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let active = AtomicBool::new(options.slot_key.is_none()); // 全局内核恒活动
        Self {
            store,
            options,
            runtime: Mutex::new(Runtime::new(if enabled {
                CoreState::Idle
            } else {
                CoreState::Disabled
            })),
            notify: Notify::new(),
            sync_requested: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            active,
            client,
            enabled,
            fetch_policy: FetchPolicy::from_env(),
        }
    }

    /// 订阅变更后由 handler 调用：立刻唤醒对账，不再等 15s 心跳。
    pub fn request_sync(&self) {
        if !self.enabled {
            return;
        }
        self.sync_requested.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    /// 启动后台托管循环（幂等：只应在装配期调用一次）。
    pub fn spawn(self: &Arc<Self>) {
        if !self.enabled {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move { this.run().await });
    }

    pub async fn status(&self) -> CoreStatus {
        let runtime = self.runtime.lock().await;
        CoreStatus {
            state: runtime.state.label(),
            pid: runtime.pid,
            version: runtime.controller.as_ref().map(|item| item.version.clone()),
            subscription_id: runtime.subscription_id.clone(),
            subscription_name: runtime.subscription_name.clone(),
            error: runtime.error.clone(),
        }
    }

    /// 控制器入口：只给本域内部消费者（延迟巡测）用，secret 不出后端。
    pub async fn controller_endpoint(&self) -> Option<(u16, String)> {
        self.current_controller().await
    }

    /// 已真正生效的订阅与代次。巡测开始/结束都比对，防止把旧配置结果
    /// 记到刚切换的新订阅上。内核未 Running 时返回 None。
    pub async fn applied_snapshot(&self) -> Option<(String, u64)> {
        let runtime = self.runtime.lock().await;
        if runtime.state != CoreState::Running {
            return None;
        }
        runtime
            .applied_subscription_id
            .clone()
            .map(|id| (id, runtime.applied_generation))
    }

    pub async fn shutdown(&self) {
        if !self.enabled {
            return;
        }
        self.stopping.store(true, Ordering::SeqCst);
        self.notify.notify_one();
        self.stop_process().await;
    }

    async fn run(self: Arc<Self>) {
        tracing::info!(
            bin = %self.options.bin.display(),
            work = %self.options.work_dir.display(),
            "mihomo 内核托管已启动"
        );
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            self.reconcile().await;
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            let wait = self.next_wait().await;
            tokio::select! {
                _ = self.notify.notified() => {}
                _ = sleep(wait) => {}
            }
        }
        self.stop_process().await;
        tracing::info!("mihomo 内核托管已退出");
    }

    async fn next_wait(&self) -> Duration {
        let runtime = self.runtime.lock().await;
        match runtime.next_attempt {
            Some(at) => {
                let now = Instant::now();
                if at > now {
                    (at - now).min(RECONCILE_INTERVAL)
                } else {
                    Duration::from_millis(100)
                }
            }
            None => RECONCILE_INTERVAL,
        }
    }

    /// 一轮对账：会话开关 → 二进制 → 激活订阅 → 原文 → 配置 → 进程。
    async fn reconcile(&self) {
        let force = self.sync_requested.swap(false, Ordering::SeqCst);
        if force {
            let mut runtime = self.runtime.lock().await;
            runtime.next_attempt = None;
            runtime.backoff_index = 0;
        }

        // 槽位内核跟会话走：会话关了就收摊（全局巡测内核恒活动，不受此闸）
        if !self.active.load(Ordering::SeqCst) {
            self.go_idle().await;
            return;
        }

        if let Err(message) = self.binary_ready().await {
            self.set_unavailable(message).await;
            return;
        }
        let paths = match self.resolve_paths().await {
            Ok(paths) => paths,
            Err(message) => {
                self.set_error(message).await;
                self.schedule_retry().await;
                return;
            }
        };

        let active = match self.load_active().await {
            Ok(active) => active,
            Err(message) => {
                self.set_error(message).await;
                self.schedule_retry().await;
                return;
            }
        };
        let Some(row) = active else {
            self.go_idle().await;
            return;
        };

        let raw = match self.ensure_raw(&row).await {
            Ok(raw) => raw,
            Err(message) => {
                self.set_error(message).await;
                self.schedule_retry().await;
                return;
            }
        };

        let alive = self.child_alive().await;
        let raw_hash = hash_text(&raw);
        // 原文没变、内核健康、入口解析没到期：什么都不重建，只做心跳。
        // 兜底解析是串行十几个域名的控制器问答，解析抖一下还会把 hosts
        // 钉空、热重载成必失败的配置——不能每个 15s 心跳都跑一遍。
        if alive && self.applied_raw_matches(&raw_hash).await && !self.hosts_refresh_due().await {
            if let Some(version) = self.health_check().await {
                self.mark_running(&row, &version, None, &raw_hash).await;
                return;
            }
            let failures = {
                let mut runtime = self.runtime.lock().await;
                runtime.health_failures = runtime.health_failures.saturating_add(1);
                runtime.health_failures
            };
            if failures < 2 {
                return;
            }
            self.stop_process().await;
        }

        let (port, secret) = if alive {
            match self.current_controller().await {
                Some(pair) => pair,
                None => match free_port() {
                    Some(port) => (port, new_secret()),
                    None => {
                        self.set_error("找不到可用的本地控制器端口".to_string())
                            .await;
                        self.schedule_retry().await;
                        return;
                    }
                },
            }
        } else {
            match free_port() {
                Some(port) => (port, new_secret()),
                None => {
                    self.set_error("找不到可用的本地控制器端口".to_string())
                        .await;
                    self.schedule_retry().await;
                    return;
                }
            }
        };

        let interface = detect_interface();
        let hosts = self.resolve_node_hosts(&raw).await;
        // 只在这里记录“入口解析时刻”；健康心跳不碰它。
        {
            let mut runtime = self.runtime.lock().await;
            runtime.hosts_resolved_at = Some(Instant::now());
        }
        let mixed = self.options.mixed_port.unwrap_or(0);
        let config_text =
            match build_config(&raw, port, &secret, interface.as_deref(), &hosts, mixed) {
                Ok(text) => text,
                Err(message) => {
                    self.stop_process().await;
                    self.set_error(message).await;
                    self.schedule_retry().await;
                    return;
                }
            };
        let hash = hash_config(&row.id, &config_text);

        if alive {
            if self.applied_matches(&hash).await {
                if let Some(version) = self.health_check().await {
                    self.mark_running(&row, &version, Some(&hash), &raw_hash)
                        .await;
                    return;
                }
                let failures = {
                    let mut runtime = self.runtime.lock().await;
                    runtime.health_failures = runtime.health_failures.saturating_add(1);
                    runtime.health_failures
                };
                if failures < 2 {
                    return;
                }
                self.stop_process().await;
            } else {
                // 配置变了：写盘后热重载；重载失败再整进程重启
                if self.write_config(&paths, &config_text).await.is_ok()
                    && self.reload_config(port, &secret, &paths.config_path).await
                {
                    if let Some(version) = self.health_check().await {
                        self.mark_running(&row, &version, Some(&hash), &raw_hash)
                            .await;
                        return;
                    }
                }
                self.stop_process().await;
            }
        }

        self.start_process(&row, &config_text, port, secret, hash, &raw_hash, &paths)
            .await;
    }

    async fn resolve_paths(&self) -> Result<CorePaths, String> {
        tokio::fs::create_dir_all(&self.options.work_dir)
            .await
            .map_err(|error| format!("创建内核工作目录失败：{error}"))?;
        let work_dir = absolute(&self.options.work_dir);
        Ok(CorePaths {
            bin: absolute(&self.options.bin),
            config_path: work_dir.join("config.yaml"),
            log_path: work_dir.join("core.log"),
            work_dir,
        })
    }

    async fn binary_ready(&self) -> Result<(), String> {
        let metadata = tokio::fs::metadata(&self.options.bin)
            .await
            .map_err(|_| format!("内核二进制不存在：{}", self.options.bin.display()))?;
        if !metadata.is_file() {
            return Err(format!("内核路径不是文件：{}", self.options.bin.display()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if metadata.permissions().mode() & 0o111 == 0 {
                return Err(format!(
                    "内核二进制没有执行权限：{}",
                    self.options.bin.display()
                ));
            }
        }
        Ok(())
    }

    async fn load_active(&self) -> Result<Option<SubscriptionRow>, String> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            let Some(id) = store.active_id().map_err(|error| error.to_string())? else {
                return Ok(None);
            };
            store
                .get_subscription(&id)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "读取激活订阅任务失败".to_string())?
    }

    /// v2 之前入库的订阅没有原文：拉起内核前补抓一次并写回。
    async fn ensure_raw(&self, row: &SubscriptionRow) -> Result<String, String> {
        if let Some(raw) = row.raw.as_deref() {
            if !raw.trim().is_empty() {
                return Ok(raw.to_string());
            }
        }
        let fetched = fetcher::fetch_subscription(&row.url, &self.fetch_policy)
            .await
            .map_err(|error| format!("订阅原文缺失，补抓失败：{}", error.message))?;
        let raw = String::from_utf8_lossy(&fetched.body).into_owned();
        if raw.trim().is_empty() {
            return Err("订阅原文为空".to_string());
        }
        let store = self.store.clone();
        let id = row.id.clone();
        let raw_for_store = raw.clone();
        tokio::task::spawn_blocking(move || store.set_subscription_raw(&id, &raw_for_store))
            .await
            .map_err(|_| "保存订阅原文任务失败".to_string())?
            .map_err(|error| error.to_string())?;
        tracing::info!(subscription = %row.name, "订阅原文已补抓并入库");
        Ok(raw)
    }

    /// 节点域名解析兜底：机场入口域名经常整批从公共 DNS 消失
    /// （NXDOMAIN/SERVFAIL），此时向宿主代理的外部控制器问一版解析，
    /// 以 hosts 钉进内核配置；fake-ip 段的答案不要。
    /// 只在（重）建配置时调用。成功结果落 settings 缓存；兜底源没配或
    /// 挂掉时沿用缓存，绝不把 hosts 钉空——钉空 = 热重载出必失败配置。
    async fn resolve_node_hosts(&self, raw: &str) -> Vec<(String, String)> {
        let domains = server_domains(raw);
        if domains.is_empty() {
            return Vec::new();
        }
        let cached = self.load_hosts_cache().await;
        let mut fresh = Vec::new();
        if let Some((base, secret)) = self.fallback_dns().await {
            for domain in &domains {
                if let Some(ip) = self.query_fallback_dns(&base, &secret, domain).await {
                    fresh.push((domain.clone(), ip));
                }
            }
        }
        // 新解析优先，没问到的域补缓存
        let mut hosts = fresh.clone();
        for (domain, ip) in &cached {
            if domains.iter().any(|item| item == domain)
                && !hosts.iter().any(|(seen, _)| seen == domain)
            {
                hosts.push((domain.clone(), ip.clone()));
            }
        }
        if fresh.is_empty() {
            if !hosts.is_empty() {
                tracing::warn!(
                    count = hosts.len(),
                    "宿主控制器兜底解析不可用，沿用上次缓存的入口解析"
                );
            }
        } else {
            tracing::info!(count = fresh.len(), "节点入口解析已从宿主控制器兜底补齐");
            self.save_hosts_cache(&hosts).await;
        }
        hosts
    }

    async fn load_hosts_cache(&self) -> Vec<(String, String)> {
        let store = self.store.clone();
        let raw = tokio::task::spawn_blocking(move || store.get_setting(HOSTS_CACHE_KEY))
            .await
            .ok()
            .and_then(|value| value.ok())
            .flatten();
        let Some(raw) = raw else {
            return Vec::new();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    async fn save_hosts_cache(&self, hosts: &[(String, String)]) {
        let Ok(payload) = serde_json::to_string(hosts) else {
            return;
        };
        let store = self.store.clone();
        let _ =
            tokio::task::spawn_blocking(move || store.set_setting(HOSTS_CACHE_KEY, Some(&payload)))
                .await;
    }

    /// 兜底解析源：settings 里的 fallback_dns_url / fallback_dns_secret
    /// （宿主代理的外部控制器，FlClash 同款 API）。未配置返回 None。
    async fn fallback_dns(&self) -> Option<(String, String)> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || {
            let url = store.get_setting("fallback_dns_url").ok().flatten()?;
            let secret = store.get_setting("fallback_dns_secret").ok().flatten()?;
            Some((url.trim().trim_end_matches('/').to_string(), secret))
        })
        .await
        .ok()
        .flatten()
    }

    async fn query_fallback_dns(&self, base: &str, secret: &str, domain: &str) -> Option<String> {
        let url = format!(
            "{base}/dns/query?name={}&type=A",
            super::probe::percent_encode(domain)
        );
        let response = self
            .client
            .get(&url)
            .bearer_auth(secret)
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let value: serde_json::Value = response.json().await.ok()?;
        value
            .get("Answer")?
            .as_array()?
            .iter()
            .filter(|entry| entry.get("type").and_then(serde_json::Value::as_i64) == Some(1))
            .filter_map(|entry| entry.get("data").and_then(serde_json::Value::as_str))
            // TUN fake-ip 段的答案对直连拨号没有意义
            .find(|ip| !ip.starts_with("198.18."))
            .map(str::to_string)
    }

    async fn child_alive(&self) -> bool {
        let mut runtime = self.runtime.lock().await;
        let (alive, exited) = match runtime.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => (true, None),
                Ok(Some(status)) => (false, Some(format!("内核进程退出（{status}）"))),
                Err(error) => (false, Some(format!("内核状态读取失败：{error}"))),
            },
            None => (false, None),
        };
        if !alive {
            runtime.child = None;
            runtime.pid = None;
            runtime.controller = None;
            runtime.applied = None;
            runtime.hosts_resolved_at = None;
            runtime.applied_subscription_id = None;
            runtime.health_failures = 0;
            if let Some(message) = exited {
                runtime.error = Some(message);
                runtime.state = CoreState::Error;
            }
        }
        alive
    }

    async fn current_controller(&self) -> Option<(u16, String)> {
        let runtime = self.runtime.lock().await;
        runtime
            .controller
            .as_ref()
            .map(|controller| (controller.port, controller.secret.clone()))
    }

    async fn applied_matches(&self, hash: &str) -> bool {
        let runtime = self.runtime.lock().await;
        runtime
            .applied
            .as_ref()
            .map_or(false, |applied| applied.hash == hash)
    }

    async fn applied_raw_matches(&self, raw_hash: &str) -> bool {
        let runtime = self.runtime.lock().await;
        runtime.applied_raw.as_deref() == Some(raw_hash)
    }

    /// 入口解析到期（HOSTS_TTL）就重新问一轮兜底源。
    async fn hosts_refresh_due(&self) -> bool {
        let runtime = self.runtime.lock().await;
        runtime
            .hosts_resolved_at
            .map_or(true, |at| at.elapsed() >= HOSTS_TTL)
    }

    async fn health_check(&self) -> Option<String> {
        let (port, secret) = self.current_controller().await?;
        let url = format!("http://127.0.0.1:{port}/version");
        let response = self
            .client
            .get(&url)
            .bearer_auth(&secret)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let value: serde_json::Value = response.json().await.ok()?;
        value
            .get("version")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
    }

    async fn write_config(&self, paths: &CorePaths, text: &str) -> Result<(), String> {
        tokio::fs::create_dir_all(&paths.work_dir)
            .await
            .map_err(|error| format!("创建内核工作目录失败：{error}"))?;
        let temporary = paths.config_path.with_extension("yaml.tmp");
        tokio::fs::write(&temporary, text)
            .await
            .map_err(|error| format!("写内核配置失败：{error}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tokio::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
                .await;
        }
        tokio::fs::rename(&temporary, &paths.config_path)
            .await
            .map_err(|error| format!("替换内核配置失败：{error}"))?;
        Ok(())
    }

    async fn reload_config(&self, port: u16, secret: &str, config_path: &Path) -> bool {
        let url = format!("http://127.0.0.1:{port}/configs?force=true");
        let body = json!({ "path": config_path.to_string_lossy() });
        match self
            .client
            .put(&url)
            .bearer_auth(secret)
            .json(&body)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                tracing::info!("mihomo 内核配置已热重载");
                true
            }
            Ok(response) => {
                tracing::warn!(status = %response.status(), "mihomo 内核热重载被拒绝");
                false
            }
            Err(error) => {
                tracing::warn!(error = %error, "mihomo 内核热重载请求失败");
                false
            }
        }
    }

    /// 标记内核在跑。`hash` 传 None 表示配置没动（心跳路径），只刷新版本；
    /// 只有真正应用了新配置才推进 generation，巡测据此判断结果是否过期。
    async fn mark_running(
        &self,
        row: &SubscriptionRow,
        version: &str,
        hash: Option<&str>,
        raw_hash: &str,
    ) {
        let mut runtime = self.runtime.lock().await;
        if let Some(controller) = runtime.controller.as_mut() {
            controller.version = version.to_string();
        }
        let new_apply = hash.is_some_and(|hash| {
            runtime.applied.as_ref().map(|item| item.hash.as_str()) != Some(hash)
                || runtime.applied_subscription_id.as_deref() != Some(row.id.as_str())
        });
        if new_apply {
            runtime.applied_generation = runtime.applied_generation.saturating_add(1);
        }
        if let Some(hash) = hash {
            runtime.applied = Some(Applied {
                hash: hash.to_string(),
            });
        }
        runtime.applied_raw = Some(raw_hash.to_string());
        runtime.applied_subscription_id = Some(row.id.clone());
        runtime.subscription_id = Some(row.id.clone());
        runtime.subscription_name = Some(row.name.clone());
        runtime.state = CoreState::Running;
        runtime.error = None;
        runtime.next_attempt = None;
        runtime.backoff_index = 0;
        runtime.health_failures = 0;
    }

    async fn start_process(
        &self,
        row: &SubscriptionRow,
        config_text: &str,
        port: u16,
        secret: String,
        hash: String,
        raw_hash: &str,
        paths: &CorePaths,
    ) {
        if let Err(message) = self.write_config(paths, config_text).await {
            self.set_error(message).await;
            self.schedule_retry().await;
            return;
        }
        let log_file = match std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&paths.log_path)
        {
            Ok(file) => file,
            Err(error) => {
                self.set_error(format!("打开内核日志失败：{error}")).await;
                self.schedule_retry().await;
                return;
            }
        };
        let (stdout, stderr) = match (log_file.try_clone(), log_file.try_clone()) {
            (Ok(stdout), Ok(stderr)) => (stdout, stderr),
            _ => {
                self.set_error("复制内核日志句柄失败".to_string()).await;
                self.schedule_retry().await;
                return;
            }
        };

        let mut command = Command::new(&paths.bin);
        command
            .arg("-d")
            .arg(&paths.work_dir)
            .arg("-f")
            .arg(&paths.config_path)
            .current_dir(&paths.work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        // 宿主若带代理环境变量，内核可能把出站再绕回宿主代理；一律摘掉
        for name in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
        ] {
            command.env_remove(name);
        }

        let child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.set_error(format!("拉起内核失败：{error}")).await;
                self.schedule_retry().await;
                return;
            }
        };
        let pid = child.id();
        {
            let mut runtime = self.runtime.lock().await;
            runtime.state = CoreState::Starting;
            runtime.child = Some(child);
            runtime.pid = pid;
            runtime.controller = Some(Controller {
                port,
                secret: secret.clone(),
                version: String::new(),
            });
            runtime.subscription_id = Some(row.id.clone());
            runtime.subscription_name = Some(row.name.clone());
            runtime.error = None;
        }

        let deadline = Instant::now() + START_TIMEOUT;
        let mut version = None;
        while Instant::now() < deadline {
            if let Some(found) = self.health_check().await {
                version = Some(found);
                break;
            }
            let exited = {
                let mut runtime = self.runtime.lock().await;
                match runtime.child.as_mut() {
                    Some(child) => matches!(child.try_wait(), Ok(Some(_))),
                    None => true,
                }
            };
            if exited {
                break;
            }
            sleep(Duration::from_millis(200)).await;
        }

        match version {
            Some(version) => {
                self.mark_running(row, &version, Some(&hash), raw_hash)
                    .await;
                tracing::info!(pid = ?pid, port, version = %version, "mihomo 内核已启动");
            }
            None => {
                let tail = read_log_tail(&paths.log_path).await;
                self.stop_process().await;
                self.set_error(format!(
                    "内核启动失败（{}s 内未就绪）{tail}",
                    START_TIMEOUT.as_secs()
                ))
                .await;
                self.schedule_retry().await;
            }
        }
    }

    async fn stop_process(&self) {
        let child = {
            let mut runtime = self.runtime.lock().await;
            runtime.controller = None;
            runtime.applied = None;
            runtime.hosts_resolved_at = None;
            runtime.applied_subscription_id = None;
            runtime.health_failures = 0;
            runtime.pid = None;
            if matches!(runtime.state, CoreState::Running | CoreState::Starting) {
                runtime.state = CoreState::Idle;
            }
            runtime.child.take()
        };
        if let Some(mut child) = child {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
        }
    }

    async fn go_idle(&self) {
        self.stop_process().await;
        let mut runtime = self.runtime.lock().await;
        let changed = runtime.state != CoreState::Idle || runtime.error.is_some();
        runtime.state = CoreState::Idle;
        runtime.error = None;
        runtime.subscription_id = None;
        runtime.subscription_name = None;
        runtime.next_attempt = None;
        runtime.backoff_index = 0;
        drop(runtime);
        if changed {
            tracing::info!("mihomo 内核空闲：没有激活订阅");
        }
    }

    async fn set_unavailable(&self, message: String) {
        self.stop_process().await;
        let mut runtime = self.runtime.lock().await;
        let changed =
            runtime.state != CoreState::Unavailable || runtime.error.as_deref() != Some(&message);
        runtime.state = CoreState::Unavailable;
        runtime.error = Some(message.clone());
        drop(runtime);
        if changed {
            tracing::warn!(error = %message, "mihomo 内核不可用");
        }
    }

    /// 同步失败：进程还活着就保持 Running（旧配置继续服务），只记错误。
    async fn set_error(&self, message: String) {
        let mut runtime = self.runtime.lock().await;
        let running = match runtime.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        };
        let next_state = if running {
            CoreState::Running
        } else {
            CoreState::Error
        };
        let changed = runtime.state != next_state || runtime.error.as_deref() != Some(&message);
        runtime.state = next_state;
        runtime.error = Some(message.clone());
        drop(runtime);
        if changed {
            tracing::warn!(error = %message, "mihomo 内核同步失败");
        }
    }

    async fn schedule_retry(&self) {
        let mut runtime = self.runtime.lock().await;
        let index = runtime.backoff_index.min(BACKOFF_SECONDS.len() - 1);
        let seconds = BACKOFF_SECONDS[index];
        runtime.backoff_index = (index + 1).min(BACKOFF_SECONDS.len() - 1);
        runtime.next_attempt = Some(Instant::now() + Duration::from_secs(seconds));
    }
}

fn free_port() -> Option<u16> {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .ok()
        .and_then(|listener| listener.local_addr().ok())
        .map(|address| address.port())
}

/// 主表默认出口网卡（/proc/net/route 只暴露主表）。显式绑网卡才能绕开
/// 宿主 TUN——mihomo 自带的 auto-detect-interface 会跟着 ip rule 把出口
/// 检测成 TUN 虚拟网卡，绑上去等于没绕开。多条默认路由取 metric 最小的。
fn detect_interface() -> Option<String> {
    let content = std::fs::read_to_string("/proc/net/route").ok()?;
    let mut best: Option<(u64, String)> = None;
    for line in content.lines().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 8 || fields[1] != "00000000" {
            continue;
        }
        let metric = fields[6].parse::<u64>().unwrap_or(u64::MAX);
        if best.as_ref().map_or(true, |(current, _)| metric < *current) {
            best = Some((metric, fields[0].to_string()));
        }
    }
    best.map(|(_, name)| name)
}

fn new_secret() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn hash_config(subscription_id: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(subscription_id.as_bytes());
    hasher.update(b"\n");
    hasher.update(text.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finalize().as_slice())
}

fn hash_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finalize().as_slice())
}

async fn read_log_tail(path: &Path) -> String {
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let start = bytes.len().saturating_sub(LOG_TAIL_BYTES);
            let text = String::from_utf8_lossy(&bytes[start..]);
            let text = text.trim();
            if text.is_empty() {
                String::new()
            } else {
                format!("：{text}")
            }
        }
        Err(_) => String::new(),
    }
}
