//! 签到域定时任务：每日结算（北京时间 0 点市场日更新 + 全员计息）。
//! 原身 Koishi 的 0 点 setTimeout 语义；启动时先补跑错过的天（桌面部署会关机）。
//! 调度住域内，main.rs 只负责点火。

use std::sync::Arc;

use super::rules;
use super::CheckinStore;

pub fn spawn(store: Arc<CheckinStore>) {
    tokio::spawn(async move {
        let today = rules::beijing_today();
        let now = rules::beijing_now().to_rfc3339();
        let catch_up_store = store.clone();
        let catch_up = tokio::task::spawn_blocking(move || {
            catch_up_store.catch_up_if_needed(&today, &now)
        })
        .await;
        match catch_up {
            Ok(Ok(true)) => tracing::info!("签到域：启动补偿结算完成"),
            Ok(Ok(false)) => {}
            Ok(Err(error)) => tracing::warn!(error = %error, "签到域：启动补偿结算失败"),
            Err(_) => tracing::warn!("签到域：启动补偿结算任务崩溃"),
        }
        loop {
            tokio::time::sleep(rules::duration_until_next_beijing_midnight()).await;
            let store = store.clone();
            let now = rules::beijing_now().to_rfc3339();
            let settled = tokio::task::spawn_blocking(move || store.daily_settlement(&now)).await;
            match settled {
                Ok(Ok(accounts)) => tracing::info!(accounts, "签到域：每日结算完成"),
                Ok(Err(error)) => tracing::warn!(error = %error, "签到域：每日结算失败"),
                Err(_) => tracing::warn!("签到域：每日结算任务崩溃"),
            }
        }
    });
}
