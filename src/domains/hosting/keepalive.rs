//! 保活调度：Colab 的运行时按**内核活动**判空闲（约 90 分钟回收），
//! 光开着页面不算。所以每 10 分钟对在线会话执行一次空语句，把内核喂活。
//!
//! 只对「浏览器正在跑」的账号动手：
//! - 票必须从活 profile 的 CDP 收割（静态 jar 是死卡，实测 3 分钟就 401）；
//! - 收割到的票顺便回写 jar（续杯 2.0），协议层随时可用；
//! - 出口走账号自己的槽位代理，和浏览器同一个 IP。
//!
//! 没有浏览器的账号直接跳过并记原因——不为了保活偷偷拉起一堆浏览器，
//! 那是轮换调度该做的决策，不是保活的职责。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::browser::BrowserRuntime;
use super::kernel::KernelClient;
use super::protocol::{assignments_from_raw, ProtocolClient, RpcVerdict};
use super::screen;
use super::store::AccountStore;
use crate::domains::mihomo::SlotCores;

/// 心跳间隔：Colab 空闲阈值约 90 分钟，10 分钟一次留足余量（也够保守，
/// 不会造成风控流量）。
pub const KEEPALIVE_INTERVAL_SECS: u64 = 600;

/// 每个账号的保活状态（API 读给面板看）。
#[derive(Clone, Default)]
pub struct KeepaliveEntry {
    pub last_tick: Option<u64>,
    pub last_error: Option<String>,
    /// 该账号当前的会话短名（ListAssignments 结果）
    pub sessions: Vec<String>,
    /// 本轮是否成功执行过心跳
    pub alive: bool,
}

/// 保活状态表：任务写，API 读。
pub struct KeepaliveState {
    entries: Mutex<HashMap<u32, KeepaliveEntry>>,
}

impl KeepaliveState {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn snapshot(&self) -> HashMap<u32, KeepaliveEntry> {
        self.entries.lock().expect("keepalive lock").clone()
    }

    fn record(&self, id: u32, entry: KeepaliveEntry) {
        self.entries.lock().expect("keepalive lock").insert(id, entry);
    }
}

impl Default for KeepaliveState {
    fn default() -> Self {
        Self::new()
    }
}

/// 点火：域内自持循环，main.rs 只负责调用。
pub fn spawn(
    store: Arc<AccountStore>,
    runtime: Arc<BrowserRuntime>,
    slots: Arc<SlotCores>,
    state: Arc<KeepaliveState>,
) {
    tokio::spawn(async move {
        // 启动先等一会儿：让浏览器/内核先稳定，别和启动风暴抢资源
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            tick(&store, &runtime, &slots, &state).await;
            tokio::time::sleep(Duration::from_secs(KEEPALIVE_INTERVAL_SECS)).await;
        }
    });
}

async fn tick(
    store: &Arc<AccountStore>,
    _runtime: &Arc<BrowserRuntime>,
    slots: &Arc<SlotCores>,
    state: &Arc<KeepaliveState>,
) {
    let accounts = match store.list() {
        Ok(accounts) => accounts,
        Err(error) => {
            tracing::warn!(%error, "保活：读台账失败");
            return;
        }
    };
    for account in accounts {
        let id = account.meta.id;
        let mut entry = KeepaliveEntry {
            last_tick: Some(super::handlers::now_secs()),
            ..Default::default()
        };
        let port = super::handlers::session_port(id);
        // 浏览器没跑：跳过（不偷偷拉起）
        if !BrowserRuntime::alive(port).await {
            entry.last_error = Some("浏览器未运行".to_string());
            state.record(id, entry);
            continue;
        }
        // 从活 profile 收割票（这是唯一可信的票来源）
        let jar = match screen::harvest_cookies(port).await {
            Ok(Some(jar)) => jar,
            Ok(None) => {
                entry.last_error = Some("浏览器里没有完整登录态".to_string());
                state.record(id, entry);
                continue;
            }
            Err(error) => {
                entry.last_error = Some(format!("收割失败：{error}"));
                state.record(id, entry);
                continue;
            }
        };
        // 顺手续杯：新票回写 jar
        let _ = store.write_jar(id, &jar);
        // 出口与浏览器一致
        let proxy = slots
            .ensure_running(&format!("acc:{id}"))
            .await
            .map(|mixed| format!("127.0.0.1:{mixed}"));
        let protocol = match ProtocolClient::new(proxy.as_deref(), 0) {
            Ok(client) => client,
            Err(error) => {
                entry.last_error = Some(error.to_string());
                state.record(id, entry);
                continue;
            }
        };
        match protocol.list_assignments(&jar).await {
            RpcVerdict::Ok(value) => {
                let assignments = assignments_from_raw(&value);
                entry.sessions = assignments.iter().map(|a| a.short_name.clone()).collect();
                for assignment in &assignments {
                    let (Some(runtime_url), Some(jwt)) = (&assignment.runtime_url, &assignment.jwt)
                    else {
                        continue;
                    };
                    let Ok(kernel) = KernelClient::new(proxy.as_deref()) else {
                        continue;
                    };
                    // 复用现有内核（别每次 tick 新建，session 会累积）
                    let kernel_id = match kernel.list_kernels(runtime_url, jwt).await {
                        Ok(existing) if !existing.is_empty() => existing[0].clone(),
                        _ => match kernel.create_kernel(runtime_url, jwt).await {
                            Ok((kid, _)) => kid,
                            Err(error) => {
                                entry.last_error = Some(format!("建内核失败：{error}"));
                                continue;
                            }
                        },
                    };
                    // 保活 session id 用固定前缀：Jupyter 只拿它做消息路由，
                    // 不需要先在 /api/sessions 注册
                    let session_id = format!("tianting-keepalive-{id}");
                    match kernel
                        .exec(runtime_url, jwt, &kernel_id, &session_id, "pass")
                        .await
                    {
                        Ok(output) if output.error.is_none() => {
                            entry.alive = true;
                            tracing::info!(
                                account = id,
                                session = %assignment.short_name,
                                "保活心跳完成"
                            );
                        }
                        Ok(output) => {
                            entry.last_error = Some(format!(
                                "执行报错：{}",
                                output.error.unwrap_or_default()
                            ));
                        }
                        Err(error) => {
                            entry.last_error = Some(format!("执行失败：{error}"));
                        }
                    }
                }
                if assignments.is_empty() {
                    tracing::debug!(account = id, "保活：账号当前没有会话");
                }
            }
            RpcVerdict::AuthDead => {
                entry.last_error = Some("协议判死（401/403），需要重新登录".to_string());
            }
            RpcVerdict::Failed(error) => {
                entry.last_error = Some(error);
            }
        }
        tracing::info!(
            account = id,
            alive = entry.alive,
            sessions = ?entry.sessions,
            error = ?entry.last_error,
            "保活 tick"
        );
        state.record(id, entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_isolated_copy() {
        let state = KeepaliveState::new();
        state.record(
            1,
            KeepaliveEntry {
                last_tick: Some(100),
                alive: true,
                ..Default::default()
            },
        );
        let snapshot = state.snapshot();
        assert_eq!(snapshot.len(), 1);
        assert!(snapshot[&1].alive);
        // 改快照不影响内部状态
        drop(snapshot);
        assert_eq!(state.snapshot().len(), 1);
    }
}
