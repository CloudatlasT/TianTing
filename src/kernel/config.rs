//! 凭证与常量配置的唯一出处。
//! 三方凭证（gmail/picgo/hosting）统一一套血统：环境变量覆盖 →
//! LOCALAPPDATA secrets → HOME .config，一个函数说了算，不许再抄。

use std::path::PathBuf;

/// 全站管理员用户名（docs 编辑、图片上传、账号托管等管理面的唯一钥匙）。
/// 单人站点，硬编码即部署事实；要变只改这一处。
pub const ADMIN_USERNAME: &str = "苏迁安";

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
