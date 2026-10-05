//! plove 独立存储域：文档与内容管理。
//! 与身份域 identity.db 完全物理隔离，采用独立的 SQLite 文件（data/plove.db），
//! 支持 WAL 模式与独立迁移，未来可平滑替换为自定义文件格式。

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};

pub const ADMIN_USERNAME: &str = "苏迁安";

#[derive(Debug)]
pub struct PloveInitError(pub String);

impl std::fmt::Display for PloveInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PloveInitError {}

pub struct PloveStore {
    db_path: PathBuf,
}

impl PloveStore {
    pub fn new(db_path: &Path) -> Result<Self, PloveInitError> {
        let store = Self {
            db_path: db_path.to_path_buf(),
        };
        let connection = store
            .connect()
            .map_err(|e| PloveInitError(format!("connect plove db: {e}")))?;

        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA busy_timeout = 5000;
                 CREATE TABLE IF NOT EXISTS documents (
                     id TEXT PRIMARY KEY,
                     content TEXT NOT NULL,
                     updated_at INTEGER NOT NULL
                 );",
            )
            .map_err(|e| PloveInitError(format!("init plove schema: {e}")))?;

        Ok(store)
    }

    fn connect(&self) -> Result<Connection, rusqlite::Error> {
        let connection = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        connection.busy_timeout(std::time::Duration::from_millis(5000))?;
        Ok(connection)
    }

    pub fn get_document(&self, id: &str) -> Result<Option<String>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement =
            connection.prepare("SELECT content FROM documents WHERE id = ?1")?;
        let mut rows = statement.query([id])?;
        if let Some(row) = rows.next()? {
            let content: String = row.get(0)?;
            Ok(Some(content))
        } else {
            Ok(None)
        }
    }

    pub fn save_document(&self, id: &str, content: &str) -> Result<(), rusqlite::Error> {
        let connection = self.connect()?;
        let now = chrono::Utc::now().timestamp_millis();
        connection.execute(
            "INSERT INTO documents (id, content, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET content = excluded.content, updated_at = excluded.updated_at",
            rusqlite::params![id, content, now],
        )?;
        Ok(())
    }
}
