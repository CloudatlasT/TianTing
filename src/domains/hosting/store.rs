//! 账号存储：`data/hosting` 目录即台账。
//!
//! 布局：
//! ```text
//! data/hosting/
//! ├─ index.json        {"next_id": 8}   只存计数器，原子写
//! ├─ 1/
//! │  ├─ meta.json      账号台账（AccountMeta）
//! │  ├─ jar.json       cookie 罐（可无）
//! │  └─ profile/       浏览器身份本体（Chrome --user-data-dir）
//! └─ 7/
//! ```
//!
//! 主键单调递增、删除不回收：新账号永远拿新目录，不会读到上一个账号的
//! profile。没有 SQLite——profile 本来就是目录，台账跟着目录走，
//! 部署 = 拷贝 data/。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::model::{derive_state, Account, AccountMeta, CookieJar};

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(error: std::io::Error) -> Self {
        Self(format!("io: {error}"))
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        Self(format!("json: {error}"))
    }
}

/// index.json：只存下一个可用号。
#[derive(Debug, Serialize, Deserialize)]
struct Index {
    next_id: u32,
}

pub struct AccountStore {
    root: PathBuf,
}

impl AccountStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn account_dir(&self, id: u32) -> PathBuf {
        self.root.join(id.to_string())
    }

    pub fn meta_path(&self, id: u32) -> PathBuf {
        self.account_dir(id).join("meta.json")
    }

    pub fn jar_path(&self, id: u32) -> PathBuf {
        self.account_dir(id).join("jar.json")
    }

    pub fn profile_dir(&self, id: u32) -> PathBuf {
        self.account_dir(id).join("profile")
    }

    fn index_path(&self) -> PathBuf {
        self.root.join("index.json")
    }

    /// 建根目录并补 index.json。丢了就从现有目录最大号 +1 重建；
    /// 被手改小了也修正到安全值（保证 next_id 永远大于任何已存在的号）。
    pub fn init(&self) -> Result<(), StoreError> {
        fs::create_dir_all(&self.root)?;
        let max_id = self.scan_ids()?.last().copied().unwrap_or(0);
        match self.read_index() {
            Ok(index) if index.next_id > max_id => Ok(()),
            _ => self.write_index(&Index {
                next_id: max_id + 1,
            }),
        }
    }

    fn read_index(&self) -> Result<Index, StoreError> {
        let text = fs::read_to_string(self.index_path())?;
        Ok(serde_json::from_str(&text)?)
    }

    fn write_index(&self, index: &Index) -> Result<(), StoreError> {
        write_atomic(&self.index_path(), &serde_json::to_vec_pretty(index)?)
    }

    /// 根目录下的数字目录 = 账号目录；其它目录（笔记/工具残留）一律不认。
    fn scan_ids(&self) -> Result<Vec<u32>, StoreError> {
        let mut ids = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            if let Ok(id) = entry.file_name().to_string_lossy().parse::<u32>() {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    /// 分配下一个号（持久化后才返回）：删掉的号永不回收。
    fn allocate_id(&self) -> Result<u32, StoreError> {
        let index = self.read_index()?;
        let id = index.next_id.max(1);
        self.write_index(&Index { next_id: id + 1 })?;
        Ok(id)
    }

    /// 新建账号：分配号 → 建目录 → 落 meta。调用前须先 [`init`](Self::init)。
    pub fn create(&self, display_name: Option<String>) -> Result<Account, StoreError> {
        let id = self.allocate_id()?;
        fs::create_dir_all(self.account_dir(id))?;
        let meta = AccountMeta {
            id,
            display_name,
            email: None,
            created_at: now_secs(),
            debug_port: None,
            archived: false,
            last_alive: None,
            last_alive_at: None,
            last_error: None,
        };
        self.save_meta(&meta)?;
        Ok(Account {
            state: derive_state(&meta, false, false),
            profile_login: false,
            has_jar: false,
            meta,
        })
    }

    pub fn save_meta(&self, meta: &AccountMeta) -> Result<(), StoreError> {
        write_atomic(&self.meta_path(meta.id), &serde_json::to_vec_pretty(meta)?)
    }

    pub fn load_meta(&self, id: u32) -> Result<Option<AccountMeta>, StoreError> {
        let path = self.meta_path(id);
        if !path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(path)?;
        Ok(Some(serde_json::from_str(&text)?))
    }

    /// 台账：扫目录读 meta，损坏的目录跳过（不猜、不自动修）。
    pub fn list(&self) -> Result<Vec<Account>, StoreError> {
        let mut accounts = Vec::new();
        for id in self.scan_ids()? {
            match self.load(id) {
                Ok(Some(account)) => accounts.push(account),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(account = id, error = %error, "账号 meta 损坏，跳过");
                }
            }
        }
        // 归档的账号不进台账：它们仍然在磁盘上（profile/jar/meta 全套），
        // 只是列表里不占位。将来做「已归档」视图时把过滤条件翻过来即可。
        Ok(accounts.into_iter().filter(|a| !a.meta.archived).collect())
    }

    pub fn get(&self, id: u32) -> Result<Option<Account>, StoreError> {
        self.load(id)
    }

    fn load(&self, id: u32) -> Result<Option<Account>, StoreError> {
        let Some(meta) = self.load_meta(id)? else {
            return Ok(None);
        };
        let profile_login = self.profile_login(id);
        let has_jar = match self.read_jar(id) {
            Ok(Some(jar)) => jar.is_complete(),
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(account = id, error = %error, "jar 损坏，按无罐处理");
                false
            }
        };
        Ok(Some(Account {
            state: derive_state(&meta, profile_login, has_jar),
            meta,
            profile_login,
            has_jar,
        }))
    }

    /// profile 里有 Cookies 库 = 真登录过（新旧两种 Chrome 布局都认）。
    pub fn profile_login(&self, id: u32) -> bool {
        let dir = self.profile_dir(id);
        [
            "Default/Network/Cookies", // Chromium / 新版 Chrome
            "Default/Cookies",         // 旧版 Chrome
        ]
        .iter()
        .any(|rel| dir.join(rel).is_file())
    }

    pub fn read_jar(&self, id: u32) -> Result<Option<CookieJar>, StoreError> {
        let path = self.jar_path(id);
        if !path.is_file() {
            return Ok(None);
        }
        let text = fs::read_to_string(path)?;
        Ok(Some(serde_json::from_str(&text)?))
    }

    pub fn write_jar(&self, id: u32, jar: &CookieJar) -> Result<(), StoreError> {
        fs::create_dir_all(self.account_dir(id))?;
        write_atomic(&self.jar_path(id), &serde_json::to_vec_pretty(jar)?)?;
        self.harden_jar(id)
    }

    /// jar 权限收紧到 600：罐里是明文 SID / SAPISID，本机其他用户可读就是
    /// 泄漏。原子写走 rename，新文件每次都要补一次权限；已有文件同路径收口。
    fn harden_jar(&self, id: u32) -> Result<(), StoreError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = self.jar_path(id);
            let mut permissions = fs::metadata(&path)?.permissions();
            permissions.set_mode(0o600);
            fs::set_permissions(&path, permissions)?;
        }
        Ok(())
    }

    /// profile 快照：**登录态唯一可恢复的载体**。
    ///
    /// jar.json 存的是 CDP 读出的明文 cookie，注回去会因缺一致性标记被判
    /// CookieMismatch——它不是灾备，只是线索。真正能把登录态救回来的是整个
    /// profile 目录：加密 cookie、LocalStorage、IndexedDB 全在里面，解压回去
    /// 就是一个完整可用的会话。
    ///
    /// 排除缓存类子目录（占大头且可重建）。返回快照字节数。
    pub fn snapshot_profile(&self, id: u32) -> Result<u64, StoreError> {
        let profile = self.profile_dir(id);
        if !profile.is_dir() {
            return Err(StoreError("profile 目录不存在，没什么可快照的".to_string()));
        }
        let dest = self.account_dir(id).join("profile.tar.gz");
        let parent = profile.parent().unwrap_or(&profile);
        let name = profile
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("profile");
        let status = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&dest)
            .arg("-C")
            .arg(parent)
            .args([
                "--exclude=Cache",
                "--exclude=Code Cache",
                "--exclude=GPUCache",
                "--exclude=CacheStorage",
                "--exclude=ShaderCache",
                "--exclude=GrShaderCache",
                "--exclude=DawnCache",
                "--exclude=Crashpad",
                "--exclude=component_crx_cache",
                "--exclude=extensions_crx_cache",
            ])
            .arg(name)
            .status()
            .map_err(|error| StoreError(format!("tar 调用失败: {error}")))?;
        if !status.success() {
            return Err(StoreError("tar 打包失败".to_string()));
        }
        let size = fs::metadata(&dest)?.len();
        Ok(size)
    }

    /// 归档：只打标记，不动磁盘。
    ///
    /// 跟 delete 区别在这里——账号从列表消失，但 profile、jar、meta 全留着，
    /// 将来取消标记就能原样回来。登录态不是一次性的，用户删错了也不至于重登。
    /// 调用方仍需先停浏览器（归档的账号不该继续占资源）。
    pub fn archive(&self, id: u32) -> Result<(), StoreError> {
        let Some(mut meta) = self.load_meta(id)? else {
            return Err(StoreError(format!("账号 {id} 的 meta 不存在")));
        };
        meta.archived = true;
        self.save_meta(&meta)
    }

    /// 删除：连根拔掉整个目录。调用方必须先停浏览器并确认进程已死。
    /// 号不回收——下次新建拿的是新号，绝不会读到这里的残留。
    pub fn delete(&self, id: u32) -> Result<(), StoreError> {
        let dir = self.account_dir(id);
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
}

/// 原子写：同目录临时文件 + rename，断电/并发不会留下半截 JSON。
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::hosting::model::AccountState;

    fn store() -> (tempfile::TempDir, AccountStore) {
        let dir = tempfile::TempDir::new().unwrap();
        let store = AccountStore::new(dir.path().join("hosting"));
        store.init().unwrap();
        (dir, store)
    }

    #[test]
    fn allocates_monotonic_ids_without_reuse() {
        let (_dir, store) = store();
        let first = store.create(Some("甲".into())).unwrap();
        let second = store.create(None).unwrap();
        assert_eq!((first.meta.id, second.meta.id), (1, 2));

        store.delete(1).unwrap();
        let third = store.create(None).unwrap();
        assert_eq!(third.meta.id, 3, "删掉的号不回收");

        let ids: Vec<u32> = store.list().unwrap().iter().map(|a| a.meta.id).collect();
        assert_eq!(ids, vec![2, 3], "空档不影响台账");
    }

    #[test]
    fn index_survives_restart_and_rebuilds_from_max() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("hosting");
        {
            let store = AccountStore::new(root.clone());
            store.init().unwrap();
            store.create(None).unwrap();
            store.create(None).unwrap();
        }

        let store = AccountStore::new(root.clone());
        store.init().unwrap();
        assert_eq!(store.create(None).unwrap().meta.id, 3, "重启不重复发号");

        fs::remove_file(root.join("index.json")).unwrap();
        let store = AccountStore::new(root);
        store.init().unwrap();
        assert_eq!(
            store.create(None).unwrap().meta.id,
            4,
            "索引丢了从最大号 +1 重建"
        );
    }

    #[test]
    fn hand_edited_index_is_corrected_to_safe_value() {
        let dir = tempfile::TempDir::new().unwrap();
        let root = dir.path().join("hosting");
        let store = AccountStore::new(root.clone());
        store.init().unwrap();
        store.create(None).unwrap();
        store.create(None).unwrap();

        fs::write(root.join("index.json"), br#"{"next_id": 1}"#).unwrap();
        store.init().unwrap();
        assert_eq!(store.create(None).unwrap().meta.id, 3, "不会覆盖已有目录");
    }

    #[test]
    fn meta_and_jar_roundtrip() {
        let (_dir, store) = store();
        let account = store.create(Some("甲".into())).unwrap();
        let id = account.meta.id;

        let mut meta = account.meta.clone();
        meta.email = Some("a@example.com".into());
        meta.last_alive = Some(true);
        meta.last_alive_at = Some(1_700_000_000);
        store.save_meta(&meta).unwrap();
        let loaded = store.get(id).unwrap().unwrap();
        assert_eq!(loaded.meta.email.as_deref(), Some("a@example.com"));
        assert_eq!(loaded.state, AccountState::Empty);

        let jar = CookieJar {
            sapisid: "s".into(),
            secure_1psid: "1".into(),
            secure_3psid: "3".into(),
            ..Default::default()
        };
        store.write_jar(id, &jar).unwrap();
        let loaded = store.get(id).unwrap().unwrap();
        assert!(loaded.has_jar);
        assert_eq!(loaded.state, AccountState::Seeded);
    }

    #[test]
    fn incomplete_jar_does_not_count_as_seeded() {
        let (_dir, store) = store();
        let id = store.create(None).unwrap().meta.id;
        store
            .write_jar(
                id,
                &CookieJar {
                    sapisid: "only-one".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let loaded = store.get(id).unwrap().unwrap();
        assert!(!loaded.has_jar);
        assert_eq!(loaded.state, AccountState::Empty);
    }

    #[test]
    fn profile_login_flips_state_to_linked_or_cooling() {
        let (_dir, store) = store();
        let id = store.create(None).unwrap().meta.id;
        let cookies = store.profile_dir(id).join("Default/Network/Cookies");
        fs::create_dir_all(cookies.parent().unwrap()).unwrap();
        fs::write(&cookies, b"x").unwrap();
        assert!(store.profile_login(id));
        assert_eq!(store.get(id).unwrap().unwrap().state, AccountState::Linked);

        let mut meta = store.load_meta(id).unwrap().unwrap();
        meta.last_alive = Some(false);
        store.save_meta(&meta).unwrap();
        assert_eq!(store.get(id).unwrap().unwrap().state, AccountState::Cooling);
    }

    #[test]
    fn skips_non_numeric_dirs() {
        let (dir, store) = store();
        fs::create_dir_all(dir.path().join("hosting/notes")).unwrap();
        assert!(store.list().unwrap().is_empty());
        assert_eq!(store.create(None).unwrap().meta.id, 1, "非账号目录不占号");
    }

    #[test]
    fn corrupt_meta_is_skipped_but_id_stays_reserved() {
        let (dir, store) = store();
        fs::create_dir_all(dir.path().join("hosting/9")).unwrap();
        fs::write(dir.path().join("hosting/9/meta.json"), b"not json").unwrap();
        assert!(store.list().unwrap().is_empty(), "坏 meta 跳过，不猜");
        store.init().unwrap();
        assert_eq!(
            store.create(None).unwrap().meta.id,
            10,
            "坏目录的号也不发给新账号"
        );
    }

    #[test]
    fn delete_removes_profile_and_jar() {
        let (_dir, store) = store();
        let id = store.create(None).unwrap().meta.id;
        let profile = store.profile_dir(id);
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("Cookies"), b"x").unwrap();
        store.write_jar(id, &CookieJar::default()).unwrap();

        store.delete(id).unwrap();
        assert!(!store.account_dir(id).exists());
        assert!(store.get(id).unwrap().is_none());
    }
}
