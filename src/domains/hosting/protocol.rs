//! hosting 域·协议层：Google 前端标准认证（SAPISIDHASH）+ RuntimeService RPC。
//!
//! Authorization 头由 cookie 罐纯本地推导，浏览器无需在场——这是
//! "协议层 99% 时间独立运行"设定的基石。形状全部来自 2026-10 的三轮
//! 协议捕获（colab-probe，详见 docs/domains/hosting.md）：
//!   Authorization: SAPISIDHASH <ts>_<h1> SAPISID1PHASH <ts>_<h2> SAPISID3PHASH <ts>_<h3>
//!   h(n) = SHA1("<ts> <cookie值> <origin>")
//!
//! 网络出口：国内直连必死，显式代理（hosting.json 的 proxy 或 HTTPS_PROXY）。

use serde_json::json;
use sha1::{Digest, Sha1};

use super::error::RuntimeFailure;

pub const COLAB_ORIGIN: &str = "https://colab.research.google.com";
// colab 前端内置公共 key（2026-10-14 从活体流量重新捕获：旧 key
// AIzaSyA2Bvnt… 已被谷歌退役，带它一律 401 "missing authentication
// credential"，与票的死活无关——换 key 前后实测见 docs/domains/hosting.md 坑账）
pub const API_KEY: &str = "AIzaSyCN_sSPJMpYrAzC5AtTrltNC8oRmLtoqBk";
const ENDPOINT: &str = "https://colab.clients6.google.com/$rpc/google.internal.colab.v1.RuntimeService/";

/// 一个账号的 cookie 罐：从浏览器 profile 导出/粘贴，域内持久持有。
/// 三段主力单独放（SAPISIDHASH 的三重哈希源），其余原样保留——
/// NID/OTZ/SID 等都有角色，请求时全量附带。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CookieJar {
    pub SAPISID: String,
    #[serde(rename = "__Secure-1PSID")]
    pub __Secure_1PSID: String,
    #[serde(rename = "__Secure-3PSID")]
    pub __Secure_3PSID: String,
    #[serde(default)]
    pub extra: Vec<(String, String)>,
}

impl CookieJar {
    pub fn is_plausible(&self) -> bool {
        !self.SAPISID.is_empty() && !self.__Secure_1PSID.is_empty()
    }

    /// Cookie 头：主三段 + extra，全量回传
    pub fn cookie_header(&self) -> String {
        let mut parts = vec![
            format!("SAPISID={}", self.SAPISID),
            format!("__Secure-1PSID={}", self.__Secure_1PSID),
            format!("__Secure-3PSID={}", self.__Secure_3PSID),
        ];
        parts.extend(self.extra.iter().map(|(k, v)| format!("{k}={v}")));
        parts.join("; ")
    }

    /// colab.clients6 RPC 所需的 Authorization 头（SAPISIDHASH 三重哈希）
    pub fn authorization(&self, now_unix_secs: u64) -> String {
        let ts = now_unix_secs.to_string();
        let origin = COLAB_ORIGIN;
        let hash = |value: &str| {
            let mut sha = Sha1::new();
            sha.update(format!("{ts} {value} {origin}").as_bytes());
            hex(&sha.finalize())
        };
        format!(
            "SAPISIDHASH {ts}_{} SAPISID1PHASH {ts}_{} SAPISID3PHASH {ts}_{}",
            hash(&self.SAPISID),
            hash(&self.__Secure_1PSID),
            hash(&self.__Secure_3PSID),
        )
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// RuntimeService 的一个运行时会话。两个名字各有分工（2026-10-11 全生命周期
/// 实捕获校准）：`short_name` 是 **DeleteAssignment 的钥匙**（机型/区域编码在
/// 名字里，如 gpu-t4-s-kkb-euw4c0 → T4 @ europe-west4）；`name`（长名，末位）
/// 是 **GetAssignment 的钥匙**。`runtime_url` 是运行时基地址——kernelspecs/
/// sessions/内核 WS 全住它家。
#[derive(Debug, Clone)]
pub struct Assignment {
    pub name: String,
    pub short_name: String,
    pub runtime_url: Option<String>,
}

pub enum RpcVerdict {
    Ok(serde_json::Value),
    /// 401/403：会话确证死亡（与网络故障严格区分）
    AuthDead,
    /// 其它状态码/网络错误：如实透传，不当生死判据
    Failed(String),
}

/// 续杯 2.0 的核心：谷歌每次响应都顺手下发新令牌（活卡的"换卡"动作）。
/// 把 Set-Cookie 接住并进罐子，罐子就自己参与轮换——死卡变活卡，主浏览器
/// 再怎么用这个账号，我们的复件也跟得上。
pub fn merge_set_cookies(jar: &mut CookieJar, response: &reqwest::Response) {
    for cookie in response.headers().get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = cookie.to_str() else { continue };
        let Some((name, rest)) = raw.split_once('=') else { continue };
        let name = name.trim();
        let value = rest.split(';').next().unwrap_or("").trim().to_string();
        match (name, value.is_empty()) {
            ("SAPISID", false) => jar.SAPISID = value,
            ("__Secure-1PSID", false) => jar.__Secure_1PSID = value,
            ("__Secure-3PSID", false) => jar.__Secure_3PSID = value,
            (_, true) => jar.extra.retain(|(k, _)| k != name), // 空值 = 谷歌在销卡
            _ => {
                if let Some(slot) = jar.extra.iter_mut().find(|(k, _)| k == name) {
                    slot.1 = value;
                } else {
                    jar.extra.push((name.to_string(), value));
                }
            }
        }
    }
}

/// RPC 客户端：罐 + 代理出口。线程安全，全部走 spawn_blocking 之外的异步栈。
#[derive(Clone)]
pub struct RuntimeService {
    client: reqwest::Client,
    /// 本机直连客户端（127.0.0.1 调试口——绝不能走代理，代理转不回本机）。
    local: reqwest::Client,
    auth_user: u32,
}

impl RuntimeService {
    pub fn new(proxy: Option<&str>, auth_user: u32) -> Result<Self, RuntimeFailure> {
        let mut builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15));
        if let Some(url) = proxy {
            let proxy = reqwest::Proxy::all(url)
                .map_err(|e| RuntimeFailure::Protocol(format!("代理配置无效: {e}")))?;
            builder = builder.proxy(proxy);
        }
        Ok(Self {
            client: builder
                .build()
                .map_err(|e| RuntimeFailure::Protocol(format!("HTTP 客户端构建失败: {e}")))?,
            local: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .map_err(|e| RuntimeFailure::Protocol(format!("本机客户端构建失败: {e}")))?,
            auth_user,
        })
    }

    /// 本机直连客户端（CDP 调试口用；全站共享一个，不再每调用现建）。
    pub fn local_client(&self) -> &reqwest::Client {
        &self.local
    }

    async fn rpc(&self, jar: &CookieJar, method: &str, body: serde_json::Value) -> RpcVerdict {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let response = self
            .client
            .post(format!("{ENDPOINT}{method}"))
            .header("Authorization", jar.authorization(now))
            .header("Cookie", jar.cookie_header())
            .header("Content-Type", "application/json+protobuf")
            .header("X-Goog-Api-Key", API_KEY)
            .header("X-Goog-AuthUser", self.auth_user.to_string())
            .header("X-User-Agent", "colab-web")
            .header("Origin", COLAB_ORIGIN)
            .header("Referer", "https://colab.research.google.com/")
            .body(body.to_string())
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => return RpcVerdict::Failed(format!("{error}")),
        };
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        match status {
            200 => RpcVerdict::Ok(serde_json::from_str(&text).unwrap_or(json!(null))),
            401 | 403 => RpcVerdict::AuthDead,
            _ => RpcVerdict::Failed(format!("RuntimeService.{method} HTTP {status}: {}", &text[..text.len().min(200)])),
        }
    }

    /// 列出当前全部会话。body 形状来自捕获：[null, null, null, 1]
    pub async fn list_assignments(&self, jar: &CookieJar) -> RpcVerdict {
        self.rpc(jar, "ListAssignments", json!([null, null, null, 1])).await
    }

    /// 查单个会话。body 形状来自捕获
    pub async fn get_assignment(&self, jar: &CookieJar, name: &str) -> RpcVerdict {
        self.rpc(
            jar,
            "GetAssignment",
            json!([name, null, null, null, 1, 1, null, 1, null, ["CLIENT_AGENT_WEB"]]),
        )
        .await
    }

    /// 杀会话：实测 body 就是 ["名字"]
    pub async fn delete_assignment(&self, jar: &CookieJar, name: &str) -> RpcVerdict {
        self.rpc(jar, "DeleteAssignment", json!([name])).await
    }

    /// 生死校验 + 续命：敲 UserInfoService/GetUserInfo（捕获中见过该端点）。
    /// 200 = 会话活着；401/403 = 确证死亡；其它 = 网络层问题，不当生死判据。
    /// 返回验活后**接住新票的罐子**（调用方回写持久化，罐子即自续命）。
    pub async fn user_info_alive(&self, jar: &CookieJar) -> (RpcVerdict, CookieJar) {
        let mut updated = jar.clone();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let response = self
            .client
            .post("https://colab.clients6.google.com/$rpc/google.internal.colab.v1.UserInfoService/GetUserInfo")
            .header("Authorization", jar.authorization(now))
            .header("Cookie", jar.cookie_header())
            .header("Content-Type", "application/json+protobuf")
            .header("X-Goog-Api-Key", API_KEY)
            .header("X-Goog-AuthUser", self.auth_user.to_string())
            .header("Origin", COLAB_ORIGIN)
            .header("Referer", "https://colab.research.google.com/")
            .body("[]")
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => return (RpcVerdict::Failed(format!("{error}")), updated),
        };
        merge_set_cookies(&mut updated, &response);
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let verdict = match status {
            200 => RpcVerdict::Ok(serde_json::from_str(&text).unwrap_or(json!(null))),
            401 | 403 => RpcVerdict::AuthDead,
            _ => RpcVerdict::Failed(format!("GetUserInfo HTTP {status}: {}", &text[..text.len().min(200)])),
        };
        (verdict, updated)
    }

    /// 会话身份：抓 colab 首页 HTML 挑裸邮箱。识别不了返回 None。
    pub async fn fetch_email(&self, jar: &CookieJar) -> Option<String> {
        let response = self
            .client
            .get(COLAB_ORIGIN)
            .header("Cookie", jar.cookie_header())
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36 Edg/155.0.0.0",
            )
            .send()
            .await
            .ok()?;
        if response.status().as_u16() != 200 {
            return None;
        }
        let text = response.text().await.ok()?;
        pick_email(&text)
    }
}

/// 从 HTML 里挑会话自己的裸邮箱：取最短候选，且其余候选都必须包含它——
/// 同地址的前缀变体满足这条；多账号浏览器的首页会把账号切换器里**别人家**
/// 的邮箱也嵌进来（2026-10-11 实锤：suqiann/sumuxue 等长平局认错人），此时
/// 宁缺毋滥返回 None（显示名走名称牌，不依赖它）。
fn pick_email(html: &str) -> Option<String> {
    let re = regex::Regex::new(r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-z]{2,}").ok()?;
    let candidates: std::collections::BTreeSet<&str> =
        re.find_iter(html).map(|m| m.as_str()).collect();
    let shortest = candidates.iter().min_by_key(|email| email.len())?;
    if candidates.iter().all(|email| email.contains(*shortest)) {
        Some(shortest.to_lowercase())
    } else {
        None
    }
}

/// 从 ListAssignments / GetAssignment / CreateAssignment 的响应里拽会话。
/// 三者响应元素同构（实捕获）；ListAssignments 外层多套一层数组。
/// 元素布局：[0]=短名, [4]=[JWT, [TTL秒], 运行时URL], 末位=长名（实捕获在第 10 位）。
pub fn assignments_from_raw(raw: &serde_json::Value) -> Vec<Assignment> {
    raw.as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let short_name = entry.get(0)?.as_str()?.to_string();
                    if short_name.is_empty() {
                        return None;
                    }
                    let name = entry
                        .get(10)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            entry.as_array().and_then(|a| a.iter().rev().find_map(|v| v.as_str()))
                        })
                        .unwrap_or(&short_name)
                        .to_string();
                    let runtime_url = entry
                        .get(4)
                        .and_then(|v| v.get(2))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    Some(Assignment {
                        name,
                        short_name,
                        runtime_url,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sapisidhash_matches_reference_vector() {
        // 参考实现（colab-pilot auth.ts，Node crypto）对同一输入的输出
        let jar = CookieJar {
            SAPISID: "aSAPISID".into(),
            __Secure_1PSID: "p1value".into(),
            __Secure_3PSID: "p3value".into(),
            extra: vec![],
        };
        let header = jar.authorization(1_700_000_000);
        // SHA1("1700000000 aSAPISID https://colab.research.google.com") 等
        assert!(header.starts_with("SAPISIDHASH 1700000000_"));
        assert!(header.contains(" SAPISID1PHASH 1700000000_"));
        assert!(header.contains(" SAPISID3PHASH 1700000000_"));
        // 手工算一遍第一段哈希防搬运走样
        let mut sha = Sha1::new();
        sha.update(b"1700000000 aSAPISID https://colab.research.google.com");
        assert!(header.contains(&format!("SAPISIDHASH 1700000000_{}", hex(&sha.finalize()))));
    }

    #[test]
    fn pick_email_prefers_unambiguous_bare_address() {
        // 同地址的前缀变体：最短的裸地址被其余候选包含 → 可信
        let html = r#""p-user@gmail.com" "user@gmail.com" "k-user@gmail.com""#;
        assert_eq!(pick_email(html).as_deref(), Some("user@gmail.com"));
        // 多账号浏览器的账号切换器：两个真不同的邮箱（2026-10-11 实锤，
        // suqiann/sumuxue 等长平局认错人）→ 宁缺毋滥
        let html = r#""mr.suqiann@gmail.com" "mr.sumuxue@gmail.com""#;
        assert_eq!(pick_email(html), None);
        // 一个邮箱都没有
        assert_eq!(pick_email("<html>没有邮箱</html>"), None);
    }

    #[test]
    fn assignments_pull_names_from_protobuf_json() {
        // 2026-10-11 实捕获（CreateAssignment/GetAssignment 200 同构，
        // ListAssignments 外层多套一层数组）——两个名字的分工在此锁死
        let raw = serde_json::json!([[
            "m-s-kkb-usw1c1-101j4vndp3km1", 0, 1, "NONE",
            ["eyJhbGciOiJFUzI1NiJ9.xxx", ["3600"],
             "https://8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev"],
            ["3600"], 0, null, 1, "", "evTed2E6DnGmGrxUBgOYEnqipKTgpVXDKfMNbcs2RKc."
        ]]);
        let first = &assignments_from_raw(&raw)[0];
        assert_eq!(first.short_name, "m-s-kkb-usw1c1-101j4vndp3km1", "短名=删除钥匙");
        assert_eq!(first.name, "evTed2E6DnGmGrxUBgOYEnqipKTgpVXDKfMNbcs2RKc.", "长名=GetAssignment 钥匙");
        assert_eq!(
            first.runtime_url.as_deref(),
            Some("https://8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev"),
        );
        assert!(assignments_from_raw(&serde_json::json!([])).is_empty(), "空列表");
    }
}
