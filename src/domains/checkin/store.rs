//! 签到域存储：档案（钱包/银行/经验/连签）、签到流水、账本、市场。
//! 一域一库（data/checkin.db）：建表权在本域，v1 迁移自带历史库搬迁——
//! 签到四表曾由身份域 v4 代建在 avum.sqlite3，首次启动整体搬来本库并留快照。

use crate::domains::checkin::rules::{
    draw_event, market_daily_step, previous_day, roll_rewards, streak_bonus, LevelTable,
};
use crate::kernel::sqlite;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct CheckinInitError(pub String);

impl std::fmt::Display for CheckinInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CheckinInitError {}

pub struct CheckinStore {
    db_path: PathBuf,
    events: Vec<(String, String, String)>,
    levels: LevelTable,
}

impl CheckinStore {
    /// 事件库与等级表直接读前端随包资产（public/card/card-data/*.json），
    /// 单一数据源，不复制配置。
    pub fn new(db_path: &Path, public_dir: &Path) -> Result<Self, CheckinInitError> {
        let events_raw = std::fs::read_to_string(public_dir.join("card/card-data/events.json"))
            .map_err(|e| CheckinInitError(format!("read events.json: {e}")))?;
        let events_value: serde_json::Value = serde_json::from_str(&events_raw)
            .map_err(|e| CheckinInitError(format!("parse events.json: {e}")))?;
        let events: Vec<(String, String, String)> = events_value
            .as_array()
            .ok_or_else(|| CheckinInitError("events.json 应为数组".to_string()))?
            .iter()
            .filter_map(|item| {
                Some((
                    item.get("name")?.as_str()?.to_string(),
                    item.get("good")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    item.get("bad")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                ))
            })
            .collect();
        if events.is_empty() {
            return Err(CheckinInitError("events.json 无有效事件".to_string()));
        }
        let settings_raw = std::fs::read_to_string(public_dir.join("card/card-data/settings.json"))
            .map_err(|e| CheckinInitError(format!("read settings.json: {e}")))?;
        let settings: serde_json::Value = serde_json::from_str(&settings_raw)
            .map_err(|e| CheckinInitError(format!("parse settings.json: {e}")))?;
        let levels = LevelTable::from_json(&settings)
            .ok_or_else(|| CheckinInitError("settings.json 缺 defaultLevelInfo".to_string()))?;
        let store = Self {
            db_path: db_path.to_path_buf(),
            events,
            levels,
        };
        store.run_migrations()?;
        Ok(store)
    }

    fn connect(&self) -> Result<Connection, rusqlite::Error> {
        sqlite::open(&self.db_path)
    }

    /// v1 建四表（无外键——跨库引不了 users，孤儿行无害且用户从不删除）。
    /// 首启搬迁见 migrate_from_legacy。
    fn run_migrations(&self) -> Result<(), CheckinInitError> {
        let mut connection = self
            .connect()
            .map_err(|e| CheckinInitError(format!("connect checkin db: {e}")))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| CheckinInitError(format!("journal_mode: {e}")))?;
        let mut migrations = sqlite::Migrations::new(&mut connection, "checkin")
            .map_err(|e| CheckinInitError(format!("migrations table: {e}")))?;
        migrations
            .step(
                1,
                "CREATE TABLE IF NOT EXISTS profiles (
                    user_id TEXT PRIMARY KEY,
                    wallet INTEGER NOT NULL DEFAULT 0,
                    bank_demand INTEGER NOT NULL DEFAULT 0,
                    bank_fixed INTEGER NOT NULL DEFAULT 0,
                    bank_fixed_rate REAL NOT NULL DEFAULT 0,
                    interest_unseen_demand INTEGER NOT NULL DEFAULT 0,
                    interest_unseen_fixed INTEGER NOT NULL DEFAULT 0,
                    total_exp INTEGER NOT NULL DEFAULT 0,
                    sign_count INTEGER NOT NULL DEFAULT 0,
                    streak INTEGER NOT NULL DEFAULT 0,
                    last_sign_day TEXT,
                    title TEXT,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS checkins (
                    user_id TEXT NOT NULL,
                    day TEXT NOT NULL,
                    signed_at TEXT NOT NULL,
                    luck INTEGER NOT NULL,
                    exp_gained INTEGER NOT NULL,
                    coin_gained INTEGER NOT NULL,
                    streak INTEGER NOT NULL,
                    streak_bonus INTEGER NOT NULL DEFAULT 0,
                    event_name TEXT NOT NULL,
                    event_desc TEXT NOT NULL,
                    PRIMARY KEY (user_id, day)
                );
                CREATE TABLE IF NOT EXISTS ledger (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    user_id TEXT NOT NULL,
                    kind TEXT NOT NULL CHECK (kind IN ('exp', 'coin')),
                    amount INTEGER NOT NULL,
                    balance_after INTEGER NOT NULL,
                    source TEXT NOT NULL,
                    day TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS ledger_user_day ON ledger(user_id, kind, day);
                CREATE TABLE IF NOT EXISTS market (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    trend TEXT NOT NULL DEFAULT 'flat',
                    base_rate REAL NOT NULL DEFAULT 0.03,
                    volatility REAL NOT NULL DEFAULT 0.05,
                    last_update TEXT NOT NULL,
                    history TEXT NOT NULL DEFAULT '[]'
                );",
            )
            .map_err(|e| CheckinInitError(format!("migrate v1: {e}")))?;
        // v2：搬迁完成标记与日结幂等键。last_settled_day 独立于 last_update，
        // 避免心跳/市场更新掩盖“今天是否已经结过息”。
        migrations
            .step(
                2,
                "CREATE TABLE IF NOT EXISTS checkin_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                 );
                 ALTER TABLE market ADD COLUMN last_settled_day TEXT;
                 UPDATE market SET last_settled_day = substr(last_update, 1, 10)
                 WHERE last_settled_day IS NULL;",
            )
            .map_err(|e| CheckinInitError(format!("migrate v2: {e}")))?;
        self.migrate_from_legacy(&mut connection)?;
        Ok(())
    }

    /// 历史搬迁：只有 `checkin_meta.legacy_copy_done` 才能证明搬迁完成。
    /// 复制与标记在同一事务里提交；失败不写标记，下次启动重试。
    /// 老库备份用唯一时间戳文件名，已有备份不会再让 VACUUM INTO 失败。
    fn migrate_from_legacy(&self, connection: &mut Connection) -> Result<(), CheckinInitError> {
        if self.meta_value(connection, "legacy_copy_done")?.as_deref() == Some("1") {
            return Ok(());
        }
        let parent = self.db_path.parent().unwrap_or_else(|| Path::new("."));
        let legacy_path = parent.join("avum.sqlite3");
        if !legacy_path.is_file() {
            self.mark_legacy_copy_done(connection)?;
            return Ok(()); // 全新部署：没有老库
        }
        let probe =
            Connection::open_with_flags(&legacy_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|e| CheckinInitError(format!("probe legacy db: {e}")))?;
        if !sqlite::has_table(&probe, "profiles")
            .map_err(|e| CheckinInitError(format!("probe legacy tables: {e}")))?
        {
            self.mark_legacy_copy_done(connection)?;
            return Ok(()); // 老库没有签到表
        }

        let tables = ["profiles", "checkins", "ledger", "market"];
        let legacy_counts = table_counts(&probe, &tables)?;
        let existing_counts = table_counts(connection, &tables)?;
        if existing_counts.iter().any(|count| *count > 0) {
            // 旧版本可能已经复制过。行数不少于老库才允许标记完成；
            // 少于老库说明状态不自洽，拒绝继续（身份域 v5 也就不会清理老表）。
            if existing_counts
                .iter()
                .zip(legacy_counts.iter())
                .all(|(existing, legacy)| existing >= legacy)
            {
                self.mark_legacy_copy_done(connection)?;
                return Ok(());
            }
            return Err(CheckinInitError(format!(
                "签到库已有数据但少于老库，拒绝自动清理：new={existing_counts:?} legacy={legacy_counts:?}"
            )));
        }

        let backup_path = parent.join(format!(
            "avum.sqlite3.bak-pre-split-{}",
            chrono::Utc::now().format("%Y%m%d-%H%M%S-%3f")
        ));
        let legacy_uri = legacy_path.to_string_lossy().replace('\\', "/");
        let sql_quote = |value: &str| format!("'{}'", value.replace('\'', "''"));
        // ATTACH/VACUUM 不能在事务内：快照与搬运严格分步（ATTACH → 快照 →
        // 事务搬运 → DETACH）。事务只写本库，失败回滚不留半截，老库只读不动。
        connection
            .execute_batch(&format!(
                "ATTACH DATABASE {} AS legacy;",
                sql_quote(&legacy_uri)
            ))
            .map_err(|e| CheckinInitError(format!("attach legacy: {e}")))?;
        let copy_result = (|| -> Result<(), CheckinInitError> {
            connection
                .execute_batch(&format!(
                    "VACUUM legacy INTO {};",
                    sql_quote(&backup_path.to_string_lossy())
                ))
                .map_err(|e| CheckinInitError(format!("backup legacy: {e}")))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| CheckinInitError(format!("begin legacy copy: {e}")))?;
            transaction
                .execute_batch(
                    "INSERT OR IGNORE INTO profiles SELECT * FROM legacy.profiles;
                     INSERT OR IGNORE INTO checkins SELECT * FROM legacy.checkins;
                     INSERT INTO ledger (user_id, kind, amount, balance_after, source, day, created_at)
                         SELECT user_id, kind, amount, balance_after, source, day, created_at FROM legacy.ledger;
                     INSERT OR IGNORE INTO market (id, trend, base_rate, volatility, last_update, history)
                         SELECT id, trend, base_rate, volatility, last_update, history FROM legacy.market;
                     UPDATE market SET last_settled_day = substr(last_update, 1, 10)
                         WHERE last_settled_day IS NULL;",
                )
                .map_err(|e| CheckinInitError(format!("copy legacy rows: {e}")))?;
            let copied_counts = table_counts(&transaction, &tables)?;
            if copied_counts != legacy_counts {
                return Err(CheckinInitError(format!(
                    "legacy copy count mismatch: new={copied_counts:?} legacy={legacy_counts:?}"
                )));
            }
            transaction
                .execute(
                    "INSERT INTO checkin_meta (key, value) VALUES ('legacy_copy_done', '1')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [],
                )
                .map_err(|e| CheckinInitError(format!("mark legacy copy: {e}")))?;
            transaction
                .commit()
                .map_err(|e| CheckinInitError(format!("commit legacy copy: {e}")))?;
            Ok(())
        })();
        let _ = connection.execute_batch("DETACH DATABASE legacy;");
        copy_result?;
        tracing::info!(
            legacy = %legacy_path.display(),
            backup = %backup_path.display(),
            "签到域：历史四表已从老库迁入 checkin.db"
        );
        Ok(())
    }

    fn meta_value(
        &self,
        connection: &Connection,
        key: &str,
    ) -> Result<Option<String>, CheckinInitError> {
        connection
            .query_row(
                "SELECT value FROM checkin_meta WHERE key = ?1",
                rusqlite::params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| CheckinInitError(format!("read checkin meta {key}: {e}")))
    }

    fn mark_legacy_copy_done(&self, connection: &Connection) -> Result<(), CheckinInitError> {
        connection
            .execute(
                "INSERT INTO checkin_meta (key, value) VALUES ('legacy_copy_done', '1')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [],
            )
            .map_err(|e| CheckinInitError(format!("mark legacy copy done: {e}")))?;
        Ok(())
    }

    /// 卡片快照：档案 + 今日签到 + 今日经验增量，字段名与前端 CardSnapshot 对齐。
    pub fn snapshot(
        &self,
        user_id: &str,
        username: &str,
        today: &str,
    ) -> Result<serde_json::Value, rusqlite::Error> {
        let mut connection = self.connect()?;
        let tx = connection.transaction()?;
        let snapshot = snapshot_on(&tx, user_id, username, today)?;
        tx.commit()?;
        Ok(snapshot)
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
            tx.commit()?;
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
        // 快照在同一个写事务里生成，提交后不再另开连接重读——
        // 否则并发结算/签到会让返回值自相矛盾。
        let snapshot = snapshot_on(&tx, user_id, username, today)?;
        tx.commit()?;
        Ok((snapshot, false))
    }

    /// 每日结算（北京时间 0 点触发；原身 bank/index.ts 的 0 点任务 + market.ts 日更新）：
    /// 市场先走一步带惯性的随机游走，再按新基准利率给全部账户计息——
    /// 活期按当日利率、定期按开户利率（未设则随行就市），利息全部计入活期余额，
    /// 明细进未读利息计数器（签到/查银行时懒结算展示）。
    pub fn daily_settlement(&self, now: &str) -> Result<usize, rusqlite::Error> {
        let mut connection = self.connect()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let today = now.get(0..10).unwrap_or("");
        // 同日幂等：日期检查必须在写事务内。多实例同时启动/跨零点时，
        // 后拿到写锁的实例会看到 today 已写入并直接跳过。
        let last_settled: Option<String> = tx
            .query_row(
                "SELECT last_settled_day FROM market WHERE id = 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        if last_settled.as_deref().is_some_and(|day| day >= today) {
            return Ok(0);
        }
        tx.execute(
            "INSERT OR IGNORE INTO market (id, trend, base_rate, volatility, last_update, history, last_settled_day)
             VALUES (1, 'flat', 0.03, 0.05, ?1, '[]', NULL)",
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
            "UPDATE market SET trend = ?2, base_rate = ?3, volatility = ?4, last_update = ?1,
                history = ?5, last_settled_day = ?6
             WHERE id = 1",
            rusqlite::params![
                now,
                step.trend,
                step.base_rate,
                step.volatility,
                serde_json::to_string(&rates).unwrap_or_else(|_| "[]".to_string()),
                today
            ],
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
                * if fixed_rate > 0.0 {
                    fixed_rate
                } else {
                    step.base_rate
                })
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

    /// 启动补偿：最后结算日早于今天（服务跨天没开）就补跑一次日结算。
    /// 预检只是省一次写锁；真正的同日幂等由 daily_settlement 在事务内保证。
    pub fn catch_up_if_needed(&self, today: &str, now: &str) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        connection.execute(
            "INSERT OR IGNORE INTO market (id, trend, base_rate, volatility, last_update, history, last_settled_day)
             VALUES (1, 'flat', 0.03, 0.05, ?1, '[]', NULL)",
            rusqlite::params![now],
        )?;
        let last_settled: Option<String> = connection
            .query_row(
                "SELECT last_settled_day FROM market WHERE id = 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        if last_settled.as_deref().is_some_and(|day| day >= today) {
            return Ok(false);
        }
        self.daily_settlement(now)?;
        Ok(true)
    }
}

/// 四表行数快照：搬迁前后必须完全一致才允许标记完成。
fn table_counts(connection: &Connection, tables: &[&str]) -> Result<Vec<i64>, CheckinInitError> {
    let mut counts = Vec::with_capacity(tables.len());
    for table in tables {
        let count: i64 = connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .map_err(|e| CheckinInitError(format!("count {table}: {e}")))?;
        counts.push(count);
    }
    Ok(counts)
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
    let (wallet, bank_demand, bank_fixed, total_exp, title) = profile.unwrap_or((0, 0, 0, 0, None));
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
        "businessDay": today,
    }))
}
