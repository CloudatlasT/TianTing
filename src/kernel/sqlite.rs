//! SQLite 基座：统一连接构造与按域登记的迁移运行器。
//!
//! 一域一库、建表权归域自己：每个库内有张 `_migrations(domain, version)`
//! 登记表，各域只追加自己名下的步骤（`step` 幂等，登记版本够了就跳过）。
//! 历史库对接用 `seed_min` 把旧机制的版本号搬进登记表，只许在登记为空时播种。

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

/// 统一连接构造：busy_timeout 5s + foreign_keys ON。
/// 各域不再自抄 `connect()`。
pub fn open(path: &Path) -> Result<Connection, rusqlite::Error> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )?;
    connection.busy_timeout(std::time::Duration::from_millis(5000))?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    Ok(connection)
}

/// 单域迁移链。每一步原子落库：SQL 批 + 版本登记同事务，失败全回滚。
pub struct Migrations<'a> {
    connection: &'a mut Connection,
    domain: &'static str,
}

impl<'a> Migrations<'a> {
    pub fn new(
        connection: &'a mut Connection,
        domain: &'static str,
    ) -> Result<Self, rusqlite::Error> {
        connection.execute(
            "CREATE TABLE IF NOT EXISTS _migrations (
                domain TEXT PRIMARY KEY,
                version INTEGER NOT NULL
            )",
            [],
        )?;
        Ok(Self { connection, domain })
    }

    pub fn current(&self) -> Result<i64, rusqlite::Error> {
        Ok(self
            .connection
            .query_row(
                "SELECT version FROM _migrations WHERE domain = ?1",
                [self.domain],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    /// 历史库对接：把旧机制的版本号播种进登记表（登记已有值时不动）。
    pub fn seed_min(&self, version: i64) -> Result<(), rusqlite::Error> {
        self.connection.execute(
            "INSERT INTO _migrations (domain, version) VALUES (?1, ?2)
             ON CONFLICT(domain) DO NOTHING",
            rusqlite::params![self.domain, version],
        )?;
        Ok(())
    }

    /// 落一步迁移：当前登记版本 ≥ version 即跳过；否则执行 SQL 批并登记，
    /// 同事务原子完成。
    pub fn step(&mut self, version: i64, sql: &str) -> Result<(), rusqlite::Error> {
        if self.current()? >= version {
            return Ok(());
        }
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(sql)?;
        transaction.execute(
            "INSERT INTO _migrations (domain, version) VALUES (?1, ?2)
             ON CONFLICT(domain) DO UPDATE SET version = excluded.version",
            rusqlite::params![self.domain, version],
        )?;
        transaction.commit()?;
        Ok(())
    }
}

/// 库里是否存在某张表（历史库探测用）。
pub fn has_table(connection: &Connection, name: &str) -> Result<bool, rusqlite::Error> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}
