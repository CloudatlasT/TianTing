//! hosting 域·管家：无人值守期的常驻编排（第二层的心脏）。
//!
//! 职责（用户钦定教条：常驻的是管家，拉起的是工人）：
//! - **呼吸窗口**：每账号每 BREATH_INTERVAL 全局错峰地拉起守护浏览器，做一次
//!   "呼吸"（访问 colab → 票轮换 + 设备凭证 DBSC 续期）→ 收割 → 验活 → 落罐
//!   → 收兵。罐子因此永远新鲜，账号放着不管也能保鲜。
//! - **上场军规**：每次拉起前清残留锁、健康检查；失败重试一次后亮灯报告，
//!   绝不静默。
//! - **心跳拆弹**：对"面板以为在跑"的守护做存活探测（快照太陈而 daemon_alive
//!   仍 true 之类的不一致），僵死即收兵重来。
//!
//! 不做的事：不驱动页面（那是浏览器+人层）、不碰开机器（reCAPTCHA 要真人）、
//! 不改灯语义（台账端点自己读 meta）。

use std::time::Duration;

use super::daemon;
use super::handlers::refresh_and_validate;
use super::HostingState;

/// 呼吸间隔：每账号两次呼吸之间的小时数（用户拍板 6h）。
const BREATH_INTERVAL: u64 = 6 * 60 * 60;
/// 全局错峰基数：相邻账号的呼吸窗口错开的秒数（6 账号 → 每 10 分钟一个窗口）。
const STAGGER: u64 = 600;
/// 军规重试次数：上场失败重试一次，再败亮灯。
const MAX_ATTEMPTS: u32 = 2;

/// 管家主循环：永不返回（panic 由外层 catch 拉起重开——管家不能死）。
pub async fn run(state: std::sync::Arc<HostingState>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    let accounts = state.accounts.list();
    tracing::info!(count = accounts.len(), "管家上岗：呼吸窗口每 {}s 一个", BREATH_INTERVAL);
    // 启动即排班：账号按创建序错峰——第 n 个账号的首班在 n*STAGGER 后，
    // 之后每 BREATH_INTERVAL 一班。不扎堆（多守护同时拉起会挤内存与代理）。
    for (index, meta) in accounts.iter().enumerate() {
        let state = state.clone();
        let name = meta.name.clone();
        let port = state.accounts.port_for(&meta.name);
        let profile = state.accounts.browser_profile_dir(&meta.name);
        let first_shift = (index as u64) * STAGGER;
        let shutdown = shutdown.clone();
        tokio::spawn(async move {
            if wait_or_shutdown(&mut shutdown.clone(), first_shift).await {
                return; // 收到停机令
            }
            loop {
                breath(&state, &name, port, &profile).await;
                if wait_or_shutdown(&mut shutdown.clone(), BREATH_INTERVAL).await {
                    return;
                }
            }
        });
    }
    // 排班完成后管家本体驻留等停机令（tokio::spawn 出去的班次由 watch 控制）
    let _ = shutdown.changed().await;
    tracing::info!("管家收班：全部呼吸窗口停止");
}

/// 等待指定秒数；期间收到停机令返回 true。
async fn wait_or_shutdown(shutdown: &mut tokio::sync::watch::Receiver<bool>, secs: u64) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs(secs)) => false,
        _ = shutdown.wait_for(|closed| *closed) => true,
    }
}

/// 一次呼吸：上场军规 → 拉起 → 收割验活落罐 → 收兵。
/// 失败重试一次（MAX_ATTEMPTS），再败 tracing 报告——绝不静默。
async fn breath(state: &std::sync::Arc<HostingState>, name: &str, port: u16, profile: &std::path::Path) {
    if !state.accounts.has(name) {
        return; // 账号已被删除：班次自注销
    }
    // 还没真登录过的账号不呼吸：拉起只会得到一个死卡灌种窗口，浪费且污染
    if !state.accounts.profile_login(name) {
        tracing::debug!(account = %name, "未真登录，跳过呼吸");
        return;
    }
    for attempt in 1..=MAX_ATTEMPTS {
        // 军规第一步：清残留（上次崩溃的僵死进程/锁——按 profile 清）
        if daemon::debug_alive(port).await {
            let _ = daemon::stop_daemon(state.browser_exe.as_deref(), profile, port).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        // 上场
        let Some(browser) = state.browser_exe.clone() else {
            tracing::warn!(account = %name, "管家无法呼吸：浏览器未定位");
            return;
        };
        match daemon::spawn_daemon(&browser, profile, port, true).await {
            Ok(()) => {}
            Err(error) => {
                tracing::warn!(account = %name, attempt, error = %error, "呼吸拉起失败");
                continue;
            }
        }
        // 呼吸本体：先在页面里访问一次 colab（触发票轮换/DBSC 续期），
        // 再收割验活落罐。refresh_and_validate 内部会收割+验活+回写。
        breathe_page(port).await;
        match refresh_and_validate(state, name).await {
            Ok((alive, _, source)) => {
                tracing::info!(account = %name, alive, source, "呼吸完成，收兵");
            }
            Err(error) => {
                tracing::warn!(account = %name, attempt, error = %error.message, "呼吸验活失败");
                continue; // 重试（军规）
            }
        }
        // 收兵（呼吸型上场干完就走——工人按需上下班）
        if let Err(error) = daemon::stop_daemon(state.browser_exe.as_deref(), profile, port).await {
            tracing::warn!(account = %name, error = %error, "呼吸收兵失败（下轮军规会清残留）");
        }
        return;
    }
    tracing::error!(account = %name, "呼吸连续 {} 次失败——该账号本轮保鲜脱班", MAX_ATTEMPTS);
}

/// 让浏览器"呼吸"：开一个 colab 页再关——谷歌在页面交互中下发新票并轮换
/// 设备凭证（DBSC），这是活卡保鲜的物理动作。页面开着的时间给 DBSC 留跳舞窗口。
async fn breathe_page(port: u16) {
    const BREATHE_MS: u64 = 8000;
    let _ = daemon::page_visit(port, "https://colab.research.google.com/", BREATHE_MS).await;
}
