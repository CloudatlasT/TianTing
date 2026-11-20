//! docs 域·图片切面：图床记录的登记/补链/留痕/查询与内容指纹去重。
//! 图片本体住在图床，本库只存元数据与直链（⟦img:名字⟧ 标记按 name 查这里）。

use super::store::DocsStore;
use rusqlite::OptionalExtension;

/// 图片记录：文档里的 ⟦img:名字⟧ 标记按 name 在此查到元数据与图床直链。
/// 生命周期 uploading（登记）→ active（补链）| failed（转传失败）。
#[derive(Debug, Clone)]
pub struct ImageRecord {
    pub id: String,
    pub name: String,
    pub width: i64,
    pub height: i64,
    pub bytes: i64,
    pub mime: String,
    pub source: String,
    pub direct_url: String,
    pub status: String,
}

const RECORD_COLUMNS: &str = "id, name, width, height, bytes, mime, source, direct_url, status";

fn record_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ImageRecord> {
    Ok(ImageRecord {
        id: row.get(0)?,
        name: row.get(1)?,
        width: row.get(2)?,
        height: row.get(3)?,
        bytes: row.get(4)?,
        mime: row.get(5)?,
        source: row.get(6)?,
        direct_url: row.get(7)?,
        status: row.get(8)?,
    })
}

impl DocsStore {
    /// 登记图片：名字重了自动 -2、-3 消歧，落库为 uploading 态；返回 (id, 最终名字)。
    /// 宽高在首次接触点读一次入库，此后所有渲染现场只查这里，不再碰图本体。
    pub fn register_image(
        &self,
        requested_name: &str,
        width: i64,
        height: i64,
        bytes: i64,
        mime: &str,
        source: &str,
        sha256: &str,
    ) -> Result<(String, String), rusqlite::Error> {
        let connection = self.connect()?;
        let mut final_name = requested_name.to_string();
        let mut suffix = 2;
        loop {
            let exists: bool = connection
                .query_row(
                    "SELECT 1 FROM images WHERE name = ?1",
                    rusqlite::params![final_name],
                    |_| Ok(()),
                )
                .is_ok();
            if !exists {
                break;
            }
            final_name = format!("{requested_name}-{suffix}");
            suffix += 1;
        }
        let id = format!(
            "img-{}-{}",
            chrono::Utc::now().timestamp_millis(),
            self.next_sequence(),
        );
        let now = chrono::Utc::now().timestamp_millis();
        connection.execute(
            "INSERT INTO images (id, name, width, height, bytes, mime, source, sha256, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                id,
                final_name,
                width,
                height,
                bytes,
                mime,
                source,
                sha256,
                now,
                now
            ],
        )?;
        Ok((id, final_name))
    }

    /// 补链激活：图床直链到位，状态翻 active；返回 false 表示 id 不存在
    pub fn link_image(&self, id: &str, direct_url: &str) -> Result<bool, rusqlite::Error> {
        let affected = self.connect()?.execute(
            "UPDATE images SET direct_url = ?2, status = 'active', updated_at = ?3 WHERE id = ?1",
            rusqlite::params![id, direct_url, chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(affected > 0)
    }

    /// 转传失败留痕：记录保留（名字占用保留给失败重试场景），状态标 failed
    pub fn mark_image_failed(&self, id: &str) -> Result<(), rusqlite::Error> {
        self.connect()?.execute(
            "UPDATE images SET status = 'failed', updated_at = ?2 WHERE id = ?1",
            rusqlite::params![id, chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(())
    }

    /// 按名字查记录（中转端点用）；调用方自行检查 status 与 direct_url
    pub fn lookup_image(&self, name: &str) -> Result<Option<ImageRecord>, rusqlite::Error> {
        let connection = self.connect()?;
        connection
            .query_row(
                &format!("SELECT {RECORD_COLUMNS} FROM images WHERE name = ?1"),
                rusqlite::params![name],
                record_from_row,
            )
            .optional()
    }

    /// 按内容指纹复用已激活的图：同一张图粘 N 次只有第一次真的上传图床，
    /// 之后全部直接复用同名记录（图床对重复上传会拒绝，本地去重才是根治）
    pub fn find_active_by_sha256(
        &self,
        sha256: &str,
    ) -> Result<Option<ImageRecord>, rusqlite::Error> {
        let connection = self.connect()?;
        connection
            .query_row(
                &format!(
                    "SELECT {RECORD_COLUMNS} FROM images
                     WHERE sha256 = ?1 AND status = 'active'
                     ORDER BY created_at ASC LIMIT 1"
                ),
                rusqlite::params![sha256],
                record_from_row,
            )
            .optional()
    }

    /// 管理端相片选择器：全部激活图片按创建时间倒序（最新上传的先看到）。
    /// 书架侧板挂牌相片从这份名单里挑，存 shelves.photo（图片名）
    pub fn list_active_images(&self) -> Result<Vec<ImageRecord>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement = connection.prepare(&format!(
            "SELECT {RECORD_COLUMNS} FROM images
                 WHERE status = 'active' ORDER BY created_at DESC"
        ))?;
        let images: Vec<ImageRecord> = statement
            .query_map([], record_from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(images)
    }

    /// 引用计数排查：给定全部文档内容，返回未被任何文档引用的图片名。
    /// 不自动删除——给管理界面（或手动清理）一份名单。
    pub fn orphan_images(&self, all_contents: &[String]) -> Result<Vec<String>, rusqlite::Error> {
        let connection = self.connect()?;
        let mut statement =
            connection.prepare("SELECT name FROM images ORDER BY created_at ASC")?;
        let names: Vec<String> = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names
            .into_iter()
            .filter(|name| {
                !all_contents
                    .iter()
                    .any(|content| content.contains(&format!("⟦img:{name}⟧")))
            })
            .collect())
    }
}
