//! 凭证与常量配置的唯一出处。
//! 两方凭证（gmail/picgo）统一一套血统：环境变量覆盖 →
//! LOCALAPPDATA secrets → HOME .config，一个函数说了算，不许再抄。

use std::path::PathBuf;

/// 历史管理员用户名：只用于公开注册保留名与老库一次性回填。
/// 管理员鉴权已改走不可变用户 ID + role，不再比较用户名。
pub const ADMIN_USERNAME: &str = "苏迁安";

/// 管理员账号的不可变用户 ID。暂时没有后台管理窗口，换管理员就手动改这里，
/// 重启后会把该账号的 role 提升为 admin（不会自动降级其他账号）。
/// 查 ID：`sqlite3 data/avum.sqlite3 "select id, username from users;"`。
/// 留空则只认数据库里已有的 role='admin'。
pub const ADMIN_USER_ID: &str = "c52ef58d-1728-4c04-a0c2-5eeba32a5506";

/// 三方凭证文件路径：`<stem>.json`。
/// 环境变量 `AVUM_<STEM 大写>_CONFIG` 优先（沿袭 AVUM_MAIL_CONFIG 旧约），
/// 其次 %LOCALAPPDATA%\TianTing\secrets，兜底 ~/.config/tianting。
pub fn config_path(stem: &str) -> PathBuf {
    if let Ok(override_path) = std::env::var(format!("AVUM_{}_CONFIG", stem.to_uppercase())) {
        return PathBuf::from(override_path);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("TianTing")
            .join("secrets")
            .join(format!("{stem}.json"));
    }
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join(".config")
        .join("tianting")
        .join(format!("{stem}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        // 环境变量存在时压过一切默认路径
        std::env::set_var("AVUM_TESTPROBE_CONFIG", "/tmp/probe.json");
        assert_eq!(config_path("testprobe"), PathBuf::from("/tmp/probe.json"));
        std::env::remove_var("AVUM_TESTPROBE_CONFIG");
    }
}
