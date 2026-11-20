//! docs 域存储：栏目（section）。独立库 data/docs.db（图片切面的表也在
//! 这个库里，见 images.rs）；迁移走 kernel 登记表制，建表权归本域。

use crate::kernel::sqlite;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 栏目/图片 id 共用序号：同毫秒连建（连点添加）也不许撞主键——
/// 时间戳加序号双保险
static SECTION_SEQ: AtomicU64 = AtomicU64::new(0);

pub const INTRO_SECTION_ID: &str = "intro";
/// 默认书架 id：兜底容器（新栏目/归档架的落书处），不许归档，名字可改
pub const DEFAULT_SHELF_ID: &str = "default";
pub const DEFAULT_SECTION_TITLE: &str = "『绘妄』酒馆";
pub const DEFAULT_SECTION_SUBTITLE: &str = "前言";
/// 首个栏目的缺省正文：仅在库全新建立时落库一次
pub const DEFAULT_SECTION_CONTENT: &str = "# 欢迎来到『绘妄』酒馆\n\n中枢台已建立。支持 **粗体**、*斜体*、~~删除线~~，以及 ||剧透黑块（点击可揭秘）||。\n\n管理终端支持随敲即存。";

#[derive(Debug)]
pub struct DocsInitError(pub String);

impl std::fmt::Display for DocsInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DocsInitError {}

#[derive(Debug, Clone)]
pub struct DocsSection {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub content: String,
}

pub struct DocsStore {
    db_path: PathBuf,
}

impl DocsStore {
    pub fn new(db_path: &Path) -> Result<Self, DocsInitError> {
        let store = Self {
            db_path: db_path.to_path_buf(),
        };
        let mut connection = store
            .connect()
            .map_err(|e| DocsInitError(format!("connect docs db: {e}")))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| DocsInitError(format!("journal_mode: {e}")))?;
        // v2 的列探测要看到 v1 落完的表形，而 Migrations 独占连接——
        // 分段作用域借用，v1、v2 各自构建迁移器（登记表建表幂等，无害）
        {
            let v1 = Self::v1_sql(&connection);
            let mut migrations = sqlite::Migrations::new(&mut connection, "docs")
                .map_err(|e| DocsInitError(format!("migrations table: {e}")))?;
            migrations
                .step(1, &v1)
                .map_err(|e| DocsInitError(format!("migrate v1: {e}")))?;
        }
        {
            let v2 = Self::v2_sql(&connection);
            let mut migrations = sqlite::Migrations::new(&mut connection, "docs")
                .map_err(|e| DocsInitError(format!("migrations table: {e}")))?;
            migrations
                .step(2, &v2)
                .map_err(|e| DocsInitError(format!("migrate v2: {e}")))?;
        }
        Self::seed(&connection)?;
        Self::backfill_intro(&connection)?;
        Ok(store)
    }

    pub(crate) fn connect(&self) -> Result<Connection, rusqlite::Error> {
        sqlite::open(&self.db_path)
    }

    /// 栏目/图片 id 共用序号（images.rs 也从这里取号）。
    pub(crate) fn next_sequence(&self) -> u64 {
        SECTION_SEQ.fetch_add(1, Ordering::Relaxed)
    }

    /// v1：现代形状建表 + 历史库补列（CREATE IF NOT EXISTS 不覆盖旧形状，
    /// 探测缺列就 ALTER——老库三态全兼容）。动态拼装所以进函数。
    fn v1_sql(connection: &Connection) -> String {
        let mut sql = String::from(
            "CREATE TABLE IF NOT EXISTS documents (
                 id TEXT PRIMARY KEY,
                 content TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS images (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 width INTEGER NOT NULL,
                 height INTEGER NOT NULL,
                 bytes INTEGER NOT NULL,
                 mime TEXT NOT NULL,
                 source TEXT NOT NULL DEFAULT 'picgo',
                 direct_url TEXT NOT NULL DEFAULT '',
                 status TEXT NOT NULL DEFAULT 'uploading',
                 sha256 TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        );
        let existing: Vec<String> = match connection
            .prepare("PRAGMA table_info(documents)")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(1))
                    .map(|rows| rows.collect::<Result<Vec<_>, _>>())
            }) {
            Ok(rows) => rows.unwrap_or_default(),
            Err(_) => Vec::new(),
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
                sql.push_str(ddl);
                sql.push(';');
            }
        }
        sql
    }

    /// v2：书馆主页的书架层——shelves 表（书架=栏目分组标签，数据不随架存亡）
    /// + 栏目挂架列。shelf_id 探测补列沿用 v1 的老库兼容路数；默认架种子幂等
    /// （INSERT OR IGNORE：管理员改名后不再碰，id 'default' 是兜底容器）。
    fn v2_sql(connection: &Connection) -> String {
        let mut sql = String::from(
            "CREATE TABLE IF NOT EXISTS shelves (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 photo TEXT NOT NULL DEFAULT '',
                 position INTEGER NOT NULL DEFAULT 0,
                 archived INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        );
        let existing: Vec<String> = match connection
            .prepare("PRAGMA table_info(documents)")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(1))
                    .map(|rows| rows.collect::<Result<Vec<_>, _>>())
            }) {
            Ok(rows) => rows.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        if !existing.iter().any(|column| column == "shelf_id") {
            sql.push_str(
                "ALTER TABLE documents ADD COLUMN shelf_id TEXT NOT NULL DEFAULT 'default';",
            );
        }
        sql.push_str(
            "INSERT OR IGNORE INTO shelves (id, name, photo, position, archived, created_at, updated_at)
             VALUES ('default', '未归类', '', 0, 0,
                     CAST(strftime('%s','now') AS INTEGER) * 1000,
                     CAST(strftime('%s','now') AS INTEGER) * 1000);",
        );
        sql
    }

    /// 全新库播下第一颗栏目种子，保证读取端永远有内容可呈现
    fn seed(connection: &Connection) -> Result<(), DocsInitError> {
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))
            .map_err(|e| DocsInitError(format!("count docs sections: {e}")))?;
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
                .map_err(|e| DocsInitError(format!("seed intro section: {e}")))?;
        }
        Ok(())
    }

    /// 老库的 intro 行补一次缺省标题/副标题（只认 title 为空的行，
    /// 管理员改名后不再碰）。幂等数据修补，不属迁移。
    fn backfill_intro(connection: &Connection) -> Result<(), DocsInitError> {
        connection
            .execute(
                "UPDATE documents SET title = ?2, subtitle = ?3 WHERE id = ?1 AND title = ''",
                rusqlite::params![
                    INTRO_SECTION_ID,
                    DEFAULT_SECTION_TITLE,
                    DEFAULT_SECTION_SUBTITLE
                ],
            )
            .map_err(|e| DocsInitError(format!("backfill intro section: {e}")))?;
        Ok(())
    }

    pub fn list_sections(&self) -> Result<Vec<DocsSection>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT id, title, subtitle, content FROM documents
                 WHERE archived = 0 ORDER BY position ASC, rowid ASC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(DocsSection {
                id: row.get(0)?,
                title: row.get(1)?,
                subtitle: row.get(2)?,
                content: row.get(3)?,
            })
        })?;
        rows.collect()
    }

    /// 某一书架的未归档栏目（书馆翻架读法：书脊墙/卡列层按架取书）
    pub fn list_sections_in_shelf(
        &self,
        shelf_id: &str,
    ) -> Result<Vec<DocsSection>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(
            "SELECT id, title, subtitle, content FROM documents
                 WHERE archived = 0 AND shelf_id = ?1 ORDER BY position ASC, rowid ASC",
        )?;
        let rows = statement.query_map(rusqlite::params![shelf_id], |row| {
            Ok(DocsSection {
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
        let count: i64 =
            connection.query_row("SELECT COUNT(*) FROM documents", [], |row| row.get(0))?;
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
