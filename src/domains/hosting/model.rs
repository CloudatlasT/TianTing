//! 账号模型：身份、状态、cookie 罐——只描述形状与派生规则，不碰 IO。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 账号状态：前端只读这一个字段，不再自己拼 daemon_alive/profile_login 等布尔。
/// 落盘只存原始信号（last_alive 等），状态由 [`derive_state`] 现算——避免状态腐烂。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountState {
    /// 无 profile、无罐。
    Empty,
    /// 有 cookie 罐但没真登录（一小时票，出宽限窗必死）。
    Seeded,
    /// profile 里有真登录痕迹，浏览器没跑。
    Linked,
    /// 浏览器在跑（由 API 层按调试口覆盖，不落盘）。
    Running,
    /// 协议判死（401/403），等重新真登录。
    Cooling,
}

impl AccountState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Seeded => "seeded",
            Self::Linked => "linked",
            Self::Running => "running",
            Self::Cooling => "cooling",
        }
    }
}

/// meta.json：每个账号的落盘台账。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountMeta {
    pub id: u32,
    /// 面板显示名；改名只动这里，目录名（id）不变。
    #[serde(default)]
    pub display_name: Option<String>,
    /// 登录谷歌账号的邮箱（账号身份与去重用）。
    #[serde(default)]
    pub email: Option<String>,
    pub created_at: u64,
    /// 固定调试端口（9300 起分配，重启后沿用，避免端口漂移）。
    #[serde(default)]
    pub debug_port: Option<u16>,
    /// 最近一次协议验活：Some(true) 活 / Some(false) 确证死 / None 没验过。
    /// 只有 401/403 才写 Some(false)，网络故障绝不写成死亡。
    /// 归档标记：true = 已归档，不再出现在台账列表里。
    /// 归档只打标记、不动磁盘——profile 和 cookie 罐原样保留，将来能恢复。
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub last_alive: Option<bool>,
    #[serde(default)]
    pub last_alive_at: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// jar.json：cookie 罐。三段主力 + 杂项，请求时全量附带。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CookieJar {
    #[serde(rename = "SAPISID", default)]
    pub sapisid: String,
    #[serde(rename = "__Secure-1PSID", default)]
    pub secure_1psid: String,
    #[serde(rename = "__Secure-3PSID", default)]
    pub secure_3psid: String,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
    #[serde(default)]
    pub saved_at: u64,
}

impl CookieJar {
    /// 三段主力齐全才算一张能拿去验活的罐。
    pub fn is_complete(&self) -> bool {
        !self.sapisid.is_empty() && !self.secure_1psid.is_empty() && !self.secure_3psid.is_empty()
    }
}

/// 账号快照：meta + 派生状态 + 两个磁盘事实。
#[derive(Debug, Clone)]
pub struct Account {
    pub meta: AccountMeta,
    pub state: AccountState,
    /// profile 目录里有 Cookies 库 = 真登录过。
    pub profile_login: bool,
    /// jar.json 存在且三段齐全。
    pub has_jar: bool,
}

/// 状态派生（不含 Running——那要探调试口，属于 API 层）。
pub fn derive_state(meta: &AccountMeta, profile_login: bool, has_jar: bool) -> AccountState {
    if profile_login {
        if meta.last_alive == Some(false) {
            AccountState::Cooling
        } else {
            AccountState::Linked
        }
    } else if has_jar {
        AccountState::Seeded
    } else {
        AccountState::Empty
    }
}
