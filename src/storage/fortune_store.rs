//! 签到域存储：档案（钱包/银行/经验/连签）、签到流水、账本、市场。
//! 表结构由 identity_store 的 v4 迁移负责，本层只做 SQL 与账务规则；
//! 必须在 IdentityStore 初始化之后构建（迁移先行）。

use crate::domain::fortune::{
    draw_event, market_daily_step, previous_day, roll_rewards, streak_bonus, LevelTable,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct FortuneInitError(pub String);

impl std::fmt::Display for FortuneInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FortuneInitError {}

pub struct FortuneStore {
    db_path: PathBuf,
    events: Vec<(String, String, String)>,
    levels: LevelTable,
}

impl FortuneStore {
    /// 事件库与等级表直接读前端随包资产（public/card-data/*.json），
    /// 单一数据源，不复制配置。
    pub fn new(db_path: &Path, public_dir: &Path) -> Result<Self, FortuneInitError> {
        let events_raw = std::fs::read_to_string(public_dir.join("card-data/events.json"))
            .map_err(|e| FortuneInitError(format!("read events.json: {e}")))?;
        let events_value: serde_json::Value =
            serde_json::from_str(&events_raw).map_err(|e| FortuneInitError(format!("parse events.json: {e}")))?;
        let events: Vec<(String, String, String)> = events_value
            .as_array()
            .ok_or_else(|| FortuneInitError("events.json 应为数组".to_string()))?
            .iter()
            .filter_map(|item| {
                Some((
                    item.get("name")?.as_str()?.to_string(),
                    item.get("good").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    item.get("bad").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                ))
            })
            .collect();
        if events.is_empty() {
            return Err(FortuneInitError("events.json 无有效事件".to_string()));
        }
        let settings_raw = std::fs::read_to_string(public_dir.join("card-data/settings.json"))
            .map_err(|e| FortuneInitError(format!("read settings.json: {e}")))?;
        let settings: serde_json::Value =
            serde_json::from_str(&settings_raw).map_err(|e| FortuneInitError(format!("parse settings.json: {e}")))?;
        let levels = LevelTable::from_json(&settings)
            .ok_or_else(|| FortuneInitError("settings.json 缺 defaultLevelInfo".to_string()))?;
        Ok(Self { db_path: db_path.to_path_buf(), events, levels })
    }

    fn connect(&self) -> Result<Connection, rusqlite::Error> {
        let connection = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        connection.busy_timeout(std::time::Duration::from_millis(5000))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        Ok(connection)
    }

    /// 卡片快照：档案 + 今日签到 + 今日经验增量，字段名与前端 CardSnapshot 对齐。
    pub fn snapshot(
        &self,
        user_id: &str,
        username: &str,
        today: &str,
    ) -> Result<serde_json::Value, rusqlite::Error> {
        let connection = self.connect()?;
        snapshot_on(&connection, user_id, username, today)
    }

    /// 签到：幂等（同日同人以已签到返回）。奖励随当前等级与运势即时结算，
    /// 连签跨断即重置；账本两笔记账；未读利息随签到懒结算清零（原身
    /// settlePersonalInterest 语义）。返回 (签到后的快照, 是否已签过)。
    pub fn sign(
        &self,
        user_id: &str,
        username: &str,
        today: &str,
        signed_at: &str,
        now: &str,
        luck: i64,
    ) -> Result<(serde_json::Value, bool), rusqlite::Error> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO profiles (user_id, updated_at) VALUES (?1, ?2)",
            rusqlite::params![user_id, now],
        )?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT signed_at FROM checkins WHERE user_id = ?1 AND day = ?2",
                rusqlite::params![user_id, today],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            let snapshot = snapshot_on(&tx, user_id, username, today)?;
            return Ok((snapshot, true));
        }
        let (total_exp, prev_streak, last_sign_day, wallet): (i64, i64, Option<String>, i64) = tx
            .query_row(
                "SELECT total_exp, streak, last_sign_day, wallet FROM profiles WHERE user_id = ?1",
                rusqlite::params![user_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        let level = self.levels.level_of(total_exp as f64);
        let (exp_gained, coin_gained) = roll_rewards(level, luck);
        let streak = match last_sign_day.as_deref() {
            Some(day) if day == previous_day(today).unwrap_or_default().as_str() => prev_streak + 1,
            _ => 1,
        };
        let bonus = streak_bonus(streak);
        let (event_name, event_desc) = draw_event(&self.events, luck);
        tx.execute(
            "INSERT INTO checkins
                (user_id, day, signed_at, luck, exp_gained, coin_gained, streak, streak_bonus, event_name, event_desc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                user_id, today, signed_at, luck, exp_gained, coin_gained, streak, bonus,
                event_name, event_desc
            ],
        )?;
        let new_total_exp = total_exp + exp_gained;
        let new_wallet = wallet + coin_gained + bonus;
        tx.execute(
            "UPDATE profiles SET total_exp = ?2, sign_count = sign_count + 1, streak = ?3,
                last_sign_day = ?4, wallet = ?5, updated_at = ?6
             WHERE user_id = ?1",
            rusqlite::params![user_id, new_total_exp, streak, today, new_wallet, now],
        )?;
        tx.execute(
            "INSERT INTO ledger (user_id, kind, amount, balance_after, source, day, created_at)
             VALUES (?1, 'exp', ?2, ?3, 'signin', ?4, ?5)",
            rusqlite::params![user_id, exp_gained, new_total_exp, today, now],
        )?;
        tx.execute(
            "INSERT INTO ledger (user_id, kind, amount, balance_after, source, day, created_at)
             VALUES (?1, 'coin', ?2, ?3, 'signin', ?4, ?5)",
            rusqlite::params![user_id, coin_gained + bonus, new_wallet, today, now],
        )?;
        tx.execute(
            "UPDATE profiles SET interest_unseen_demand = 0, interest_unseen_fixed = 0 WHERE user_id = ?1",
            rusqlite::params![user_id],
        )?;
        tx.commit()?;
        let snapshot = self.snapshot(user_id, username, today)?;
        Ok((snapshot, false))
    }

    /// 每日结算（北京时间 0 点触发；原身 bank/index.ts 的 0 点任务 + market.ts 日更新）：
    /// 市场先走一步带惯性的随机游走，再按新基准利率给全部账户计息——
    /// 活期按当日利率、定期按开户利率（未设则随行就市），利息全部计入活期余额，
    /// 明细进未读利息计数器（签到/查银行时懒结算展示）。
    pub fn daily_settlement(&self, now: &str) -> Result<usize, rusqlite::Error> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR IGNORE INTO market (id, trend, base_rate, volatility, last_update, history)
             VALUES (1, 'flat', 0.03, 0.05, ?1, '[]')",
            rusqlite::params![now],
        )?;
        let (trend, rate, history): (String, f64, String) = tx.query_row(
            "SELECT trend, base_rate, history FROM market WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let step = market_daily_step(&trend, rate);
        let mut rates: Vec<String> = serde_json::from_str(&history).unwrap_or_default();
        rates.push(format!("{:.4}", step.base_rate));
        if rates.len() > 30 {
            rates.remove(0);
        }
        tx.execute(
            "UPDATE market SET trend = ?2, base_rate = ?3, volatility = ?4, last_update = ?1, history = ?5
             WHERE id = 1",
            rusqlite::params![now, step.trend, step.base_rate, step.volatility,
                serde_json::to_string(&rates).unwrap_or_else(|_| "[]".to_string())],
        )?;
        let accounts: Vec<(String, i64, i64, f64)> = {
            let mut stmt = tx.prepare(
                "SELECT user_id, bank_demand, bank_fixed, bank_fixed_rate
                 FROM profiles WHERE bank_demand > 0 OR bank_fixed > 0",
            )?;
            let mapped = stmt
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };
        let mut settled = 0usize;
        for (user_id, demand, fixed, fixed_rate) in accounts {
            let demand_interest = (demand as f64 * step.base_rate).floor() as i64;
            let fixed_interest = (fixed as f64
                * if fixed_rate > 0.0 { fixed_rate } else { step.base_rate })
                .floor() as i64;
            let total = demand_interest + fixed_interest;
            if total > 0 {
                tx.execute(
                    "UPDATE profiles SET bank_demand = bank_demand + ?2 + ?3,
                        interest_unseen_demand = interest_unseen_demand + ?2,
                        interest_unseen_fixed = interest_unseen_fixed + ?3, updated_at = ?4
                     WHERE user_id = ?1",
                    rusqlite::params![user_id, demand_interest, fixed_interest, now],
                )?;
                settled += 1;
            }
        }
        tx.commit()?;
        Ok(settled)
    }

    /// 启动补偿：市场最后更新日早于今天（服务跨天没开）就补跑一次日结算。
    /// 原身常驻运行从不缺天；补一步而非逐日重放，最贴近"错过即错过"的原语义。
    pub fn catch_up_if_needed(&self, today: &str, now: &str) -> Result<bool, rusqlite::Error> {
        {
            let connection = self.connect()?;
            connection.execute(
                "INSERT OR IGNORE INTO market (id, trend, base_rate, volatility, last_update, history)
                 VALUES (1, 'flat', 0.03, 0.05, ?1, '[]')",
                rusqlite::params![now],
            )?;
            let last_update: String = connection.query_row(
                "SELECT last_update FROM market WHERE id = 1",
                [],
                |row| row.get(0),
            )?;
            let last_day = last_update.get(0..10).unwrap_or_default().to_string();
            if last_day.as_str() >= today {
                return Ok(false);
            }
        }
        self.daily_settlement(now)?;
        Ok(true)
    }
}

/// 快照读取（连接上直接算，事务内外皆可用）。
fn snapshot_on(
    connection: &Connection,
    user_id: &str,
    username: &str,
    today: &str,
) -> Result<serde_json::Value, rusqlite::Error> {
    let profile: Option<(i64, i64, i64, i64, Option<String>)> = connection
        .query_row(
            "SELECT wallet, bank_demand, bank_fixed, total_exp, title FROM profiles WHERE user_id = ?1",
            rusqlite::params![user_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .optional()?;
    let sign: Option<(String, i64, String, String)> = connection
        .query_row(
            "SELECT signed_at, luck, event_name, event_desc FROM checkins WHERE user_id = ?1 AND day = ?2",
            rusqlite::params![user_id, today],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let gained_exp: i64 = connection.query_row(
        "SELECT COALESCE(SUM(amount), 0) FROM ledger WHERE user_id = ?1 AND kind = 'exp' AND day = ?2",
        rusqlite::params![user_id, today],
        |row| row.get(0),
    )?;
    let (wallet, bank_demand, bank_fixed, total_exp, title) = profile
        .unwrap_or((0, 0, 0, 0, None));
    let (signed_in, sign_time, luck, event_name, event_desc) = match sign {
        Some((signed_at, luck, name, desc)) => {
            (true, Some(signed_at), Some(luck), Some(name), Some(desc))
        }
        None => (false, None, None, None, None),
    };
    Ok(json!({
        "name": username,
        "title": title,
        "totalExp": total_exp,
        "gainedExp": gained_exp,
        "walletBalance": wallet,
        "bankBalance": bank_demand + bank_fixed,
        "signedIn": signed_in,
        "signTime": sign_time,
        "eventName": event_name,
        "eventDescription": event_desc,
        "luck": luck,
    }))
}
