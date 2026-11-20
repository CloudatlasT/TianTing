//! docs 域·书架切面：书馆主页的"书架"层。书架只是栏目的分组标签——
//! 正文数据不随架存亡：归档架时架内未归档书级联移回默认架，栏目行一动不动。
//! 与栏目/图片共用同一库同一取号器（见 store.rs）。

use super::store::{DocsStore, DEFAULT_SHELF_ID};
use rusqlite::OptionalExtension;

/// 书架记录（展示面：标志牌文字 + 侧板相片）
#[derive(Debug, Clone)]
pub struct ShelfRecord {
    pub id: String,
    pub name: String,
    pub photo: String,
}

/// 架上一本书（栏目在书馆里的轻投影：不背正文，正文仍走 content 端点）
#[derive(Debug, Clone)]
pub struct LibraryBook {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub updated_at: i64,
}

/// 书馆聚合视图：一个书架连着架上的书
#[derive(Debug, Clone)]
pub struct ShelfWithBooks {
    pub shelf: ShelfRecord,
    pub books: Vec<LibraryBook>,
}

impl DocsStore {
    /// 书馆全量聚合：未归档书架按位次排，各架带未归档书按栏目位次排。
    /// 孤儿书（shelf_id 指向已归档/不存在的架）兜底挂进默认架——
    /// default 是保底容器，读取端永远有处安放，数据不丢。
    pub fn list_library(&self) -> Result<Vec<ShelfWithBooks>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut shelf_statement = connection.prepare(
            "SELECT id, name, photo FROM shelves
                 WHERE archived = 0 ORDER BY position ASC, rowid ASC",
        )?;
        let shelves: Vec<ShelfRecord> = shelf_statement
            .query_map([], |row| {
                Ok(ShelfRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    photo: row.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut book_statement = connection.prepare(
            "SELECT id, title, subtitle, updated_at FROM documents
                 WHERE archived = 0
                   AND (shelf_id = ?1
                        OR (?1 = 'default'
                            AND shelf_id NOT IN (SELECT id FROM shelves WHERE archived = 0)))
                 ORDER BY position ASC, rowid ASC",
        )?;
        let mut library = Vec::with_capacity(shelves.len());
        for shelf in shelves {
            let books: Vec<LibraryBook> = book_statement
                .query_map(rusqlite::params![shelf.id], |row| {
                    Ok(LibraryBook {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        subtitle: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            library.push(ShelfWithBooks { shelf, books });
        }
        Ok(library)
    }

    /// 新建书架：缺省排到队尾；给 position 则插到该位（占位及之后整体后移）。
    /// id 取号沿用栏目同款毫秒时间戳 + 序号双保险
    pub fn create_shelf(
        &self,
        name: &str,
        photo: &str,
        position: Option<usize>,
    ) -> Result<String, rusqlite::Error> {
        let connection = self.connect()?;
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM shelves WHERE archived = 0",
            [],
            |row| row.get(0),
        )?;
        let position: i64 = match position {
            Some(p) => (p as i64).clamp(0, count), // count = 追加到队尾
            None => count,
        };
        connection.execute(
            "UPDATE shelves SET position = position + 1 WHERE archived = 0 AND position >= ?1",
            rusqlite::params![position],
        )?;
        let id = format!(
            "shelf-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            self.next_sequence()
        );
        let now = chrono::Utc::now().timestamp_millis();
        connection.execute(
            "INSERT INTO shelves (id, name, photo, position, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
            rusqlite::params![id, name, photo, position, now, now],
        )?;
        Ok(id)
    }

    /// 更新书架（标志牌文字/相片）；返回 false 表示 id 不存在或已在档。
    /// 归档架不许就地改，解档后再动
    pub fn update_shelf(&self, id: &str, name: &str, photo: &str) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE shelves SET name = ?2, photo = ?3, updated_at = ?4
                 WHERE id = ?1 AND archived = 0",
            rusqlite::params![id, name, photo, chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(affected > 0)
    }

    /// 归档书架（并非真删：数据留底，解档即可找回）；架内未归档书级联移回
    /// 默认架。返回 None 表示 id 不存在或已在档；Some(n) = 级联移回的书数。
    /// 默认架是兜底容器不许归档——handler 先拦给 400，这里再防御一道
    pub fn archive_shelf(&self, id: &str) -> Result<Option<usize>, rusqlite::Error> {
        if id == DEFAULT_SHELF_ID {
            return Ok(None);
        }
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE shelves SET archived = 1, updated_at = ?2 WHERE id = ?1 AND archived = 0",
            rusqlite::params![id, chrono::Utc::now().timestamp_millis()],
        )?;
        if affected == 0 {
            return Ok(None);
        }
        let moved = connection.execute(
            "UPDATE documents SET shelf_id = ?2, updated_at = ?3 WHERE shelf_id = ?1 AND archived = 0",
            rusqlite::params![id, DEFAULT_SHELF_ID, chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(Some(moved))
    }

    /// 解档归档书架并放回指定位（仿 restore_section：位次以未归档列为准，
    /// 行本身已在列内计数，最多贴到队尾）；返回是否解档成功
    pub fn restore_shelf(&self, id: &str, position: usize) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let affected = connection.execute(
            "UPDATE shelves SET archived = 0 WHERE id = ?1 AND archived = 1",
            rusqlite::params![id],
        )?;
        if affected == 0 {
            return Ok(false);
        }
        let count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM shelves WHERE archived = 0",
            [],
            |row| row.get(0),
        )?;
        let position = (position as i64).clamp(0, (count - 1).max(0));
        connection.execute(
            "UPDATE shelves SET position = position + 1 WHERE archived = 0 AND position >= ?1",
            rusqlite::params![position],
        )?;
        connection.execute(
            "UPDATE shelves SET position = ?2 WHERE id = ?1",
            rusqlite::params![id, position],
        )?;
        Ok(true)
    }

    /// 重排书架：按给定 id 顺序落 position（0..n）；库里没有的 id 忽略
    pub fn reorder_shelves(&self, ids: &[String]) -> Result<(), rusqlite::Error> {
        let connection = self.connect()?;
        for (index, id) in ids.iter().enumerate() {
            connection.execute(
                "UPDATE shelves SET position = ?2 WHERE id = ?1",
                rusqlite::params![id, index as i64],
            )?;
        }
        Ok(())
    }

    /// 书换架：目标架必须存在且未归档；返回 false 表示书或架不存在。
    /// 已归档的书不许挂架（解档后再挂），与展示口径一致
    pub fn move_section(&self, section_id: &str, shelf_id: &str) -> Result<bool, rusqlite::Error> {
        let connection = self.connect()?;
        let shelf_exists: Option<bool> = connection
            .query_row(
                "SELECT 1 FROM shelves WHERE id = ?1 AND archived = 0",
                rusqlite::params![shelf_id],
                |_| Ok(true),
            )
            .optional()?;
        if shelf_exists.is_none() {
            return Ok(false);
        }
        let affected = connection.execute(
            "UPDATE documents SET shelf_id = ?2, updated_at = ?3
                 WHERE id = ?1 AND archived = 0",
            rusqlite::params![
                section_id,
                shelf_id,
                chrono::Utc::now().timestamp_millis()
            ],
        )?;
        Ok(affected > 0)
    }
}
