//! hosting 域·保鲜调度：只有浏览器活着的账号才值得保鲜——cookie 轮换源是
//! 常驻 Chrome，浏览器没跑的账号快照本就陈不了，定时 ping 纯属白造自动化
//! 流量（风控减分）。周期做两件事：收割新罐入库 + 验活更新台账灯；
//! 频率取 20 分钟（谷歌轮换"几十分钟就陈"，再密无益）。

use std::time::Duration;

use crate::app::AppState;

use super::daemon;
use super::handlers::refresh_and_validate;

const PERIOD: Duration = Duration::from_secs(20 * 60);

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(PERIOD);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let Some(hosting) = state.hosting.clone() else { continue };
            for meta in hosting.accounts.list() {
                let Some(port) = meta.debug_port else { continue };
                if !daemon::debug_alive(port).await {
                    continue; // 浏览器没跑：没有轮换源，不碰它
                }
                match refresh_and_validate(&hosting, &meta.name).await {
                    Ok((alive, email, source)) => tracing::info!(
                        account = %meta.name,
                        alive,
                        source,
                        email = email.as_deref().unwrap_or("?"),
                        "保鲜完成"
                    ),
                    Err(error) => {
                        tracing::warn!(account = %meta.name, error = %error.message, "保鲜失败")
                    }
                }
            }
        }
    });
}
