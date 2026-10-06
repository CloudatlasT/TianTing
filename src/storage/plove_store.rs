//! plove 独立存储域：栏目（section）与内容管理。
//! 与身份域 identity.db 完全物理隔离，采用独立的 SQLite 文件（data/plove.db），
//! 支持 WAL 模式与独立迁移，未来可平滑替换为自定义文件格式。
//! 一个栏目 = documents 表一行（标题/副标题/正文/排序位）。

use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 栏目 id 序号：同毫秒连建（连点添加）也不许撞主键——时间戳加序号双保险
static SECTION_SEQ: AtomicU64 = AtomicU64::new(0);

pub const ADMIN_USERNAME: &str = "苏迁安";

pub const INTRO_SECTION_ID: &str = "intro";
pub const DEFAULT_SECTION_TITLE: &str = "『绘妄』酒馆";
pub const DEFAULT_SECTION_SUBTITLE: &str = "前言";
/// 首个栏目的缺省正文：仅在库全新建立时落库一次
pub const DEFAULT_SECTION_CONTENT: &str = "# 欢迎来到『绘妄』酒馆\n\n中枢台已建立。支持 **粗体**、*斜体*、~~删除线~~，以及 ||剧透黑块（点击可揭秘）||。\n\n管理终端支持随敲即存。";

#[derive(Debug)]
pub struct PloveInitError(pub String);

impl std::fmt::Display for PloveInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PloveInitError {}

#[derive(Debug, Clone)]
pub struct PloveSection {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub content: String,
}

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

        Self::migrate(&connection)?;
        Self::seed(&connection)?;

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

    /// 栏目化迁移：只增列，靠 PRAGMA 探测保证幂等；旧库的 intro 行
    /// 补一次缺省标题/副标题（只认 title 为空的行，管理员改名后不再碰）
    fn migrate(connection: &Connection) -> Result<(), PloveInitError> {
        let existing: Vec<String> = {
            let mut statement = connection
                .prepare("PRAGMA table_info(documents)")
                .map_err(|e| PloveInitError(format!("inspect plove schema: {e}")))?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| PloveInitError(format!("inspect plove schema: {e}")))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| PloveInitError(format!("inspect plove schema: {e}")))?
        };
        for (name, ddl) in [
            (
                "title",
                "ALTER TABLE documents ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            ),
            (
                "subtitle",
                "ALTER TABLE documents ADD COLUMN subtitle TEXT NOT NULL DEFAULT ''",
            ),
            (
                "position",
                "ALTER TABLE documents ADD COLUMN position INTEGER NOT NULL DEFAULT 0",
            ),
            (
                "archived",
                "ALTER TABLE documents ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
            ),
        ] {
            if !existing.iter().any(|column| column == name) {
                connection
                    .execute_batch(ddl)
                    .map_err(|e| PloveInitError(format!("migrate plove schema ({name}): {e}")))?;
            }
        }
        connection
            .execute(
                "UPDATE documents SET title = ?2, subtitle = ?3 WHERE id = ?1 AND title = ''",
                rusqlite::params![
                    INTRO_SECTION_ID,
                    DEFAULT_SECTION_TITLE,
                    DEFAULT_SECTION_SUBTITLE
                ],
            )
            .map_err(|e| PloveInitError(format!("backfill intro section: {e}")))?;
        Ok(())
    }

    /// 全新库播下第一颗栏目种子，保证读取端永远有内容可呈现
    fn seed(connection: &Connection) -> Result<(), PloveInitError> {
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))
            .map_err(|e| PloveInitError(format!("count plove sections: {e}")))?;
        if count == 0 {
            connection
                .execute(
                    "INSERT INTO documents (id, content, updated_at, title, subtitle, position)
                     VALUES (?1, ?2, ?3, ?4, ?5, 0)",
                    rusqlite::params![
                        INTRO_SECTION_ID,
                        DEFAULT_SECTION_CONTENT,
                        chrono::Utc::now().timestamp_millis(),
                        DEFAULT_SECTION_TITLE,
                        DEFAULT_SECTION_SUBTITLE
                    ],
                )
                .map_err(|e| PloveInitError(format!("seed intro section: {e}")))?;
        }
        Ok(())
    }

    pub fn list_sections(&self) -> Result<Vec<PloveSection>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection
            .prepare(
                "SELECT id, title, subtitle, content FROM documents
                 WHERE archived = 0 ORDER BY position ASC, rowid ASC",
            )?;
        let rows = statement.query_map([], |row| {
            Ok(PloveSection {
                id: row.get(0)?,
                title: row.get(1)?,
                subtitle: row.get(2)?,
                content: row.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// 新建栏目：缺省排到队尾；给 position 则插到该位（占位及之后整体后移）。
    /// id 用毫秒时间戳生成（管理端单人低频，撞不上）
    pub fn create_section(
        &self,
        title: &str,
        subtitle: &str,
        content: &str,
        position: Option<usize>,
    ) -> Result<String, rusqlite::Error> {
        let connection = self.connect()?;
        let count: i64 = connection.query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))?;
        let position: i64 = match position {
            Some(p) => (p as i64).clamp(0, count), // count = 追加到队尾
            None => count,
        };
        connection.execute(
            "UPDATE documents SET position = position + 1 WHERE position >= ?1",
            rusqlite::params![position],
        )?;
        let id = format!(
            "s-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            SECTION_SEQ.fetch_add(1, Ordering::Relaxed),
        );
        connection.execute(
            "INSERT INTO documents (id, content, updated_at, title, subtitle, position)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                id,
                content,
                chrono::Utc::now().timestamp_millis(),
                title,
                subtitle,
                position
            ],
        )?;
        Ok(id)
    }

    /// 重排栏目：按给定 id 顺序落 position（0..n）；库里没有的 id 忽略
    pub fn reorder_sections(&self, ids: &[String]) -> Result<(), rusqlite::Error> {
        let connection = self.connect()?;
        for (index, id) in ids.iter().enumerate() {
            connection.execute(
                "UPDATE documents SET position = ?2 WHERE id = ?1",
                rusqlite::params![id, index as i64],
            )?;
        }
        Ok(())
    }

    /// 更新栏目；返回 false 表示 id 不存在（调用方可降级为新建）
    pub fn update_section(
        &self,
        id: &str,
        title: &str,
        subtitle: &str,
        content: &str,
    ) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE documents SET content = ?2, updated_at = ?3, title = ?4, subtitle = ?5 WHERE id = ?1",
            rusqlite::params![
                id,
                content,
                chrono::Utc::now().timestamp_millis(),
                title,
                subtitle
            ],
        )?;
        Ok(affected > 0)
    }

    /// 归档栏目（并非真删：数据留底，解档即可找回，uuid 行各归各、
    /// 同名栏互不覆盖）；返回 false 表示 id 不存在或已在档
    pub fn archive_section(&self, id: &str) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE documents SET archived = 1 WHERE id = ?1 AND archived = 0",
            rusqlite::params![id],
        )?;
        Ok(affected > 0)
    }

    /// 解档归档栏目并放回指定位（占位及之后整体后移）；返回是否解档成功。
    /// 位次以未归档列为准：行本身已在列内计数，最多贴到队尾
    pub fn restore_section(&self, id: &str, position: usize) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE documents SET archived = 0 WHERE id = ?1 AND archived = 1",
            rusqlite::params![id],
        )?;
        if affected == 0 {
            return Ok(false);
        }
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM documents WHERE archived = 0",
            [],
            |row| row.get(0),
        )?;
        let position = (position as i64).clamp(0, (count - 1).max(0));
        connection.execute(
            "UPDATE documents SET position = position + 1 WHERE archived = 0 AND position >= ?1",
            rusqlite::params![position],
        )?;
        connection.execute(
            "UPDATE documents SET position = ?2 WHERE id = ?1",
            rusqlite::params![id, position],
        )?;
        Ok(true)
    }
}
