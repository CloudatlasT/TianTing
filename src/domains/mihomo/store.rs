//! mihomo 域存储：订阅台账。独立库 data/mihomo.db，全站共享一份
//! （登录用户共见），迁移走 kernel 登记表制，建表权归本域。

use crate::kernel::sqlite;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct MihomoInitError(pub String);

impl std::fmt::Display for MihomoInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MihomoInitError {}

/// 订阅台账行。payload 是 parse::Payload 的 JSON 文本（节点+分组），
/// 抓取成功才有；userinfo 存订阅响应头的 subscription-userinfo 原文。
#[derive(Debug, Clone)]
pub struct SubscriptionRow {
    pub id: String,
    pub name: String,
    pub url: String,
    pub userinfo: Option<String>,
    pub payload: Option<String>,
    pub node_count: i64,
    pub group_count: i64,
    pub fetched_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

const COLUMNS: &str = "id, name, url, userinfo, payload, node_count, group_count, fetched_at, created_at, updated_at";

fn row_from(row: &rusqlite::Row<'_>) -> rusqlite::Result<SubscriptionRow> {
    Ok(SubscriptionRow {
        id: row.get("id")?,
        name: row.get("name")?,
        url: row.get("url")?,
        userinfo: row.get("userinfo")?,
        payload: row.get("payload")?,
        node_count: row.get("node_count")?,
        group_count: row.get("group_count")?,
        fetched_at: row.get("fetched_at")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

pub struct MihomoStore {
    db_path: PathBuf,
}

impl MihomoStore {
    pub fn new(db_path: &Path) -> Result<Self, MihomoInitError> {
        let store = Self {
            db_path: db_path.to_path_buf(),
        };
        let mut connection = store
            .connect()
            .map_err(|e| MihomoInitError(format!("connect mihomo db: {e}")))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| MihomoInitError(format!("journal_mode: {e}")))?;
        let mut migrations = sqlite::Migrations::new(&mut connection, "mihomo")
            .map_err(|e| MihomoInitError(format!("migrations table: {e}")))?;
        migrations
            .step(
                1,
                "CREATE TABLE IF NOT EXISTS subscriptions (
                     id TEXT PRIMARY KEY,
                     name TEXT NOT NULL,
                     url TEXT NOT NULL UNIQUE,
                     userinfo TEXT,
                     payload TEXT,
                     node_count INTEGER NOT NULL DEFAULT 0,
                     group_count INTEGER NOT NULL DEFAULT 0,
                     fetched_at INTEGER,
                     created_at INTEGER NOT NULL,
                     updated_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS settings (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );",
            )
            .map_err(|e| MihomoInitError(format!("migrate v1: {e}")))?;
        Ok(store)
    }

    pub(crate) fn connect(&self) -> Result<Connection, rusqlite::Error> {
        sqlite::open(&self.db_path)
    }

    pub fn list_subscriptions(&self) -> Result<Vec<SubscriptionRow>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(&format!(
            "SELECT {COLUMNS} FROM subscriptions ORDER BY created_at ASC, id ASC"
        ))?;
        let rows = statement.query_map([], row_from)?;
        rows.collect()
    }

    pub fn get_subscription(&self, id: &str) -> Result<Option<SubscriptionRow>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(&format!("SELECT {COLUMNS} FROM subscriptions WHERE id = ?1"))?;
        statement.query_row(params![id], row_from).optional()
    }

    pub fn find_subscription_by_url(
        &self,
        url: &str,
    ) -> Result<Option<SubscriptionRow>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(&format!("SELECT {COLUMNS} FROM subscriptions WHERE url = ?1"))?;
        statement.query_row(params![url], row_from).optional()
    }

    /// 抓取成功落库：新订阅插入；已存在（同 URL）走刷新语义，
    /// 保留原 id。只在解析成功后调用，payload 永不为空。
    /// 返回落库后的最新行（id 以库内为准）。
    pub fn upsert_subscription(
        &self,
        id: &str,
        name: &str,
        url: &str,
        userinfo: Option<&str>,
        payload: &str,
        node_count: i64,
        group_count: i64,
    ) -> Result<SubscriptionRow, rusqlite::Error> {
        let connection = self.connect()?;
        let now = chrono::Utc::now().timestamp();
        connection.execute(
            "INSERT INTO subscriptions (id, name, url, userinfo, payload, node_count, group_count, fetched_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?8)
             ON CONFLICT(url) DO UPDATE SET
                 name = excluded.name,
                 userinfo = excluded.userinfo,
                 payload = excluded.payload,
                 node_count = excluded.node_count,
                 group_count = excluded.group_count,
                 fetched_at = excluded.fetched_at,
                 updated_at = excluded.updated_at",
            params![id, name, url, userinfo, payload, node_count, group_count, now],
        )?;
        let stored_id: String = connection.query_row(
            "SELECT id FROM subscriptions WHERE url = ?1",
            params![url],
            |row| row.get(0),
        )?;
        let mut statement = connection.prepare(&format!(
            "SELECT {COLUMNS} FROM subscriptions WHERE id = ?1"
        ))?;
        statement.query_row(params![stored_id], row_from)
    }

    /// 重命名订阅；id 不存在返回 None。
    pub fn rename_subscription(
        &self,
        id: &str,
        name: &str,
    ) -> Result<Option<SubscriptionRow>, rusqlite::Error> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction()?;
        let updated = transaction.execute(
            "UPDATE subscriptions SET name = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, name, chrono::Utc::now().timestamp()],
        )?;
        let row = if updated > 0 {
            let mut statement = transaction.prepare(&format!(
                "SELECT {COLUMNS} FROM subscriptions WHERE id = ?1"
            ))?;
            statement.query_row(params![id], row_from).optional()?
        } else {
            None
        };
        transaction.commit()?;
        Ok(row)
    }

    /// 删除订阅；若删的是激活订阅则自动回落到剩下最新的，
    /// 空了清空激活。返回 (是否删除, 回落后的激活 id)。
    pub fn delete_and_repoint_active(
        &self,
        id: &str,
    ) -> Result<(bool, Option<String>), rusqlite::Error> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction()?;
        let deleted = transaction.execute("DELETE FROM subscriptions WHERE id = ?1", params![id])?;
        let stored_active: Option<String> = transaction
            .query_row(
                "SELECT value FROM settings WHERE key = 'active_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        let active = stored_active.filter(|value| !value.is_empty());
        let was_active = active.as_deref() == Some(id);
        let mut repointed = active;
        if deleted > 0 && was_active {
            let fallback: Option<String> = transaction
                .query_row(
                    "SELECT id FROM subscriptions ORDER BY created_at DESC, id DESC LIMIT 1",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            match fallback.as_deref() {
                Some(fallback) => {
                    transaction.execute(
                        "INSERT INTO settings (key, value) VALUES ('active_id', ?1)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                        params![fallback],
                    )?;
                }
                None => {
                    transaction.execute("DELETE FROM settings WHERE key = 'active_id'", [])?;
                }
            }
            repointed = fallback;
        }
        transaction.commit()?;
        Ok((deleted > 0, repointed))
    }

    pub fn active_id(&self) -> Result<Option<String>, rusqlite::Error> {
        let connection = self.connect()?;
        let value: Option<String> = connection
            .query_row(
                "SELECT value FROM settings WHERE key = 'active_id'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value.filter(|value| !value.is_empty()))
    }

    pub fn set_active(&self, id: Option<&str>) -> Result<(), rusqlite::Error> {
        let connection = self.connect()?;
        match id {
            Some(id) => connection.execute(
                "INSERT INTO settings (key, value) VALUES ('active_id', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![id],
            )?,
            None => connection.execute("DELETE FROM settings WHERE key = 'active_id'", [])?,
        };
        Ok(())
    }
}
