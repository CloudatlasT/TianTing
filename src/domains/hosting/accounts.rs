//! hosting 域·账号台账：data/hosting/<名>/ 下的文件三件套（无 sqlite——
//! 台账体量就一个数字，文件即账本）：
//!   profile/   浏览器持久资料（登录态住这里，罐子只是它的快照）
//!   jar.json   cookie 罐快照（协议层的燃料）
//!   meta.json  台账（时间戳、最近校验结果、守护进程端口）

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct AccountStore {
    root: PathBuf,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountMeta {
    pub name: String,
    #[serde(default)]
    pub created_at: u64,
    /// 常驻浏览器的 CDP 调试端口（daemon.rs 分配并固定）
    #[serde(default)]
    pub debug_port: Option<u16>,
    /// 会话身份（录入时从 colab 页面取，同邮箱去重用）
    #[serde(default)]
    pub email: Option<String>,
    /// 名称牌：面板显示用的人类名字（默认=邮箱前缀），与目录名解耦
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub jar_saved_at: Option<u64>,
    #[serde(default)]
    pub last_validated_at: Option<u64>,
    #[serde(default)]
    pub last_alive: Option<bool>,
}

/// 面板状态灯的数据形状（GET /api/hosting/accounts 的行）。
#[derive(Debug, Serialize)]
pub struct AccountSummary {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// lamp 语义：none（无罐）/ ready（验活活）/ cooldown（验活死）/ unknown（没验过）
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub debug_port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jar_saved_at: Option<u64>,
    pub daemon_alive: bool,
    /// profile 里已有登录痕迹（真登录或种子落地）——持久化的第一块基石
    pub profile_login: bool,
}

fn epoch_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 名字净化：条目槽位名来自前端（"槽位N"），防路径穿越——只留安全字符。
fn sanitize_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '　') || !c.is_ascii())
        .take(64)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') {
        None
    } else {
        Some(trimmed.to_string())
    }
}

impl AccountStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, name: &str) -> Option<PathBuf> {
        sanitize_name(name).map(|safe| self.root.join(safe))
    }

    fn meta_path(dir: &Path) -> PathBuf {
        dir.join("meta.json")
    }

    fn jar_path(dir: &Path) -> PathBuf {
        dir.join("jar.json")
    }


    pub fn profile_dir(&self, name: &str) -> Option<PathBuf> {
        self.dir(name).map(|dir| dir.join("profile"))
    }

    /// 浏览器 profile 的实际住址：与账号名解耦的 ASCII 哈希路径。有头 Edge 对
    /// 中文 user-data-dir 会触发单例转交（启动请求被塞进用户已开着的浏览器，
    /// 独立实例起不来，2026-10-11 实测；headless 无此坑但守护浏览器必须 headed），
    /// 所以浏览器资料一律住 `data/hosting/.browser/<名SHA1前16位>/profile`。
    pub fn browser_profile_dir(&self, name: &str) -> PathBuf {
        let mut sha = Sha1::new();
        sha.update(name.as_bytes());
        let digest: String = sha
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let id: String = digest.chars().take(16).collect();
        self.root.join(".browser").join(id).join("profile")
    }

    /// 旧账搬迁：早期版本把 profile 放在账号目录内（中文路径），挪到 ASCII 住址。
    /// 幂等；失败不致命（下次启动再试）。
    pub fn migrate_browser_profiles(&self) {
        for meta in self.list() {
            let Some(legacy) = self.profile_dir(&meta.name) else {
                continue;
            };
            let target = self.browser_profile_dir(&meta.name);
            if legacy.is_dir() && !target.exists() {
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::rename(&legacy, &target);
            }
        }
    }

    /// 该账号的守护浏览器 profile 里是否已有登录痕迹（真登录或灌种落地的 cookie 库）。
    pub fn profile_login(&self, name: &str) -> bool {
        let dir = self.browser_profile_dir(name);
        [
            "Default/Network/Cookies", // Edge/Chromium 位置
            "Default/Cookies",         // Google Chrome 位置
        ]
        .iter()
        .any(|rel| dir.join(rel).is_file())
    }

    /// 解包账号 profile（开通工具交付的 tgz，包内条目根为 profile/）。
    /// 防穿越：拒绝 ParentDir 条目；返回落盘条目数。
    pub fn unpack_profile(&self, tgz: &[u8], dest: &Path) -> Result<usize, String> {
        use flate2::read::GzDecoder;
        use std::io::Read;

        let gz = GzDecoder::new(tgz);
        let mut archive = tar::Archive::new(gz);
        archive.set_preserve_permissions(false);
        let mut count = 0usize;
        for entry in archive.entries().map_err(|e| format!("包损坏: {e}"))? {
            let mut entry = entry.map_err(|e| format!("包损坏: {e}"))?;
            let raw = entry.path().map_err(|e| format!("包损坏: {e}"))?.into_owned();
            let components: Vec<_> = raw.components().collect();
            // 去掉包内顶层 profile/ 前缀；出现 ParentDir 一律拒收
            let skip = match components.first() {
                Some(std::path::Component::Normal(first))
                    if first.to_string_lossy() == "profile" =>
                {
                    1
                }
                _ => 0,
            };
            if components
                .iter()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err("包内有非法路径（..），拒收".to_string());
            }
            let rel: std::path::PathBuf = components.iter().skip(skip).collect();
            if rel.as_os_str().is_empty() {
                continue;
            }
            let target = dest.join(rel);
            if entry.header().entry_type().is_dir() {
                std::fs::create_dir_all(&target).map_err(|e| format!("建目录失败: {e}"))?;
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| format!("建目录失败: {e}"))?;
                }
                let mut out = std::fs::File::create(&target).map_err(|e| format!("写文件失败: {e}"))?;
                std::io::copy(&mut entry, &mut out).map_err(|e| format!("解包失败: {e}"))?;
            }
            count += 1;
        }
        Ok(count)
    }

    pub fn has(&self, name: &str) -> bool {
        self.dir(name)
            .map(|dir| Self::meta_path(&dir).is_file())
            .unwrap_or(false)
    }

    pub fn create(&self, name: &str) -> Result<(), String> {
        let dir = self.dir(name).ok_or_else(|| "账号名不合法".to_string())?;
        std::fs::create_dir_all(dir.join("profile")).map_err(|e| format!("建档失败: {e}"))?;
        let meta = AccountMeta {
            name: sanitize_name(name).unwrap_or_default(),
            created_at: epoch_now(),
            ..Default::default()
        };
        self.save_meta(&meta)
    }

    pub fn list(&self) -> Vec<AccountMeta> {
        let mut accounts: Vec<AccountMeta> = std::fs::read_dir(&self.root)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| entry.path().is_dir())
                    .filter(|entry| Self::meta_path(&entry.path()).is_file())
                    .filter_map(|entry| Some(entry.file_name()))
                    .filter_map(|name| name.into_string().ok())
                    .filter_map(|name| self.load_meta(&name))
                    .collect()
            })
            .unwrap_or_default();
        accounts.sort_by_key(|meta| meta.created_at);
        accounts
    }

    pub fn load_meta(&self, name: &str) -> Option<AccountMeta> {
        let dir = self.dir(name)?;
        let path = Self::meta_path(&dir);
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_meta(&self, meta: &AccountMeta) -> Result<(), String> {
        let dir = self.dir(&meta.name).ok_or_else(|| "账号名不合法".to_string())?;
        let path = Self::meta_path(&dir);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("建档失败: {e}"))?;
        }
        std::fs::write(path, serde_json::to_string_pretty(meta).unwrap_or_default())
            .map_err(|e| format!("台账写盘失败: {e}"))
    }

    pub fn load_jar(&self, name: &str) -> Option<crate::domains::hosting::protocol::CookieJar> {
        let dir = self.dir(name)?;
        let text = std::fs::read_to_string(Self::jar_path(&dir)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save_jar(&self, name: &str, jar: &crate::domains::hosting::protocol::CookieJar) -> Result<(), String> {
        let dir = self.dir(name).ok_or_else(|| "账号名不合法".to_string())?;
        let path = Self::jar_path(&dir);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("建档失败: {e}"))?;
        }
        std::fs::write(path, serde_json::to_string_pretty(jar).unwrap_or_default())
            .map_err(|e| format!("罐子写盘失败: {e}"))?;
        let mut meta = self.load_meta(name).unwrap_or_else(|| AccountMeta {
            name: name.to_string(),
            ..Default::default()
        });
        meta.jar_saved_at = Some(epoch_now());
        self.save_meta(&meta)
    }

    /// 整套删除：目录连根拔（调用方负责先停守护进程）。
    pub fn remove(&self, name: &str) -> Result<(), String> {
        let dir = self.dir(name).ok_or_else(|| "账号名不合法".to_string())?;
        if !dir.exists() {
            return Ok(());
        }
        std::fs::remove_dir_all(&dir).map_err(|e| format!("删除失败: {e}"))
    }

    /// 调试端口分配：台账里已固定就沿用；否则从 9300 起找空位并固定。
    pub fn port_for(&self, name: &str) -> u16 {
        if let Some(meta) = self.load_meta(name) {
            if let Some(port) = meta.debug_port {
                return port;
            }
        }
        let used: Vec<u16> = self
            .list()
            .iter()
            .filter_map(|meta| meta.debug_port)
            .collect();
        let mut port = 9300u16;
        while used.contains(&port) {
            port += 1;
        }
        if let Some(mut meta) = self.load_meta(name) {
            meta.debug_port = Some(port);
            let _ = self.save_meta(&meta);
        }
        port
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_blocks_traversal() {
        assert!(sanitize_name("../etc").is_none() || !sanitize_name("../etc").unwrap().contains('/'));
        assert_eq!(sanitize_name("槽位1").as_deref(), Some("槽位1"));
        assert_eq!(sanitize_name("a/b").as_deref(), Some("ab"));
        assert!(sanitize_name(".hidden").is_none());
    }

    #[test]
    fn port_allocation_avoids_used() {
        let dir = tempfile::tempdir().expect("temp");
        let store = AccountStore::new(dir.path().to_path_buf());
        store.create("a").expect("a");
        store.create("b").expect("b");
        let first = store.port_for("a");
        assert_eq!(first, 9300);
        let second = store.port_for("b");
        assert_eq!(second, 9301);
        assert_eq!(store.port_for("a"), 9300, "已固定的端口沿用");
    }
}
