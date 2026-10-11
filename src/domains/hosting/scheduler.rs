//! hosting 域·保鲜调度（续杯 2.0）：对**每个有罐的账号**做验活+续命——
//! 协议请求的响应里谷歌会下发新令牌，jar_alive 接住回写罐子，罐子自参与
//! 轮换（死卡变活卡）。这是"账号在你主浏览器里继续用也不掉线"的正解。
//! daemon 活着的账号额外先收割浏览器里的热罐。频率 20 分钟，远小于宽限窗。

use std::time::Duration;

use crate::app::AppState;

use super::daemon;
use super::handlers::{jar_alive, refresh_and_validate};

const PERIOD: Duration = Duration::from_secs(20 * 60);

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(PERIOD);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let Some(hosting) = state.hosting.clone() else { continue };
            for meta in hosting.accounts.list() {
                let Some(jar) = hosting.accounts.load_jar(&meta.name) else { continue };
                // daemon 活着先收割热罐（浏览器里的卡最热），顺带验活
                let daemon_running = match meta.debug_port {
                    Some(port) => daemon::debug_alive(port).await,
                    None => false,
                };
                if daemon_running {
                    match refresh_and_validate(&hosting, &meta.name).await {
                        Ok((alive, email, source)) => tracing::info!(
                            account = %meta.name, alive, source,
                            email = email.as_deref().unwrap_or("?"),
                            "保鲜完成（收割+续命）"
                        ),
                        Err(error) => tracing::warn!(
                            account = %meta.name, error = %error.message, "保鲜失败"
                        ),
                    }
                } else {
                    // 纯协议续命：验活 + 新票回写
                    match jar_alive(&hosting, &meta.name, &jar).await {
                        Ok((alive, _)) => tracing::info!(account = %meta.name, alive, "续命完成"),
                        Err(error) => tracing::warn!(account = %meta.name, %error, "续命失败"),
                    }
                }
            }
        }
    });
}
