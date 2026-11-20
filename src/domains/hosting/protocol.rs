//! hosting 域·协议层：Google 前端标准认证（SAPISIDHASH）+ Colab RuntimeService RPC。
//!
//! Authorization 头由 cookie 罐纯本地推导，浏览器无需在场——验活、列会话、
//! 杀会话、认邮箱全部走这条纯协议路。形状来自 2026-10 三轮协议捕获
//!（`归档/plove-backend-2026-11-09/src/domains/hosting/protocol.rs`）：
//!   Authorization: SAPISIDHASH <ts>_<h1> SAPISID1PHASH <ts>_<h2> SAPISID3PHASH <ts>_<h3>
//!   h(n) = SHA1("<ts> <cookie值> <origin>")
//!
//! 出口必须与账号浏览器同一条 IP：调用方传槽位 mihomo 内核的 mixed 端口，
//! Google 对「同一会话换 IP」很敏感（CookieMismatch 的假凶之一）。
//!
//! 生死判定严格三分：200 活 / 401·403 确证死 / 其它一律算网络问题——
//! 绝不拿网络故障当生死判据。

use std::time::Duration;

use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use super::model::CookieJar;

pub const COLAB_ORIGIN: &str = "https://colab.research.google.com";
// colab 前端内置公共 key（2026-10-14 从活体流量重新捕获）。旧 key
// AIzaSyA2Bvnt… 已被谷歌退役，带它一律 401 "missing authentication
// credential"——与票的死活无关，判死之前先怀疑 key（坑 10）。
pub const API_KEY: &str = "AIzaSyCN_sSPJMpYrAzC5AtTrltNC8oRmLtoqBk";
const RPC_BASE: &str = "https://colab.clients6.google.com/$rpc/google.internal.colab.v1.";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/157.0.0.0 Safari/537.36";

/// 协议层失败分类：与 kernel 的 ApiError 解耦，调用方按语义映射状态码。
#[derive(Debug, Clone)]
pub enum ProtocolError {
    /// 客户端构建失败（代理配置无效等）：域装配期就该发现
    Client(String),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Client(message) => write!(f, "协议客户端构建失败：{message}"),
        }
    }
}

/// 一次 RPC 的判定结果。三分制：Ok 活、AuthDead 确证死、Failed 其它。
pub enum RpcVerdict {
    Ok(Value),
    /// 401/403：会话确证死亡（与网络故障严格区分）
    AuthDead,
    /// 其它状态码/网络错误：如实透传，不当生死判据
    Failed(String),
}

/// Colab 的一个运行时会话。两个名字各有分工（2026-10-11 全生命周期实捕获）：
/// `short_name` 是 **DeleteAssignment 的钥匙**（机型/区域编码在名字里，
/// 如 gpu-t4-s-kkb-euw4c0 = T4 @ europe-west4）；`name`（长名）是
/// **GetAssignment 的钥匙**。`runtime_url` 是运行时基地址——kernelspecs /
/// sessions / 内核 WS 全住它家。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub name: String,
    pub short_name: String,
    pub runtime_url: Option<String>,
    /// 内核 WS 的 `colab-runtime-proxy-token`（TTL 3600 秒，随 ListAssignments 刷新）
    pub jwt: Option<String>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Cookie 头：三段主力 + 杂项全量回传。
/// 罐里只该有 .google.com 与 colab 本域（收割时已滤），混入别域同名票
/// （.youtube.com 等）会让服务端取错一份值、SAPISIDHASH 对不上 → 401（坑 11）。
pub fn cookie_header(jar: &CookieJar) -> String {
    let mut parts = vec![
        format!("SAPISID={}", jar.sapisid),
        format!("__Secure-1PSID={}", jar.secure_1psid),
        format!("__Secure-3PSID={}", jar.secure_3psid),
    ];
    parts.extend(jar.extra.iter().map(|(k, v)| format!("{k}={v}")));
    parts.join("; ")
}

/// colab.clients6 RPC 所需的 Authorization 头（SAPISIDHASH 三重哈希）。
pub fn authorization(jar: &CookieJar, now_unix_secs: u64) -> String {
    let ts = now_unix_secs.to_string();
    let origin = COLAB_ORIGIN;
    let hash = |value: &str| {
        let mut sha = Sha1::new();
        sha.update(format!("{ts} {value} {origin}").as_bytes());
        hex(&sha.finalize())
    };
    format!(
        "SAPISIDHASH {ts}_{} SAPISID1PHASH {ts}_{} SAPISID3PHASH {ts}_{}",
        hash(&jar.sapisid),
        hash(&jar.secure_1psid),
        hash(&jar.secure_3psid),
    )
}

/// 续杯：谷歌每次响应的 Set-Cookie 里都下发新令牌（活卡的「换卡」动作）。
/// 接住并进罐子，罐子就自己参与轮换——随验活顺手续命，无独立循环。
/// 空值 = 谷歌在销卡，从杂项里移除。
pub fn merge_set_cookies(jar: &mut CookieJar, response: &reqwest::Response) {
    for cookie in response.headers().get_all(reqwest::header::SET_COOKIE) {
        let Ok(raw) = cookie.to_str() else { continue };
        let Some((name, rest)) = raw.split_once('=') else { continue };
        let name = name.trim();
        let value = rest.split(';').next().unwrap_or("").trim().to_string();
        if value.is_empty() {
            match name {
                "SAPISID" => jar.sapisid.clear(),
                "__Secure-1PSID" => jar.secure_1psid.clear(),
                "__Secure-3PSID" => jar.secure_3psid.clear(),
                _ => {
                    jar.extra.remove(name);
                }
            }
            continue;
        }
        match name {
            "SAPISID" => jar.sapisid = value,
            "__Secure-1PSID" => jar.secure_1psid = value,
            "__Secure-3PSID" => jar.secure_3psid = value,
            _ => {
                jar.extra.insert(name.to_string(), value);
            }
        }
    }
}

/// 协议客户端：一个 HTTP 客户端（可带槽位代理）+ auth_user 序号。
/// 每个账号一个实例，proxy 取该账号槽位内核的 mixed 端口。
pub struct ProtocolClient {
    client: reqwest::Client,
    auth_user: u32,
}

impl ProtocolClient {
    /// `proxy` = 槽位内核 mixed 端口（`127.0.0.1:292xx`）。None = 直连
    /// （仅测试/无代理环境；生产必须走代理，国内直连必死——坑 1）。
    pub fn new(proxy: Option<&str>, auth_user: u32) -> Result<Self, ProtocolError> {
        let mut builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            // 显式代理：不走系统环境变量，出口由调用方决定
            .no_proxy()
            // 这两个端点只认 HTTP/1.1：reqwest 默认协商 h2，会拿到
            // Google 的 404 错误页（实测 2026-11-18）
            .http1_only();
        if let Some(url) = proxy {
            let parsed = reqwest::Proxy::all(format!("http://{url}"))
                .map_err(|e| ProtocolError::Client(format!("代理配置无效（{url}）：{e}")))?;
            builder = builder.proxy(parsed);
        }
        let client = builder
            .build()
            .map_err(|e| ProtocolError::Client(e.to_string()))?;
        Ok(Self { client, auth_user })
    }

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    async fn rpc(&self, jar: &CookieJar, method: &str, body: Value) -> RpcVerdict {
        let url = format!("{RPC_BASE}{method}");
        let response = self
            .client
            .post(&url)
            .header("Authorization", authorization(jar, Self::now_secs()))
            .header("Cookie", cookie_header(jar))
            .header("Content-Type", "application/json+protobuf")
            .header("X-Goog-Api-Key", API_KEY)
            .header("X-Goog-AuthUser", self.auth_user.to_string())
            .header("X-User-Agent", "colab-web")
            .header("Origin", COLAB_ORIGIN)
            .header("Referer", format!("{COLAB_ORIGIN}/"))
            .header("User-Agent", UA)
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
            200 => RpcVerdict::Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
            401 | 403 => RpcVerdict::AuthDead,
            _ => RpcVerdict::Failed(format!(
                "{url} HTTP {status}: {}",
                &text[..text.len().min(120)]
            )),
        }
    }

    /// 列出当前全部会话。body 形状来自捕获：[null, null, null, 1]
    pub async fn list_assignments(&self, jar: &CookieJar) -> RpcVerdict {
        self.rpc(jar, "RuntimeService/ListAssignments", json!([null, null, null, 1])).await
    }

    /// 查单个会话。第 5 位（索引 5）必须是 0，写 1 会 404（实捕获校准）。
    pub async fn get_assignment(&self, jar: &CookieJar, name: &str) -> RpcVerdict {
        self.rpc(
            jar,
            "RuntimeService/GetAssignment",
            json!([name, null, null, null, 1, 0, null, 1, null, ["CLIENT_AGENT_WEB"]]),
        )
        .await
    }

    /// 杀会话：body 就是 ["短名"]——长名会 404（实捕获校准）。
    pub async fn delete_assignment(&self, jar: &CookieJar, short_name: &str) -> RpcVerdict {
        self.rpc(jar, "RuntimeService/DeleteAssignment", json!([short_name])).await
    }

    /// 生死校验 + 续命：GetUserInfo 200 = 活、401/403 = 确证死、其它 = 网络问题。
    /// 返回**接住新票的罐子**（调用方回写持久化，罐子即自续命）。
    pub async fn user_info_alive(&self, jar: &CookieJar) -> (RpcVerdict, CookieJar) {
        let mut updated = jar.clone();
        let response = self
            .client
            .post(format!("{RPC_BASE}UserInfoService/GetUserInfo"))
            .header("Authorization", authorization(jar, Self::now_secs()))
            .header("Cookie", cookie_header(jar))
            .header("Content-Type", "application/json+protobuf")
            .header("X-Goog-Api-Key", API_KEY)
            .header("X-Goog-AuthUser", self.auth_user.to_string())
            .header("Origin", COLAB_ORIGIN)
            .header("Referer", format!("{COLAB_ORIGIN}/"))
            .header("User-Agent", UA)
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
            200 => RpcVerdict::Ok(serde_json::from_str(&text).unwrap_or(Value::Null)),
            401 | 403 => RpcVerdict::AuthDead,
            _ => RpcVerdict::Failed(format!(
                "GetUserInfo HTTP {status}: {}",
                &text[..text.len().min(200)]
            )),
        };
        (verdict, updated)
    }

    /// 会话身份：抓 colab 首页 HTML 挑裸邮箱。识别不了返回 None。
    pub async fn fetch_email(&self, jar: &CookieJar) -> Option<String> {
        let response = self
            .client
            .get(COLAB_ORIGIN)
            .header("Cookie", cookie_header(jar))
            .header("User-Agent", UA)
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
/// 的邮箱也嵌进来（实锤：suqiann/sumuxue 等长平局认错人），此时宁缺毋滥
/// 返回 None（显示名走名称牌，不依赖它）。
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
pub fn assignments_from_raw(raw: &Value) -> Vec<Assignment> {
    // 响应形状有两种（实捕获）：
    // - ListAssignments：`[[a1, a2, ...]]`（外层再包一层数组，2026-11-18 实测）
    // - GetAssignment / CreateAssignment：`[a1]`（只包一层）
    // 判断依据：剥一层后第一项还是数组 → 前者；否则后者。
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let entries: Vec<&Value> = match items.first() {
        Some(first)
            if first.is_array()
                && first
                    .get(0)
                    .map(|v| v.is_array())
                    .unwrap_or(false) =>
        {
            // [[a1, a2]] → [a1, a2]
            first.as_array().map(|inner| inner.iter().collect()).unwrap_or_default()
        }
        _ => items.iter().collect(),
    };
    entries
        .iter()
        .filter_map(|entry| {
            let short_name = entry.get(0)?.as_str()?.to_string();
            if short_name.is_empty() {
                return None;
            }
            let name = entry
                .get(10)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    entry
                        .as_array()
                        .and_then(|a| a.iter().rev().find_map(Value::as_str))
                })
                .unwrap_or(&short_name)
                .to_string();
            let runtime_url = entry
                .get(4)
                .and_then(|v| v.get(2))
                .and_then(Value::as_str)
                .map(str::to_string);
            let jwt = entry
                .get(4)
                .and_then(|v| v.get(0))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(Assignment {
                name,
                short_name,
                runtime_url,
                jwt,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jar() -> CookieJar {
        let mut jar = CookieJar::default();
        jar.sapisid = "aSAPISID".into();
        jar.secure_1psid = "p1value".into();
        jar.secure_3psid = "p3value".into();
        jar
    }

    #[test]
    fn sapisidhash_matches_reference_vector() {
        let header = authorization(&jar(), 1_700_000_000);
        // SHA1("1700000000 aSAPISID https://colab.research.google.com") 手工算一遍防走样
        let mut sha = Sha1::new();
        sha.update(b"1700000000 aSAPISID https://colab.research.google.com");
        assert!(header.starts_with(&format!(
            "SAPISIDHASH 1700000000_{}",
            hex(&sha.finalize())
        )));
        assert!(header.contains(" SAPISID1PHASH 1700000000_"));
        assert!(header.contains(" SAPISID3PHASH 1700000000_"));
    }

    #[test]
    fn cookie_header_carries_trio_and_extra() {
        let mut jar = jar();
        jar.extra.insert("SID".into(), "sidval".into());
        let header = cookie_header(&jar);
        assert!(header.contains("SAPISID=aSAPISID"));
        assert!(header.contains("__Secure-1PSID=p1value"));
        assert!(header.contains("__Secure-3PSID=p3value"));
        assert!(header.contains("SID=sidval"));
    }

    #[test]
    fn assignments_pull_names_from_protobuf_json() {
        // 2026-10-11 实捕获（CreateAssignment/GetAssignment 200 同构，
        // ListAssignments 外层多套一层数组）
        // ListAssignments 实测是三层：[[[assignment]]]
        let raw = json!([[[
            "m-s-kkb-usw1c1-101j4vndp3km1", 0, 1, "NONE",
            ["eyJhbGciOiJFUzI1NiJ9.xxx", ["3600"],
             "https://8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev"],
            ["3600"], 0, null, 1, "", "evTed2E6DnGmGrxUBgOYEnqipKTgpVXDKfMNbcs2RKc."
        ]]]);
        let first = &assignments_from_raw(&raw)[0];
        assert_eq!(first.short_name, "m-s-kkb-usw1c1-101j4vndp3km1", "短名=删除钥匙");
        assert_eq!(first.name, "evTed2E6DnGmGrxUBgOYEnqipKTgpVXDKfMNbcs2RKc.", "长名=GetAssignment 钥匙");
        assert_eq!(
            first.runtime_url.as_deref(),
            Some("https://8080-m-s-kkb-usw1c1-101j4vndp3km1-c.us-west1-1.prod.colab.dev")
        );
        assert!(assignments_from_raw(&json!([])).is_empty(), "空列表");
    }

    #[test]
    fn pick_email_prefers_unambiguous_bare_address() {
        // 同地址的前缀变体：最短的裸地址被其余候选包含 → 可信
        let html = r#""p-user@gmail.com" "user@gmail.com" "k-user@gmail.com""#;
        assert_eq!(pick_email(html).as_deref(), Some("user@gmail.com"));
        // 多账号浏览器把别人家邮箱嵌进页面 → 宁缺毋滥
        let html = r#""mr.suqiann@gmail.com" "mr.sumuxue@gmail.com""#;
        assert_eq!(pick_email(html), None);
        assert_eq!(pick_email("<html>没有邮箱</html>"), None);
    }

    #[test]
    fn rpc_paths_carry_service_name() {
        // 2026-11-18 实测踩过：RPC_BASE 以 `v1.` 结尾，调用处只传方法名会拼成
        // `...v1.ListAssignments` → Google 直接回 404 错误页（不是 401）。
        assert!(RPC_BASE.ends_with(".v1."));
        assert_eq!(
            format!("{RPC_BASE}RuntimeService/ListAssignments"),
            "https://colab.clients6.google.com/$rpc/google.internal.colab.v1.RuntimeService/ListAssignments"
        );
    }

    #[test]
    fn invalid_proxy_is_reported_at_construction() {
        assert!(ProtocolClient::new(Some("不是 URL"), 0).is_err());
        assert!(ProtocolClient::new(Some("127.0.0.1:29201"), 0).is_ok());
        assert!(ProtocolClient::new(None, 0).is_ok());
    }
}
