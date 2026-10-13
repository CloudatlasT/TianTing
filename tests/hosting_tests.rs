//! hosting 域测试：罐解析/收割归一的纯逻辑 + 端点门槛（管理员会话）。
//! 真谷歌生死判定不进单测（要真凭据），协议形状由 protocol.rs 内联向量锁。

use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::path::Path;
use std::sync::Arc;
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::hosting::daemon::parse_account_pairs;
use tianting::domains::hosting::handlers::{build_jar, given_name, jar_from_cookies, sanitize_display_name};
use tianting::domains::hosting::protocol::CookieJar;
use tianting::domains::hosting::daemon::CdpCookie;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{MailDeliveryError, Mailer};
use tianting::kernel::limiter::AuthRateLimiter;
use tower::ServiceExt;

pub struct RecordingMailer {
    pub sent: std::sync::Mutex<Vec<(String, String, String)>>,
}

impl RecordingMailer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sent: std::sync::Mutex::new(Vec::new()),
        })
    }
}

impl Mailer for RecordingMailer {
    fn ready(&self) -> bool {
        true
    }
    fn send_code(
        &self,
        email: &str,
        code: &str,
        display_name: &str,
    ) -> Result<(), MailDeliveryError> {
        self.sent
            .lock()
            .expect("test mailer lock")
            .push((email.to_string(), code.to_string(), display_name.to_string()));
        Ok(())
    }
}

fn harness() -> axum::Router {
    let directory = tempfile::tempdir().expect("temp dir");
    // TempDir 释放即删：本 harness 只测门槛（401），不需要活到断言之后
    let state = AppState::new(
        Arc::new(IdentityStore::new(&directory.path().join("id.sqlite3")).expect("store")),
        Arc::new(AuthRateLimiter::new(100, 60.0)),
        RecordingMailer::new() as Arc<dyn Mailer>,
        Arc::new(
            CheckinStore::new(&directory.path().join("checkin.sqlite3"), Path::new("public"))
                .expect("checkin"),
        ),
        Arc::new(DocsStore::new(&directory.path().join("docs.sqlite3")).expect("docs")),
        None,
        "avum.cc",
        Path::new("public").to_path_buf(),
    );
    create_router(state)
}

async fn send(router: &axum::Router, request: Request) -> (axum::http::StatusCode, serde_json::Value) {
    let response = router.clone().oneshot(request).await.expect("responds");
    let status = response.status();
    let body = response.into_body().collect().await.expect("body").to_bytes();
    let json = serde_json::from_slice(&body).unwrap_or(serde_json::json!(null));
    (status, json)
}

// ---------- 纯逻辑 ----------

#[test]
fn build_jar_accepts_paste_object_and_filters_editor_arrays() {
    // 面板路径：解析后的罐对象（plove-blank.js 已滤一道，这里宽容收）
    let object = serde_json::json!({
        "SAPISID": "a", "__Secure-1PSID": "b", "__Secure-3PSID": "c",
        "extra": { "NID": "n" }
    });
    let jar = build_jar(&object).expect("object jar");
    assert_eq!(jar.SAPISID, "a");
    assert_eq!(jar.__Secure_1PSID, "b");
    assert_eq!(jar.extra, vec![("NID".to_string(), "n".to_string())]);

    // 扩展路径：Cookie-Editor 数组，.google.com.sg 寄生副本必须被拒
    let array = serde_json::json!([
        { "name": "SAPISID", "value": "good", "domain": ".google.com" },
        { "name": "__Secure-1PSID", "value": "p1", "domain": ".google.com" },
        { "name": "SAPISID", "value": "parasite", "domain": ".google.com.sg" },
        { "name": "OTZ", "value": "z", "domain": ".google.com" }
    ]);
    let jar = build_jar(&array).expect("array jar");
    assert_eq!(jar.SAPISID, "good", "寄生副本不得混入");
    assert_eq!(jar.extra.len(), 1);

    // 三主力不全：None（面板白灯语义）
    assert!(build_jar(&serde_json::json!({"SAPISID": "only"})).is_none());
    assert!(build_jar(&serde_json::json!("not an object")).is_none());
}

#[test]
fn given_name_strips_surname_from_profile_name() {
    // 谷歌资料名的两种排法：名+姓（zh-CN 弹窗「沐雪 苏」）与姓+名（苏沐雪）
    assert_eq!(given_name("沐雪 苏"), "沐雪");
    assert_eq!(given_name("苏沐雪"), "沐雪");
    // 拿不准就原样返回——去错了比不去糟
    assert_eq!(given_name("Muxue"), "Muxue");
    assert_eq!(given_name("苏"), "苏");
}

#[test]
fn account_pairs_pair_names_with_emails() {
    let text = "Google 账号\n沐雪\nmr.sumuxue@gmail.com\n苏迁安\nmr.suqiann@gmail.com\n管理";
    let pairs = parse_account_pairs(text);
    assert_eq!(
        pairs,
        vec![
            ("沐雪".to_string(), "mr.sumuxue@gmail.com".to_string()),
            ("苏迁安".to_string(), "mr.suqiann@gmail.com".to_string()),
        ]
    );
}

#[test]
fn unpack_profile_extracts_and_blocks_traversal() {
    use std::io::Write as _;
    use tianting::domains::hosting::accounts::AccountStore;

    fn make_tgz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, *content).unwrap();
        }
        let inner = builder.into_inner().unwrap();
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::copy(&mut inner.as_slice(), &mut enc).unwrap();
        enc.finish().unwrap()
    }

    let dir = tempfile::tempdir().expect("temp");
    let store = AccountStore::new(dir.path().to_path_buf());
    let dest = dir.path().join("dest").join("profile");

    // 含 .. 的包必须整包拒收（builder 不肯写 .. 路径，先造好 tar 再等长篡改字节）
    let mut builder = tar::Builder::new(Vec::new());
    let content = b"hello";
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    builder
        .append_data(&mut header, "profile/Default/Network/Cookies", &content[..])
        .unwrap();
    let mut raw = builder.into_inner().unwrap();
    for i in 0..raw.len().saturating_sub(15) {
        if &raw[i..i + 15] == b"profile/Default" {
            raw[i..i + 15].copy_from_slice(b"profile/../evil");
            break;
        }
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::copy(&mut raw.as_slice(), &mut enc).unwrap();
    let evil_tgz = enc.finish().unwrap();
    assert!(store.unpack_profile(&evil_tgz, &dest).is_err());
    assert!(!dest.join("evil.txt").exists());

    // 合法包正常解出（顶层 profile/ 前缀剥掉）
    let good_tgz = make_tgz(&[("profile/Default/Network/Cookies", b"hello")]);
    let count = store.unpack_profile(&good_tgz, &dest).expect("解包成功");
    assert!(count >= 1);
    assert!(dest.join("Default/Network/Cookies").exists());
}

#[test]
fn display_name_sanitizes_like_a_label() {
    // 名称牌是短标签：去首尾空白、禁空、限 32 字
    assert_eq!(
        sanitize_display_name("  苏迁安的主机  ").as_deref(),
        Some("苏迁安的主机")
    );
    assert_eq!(sanitize_display_name("   "), None);
    assert_eq!(sanitize_display_name(""), None);
    assert_eq!(sanitize_display_name(&"长".repeat(33)), None);
    assert!(sanitize_display_name(&"长".repeat(32)).is_some());
}

#[test]
fn jar_from_cookies_honors_domain_gate() {
    let cookies = vec![
        CdpCookie { name: "SAPISID".into(), value: "s".into(), domain: ".google.com".into() },
        CdpCookie { name: "__Secure-1PSID".into(), value: "p1".into(), domain: ".google.com".into() },
        CdpCookie { name: "__Secure-3PSID".into(), value: "p3".into(), domain: ".google.com".into() },
        CdpCookie { name: "SID".into(), value: "x".into(), domain: ".google.com.sg".into() },
        CdpCookie { name: "HSID".into(), value: "h".into(), domain: ".google.com".into() },
    ];
    let jar = jar_from_cookies(cookies);
    assert_eq!(jar.SAPISID, "s");
    assert_eq!(jar.__Secure_1PSID, "p1");
    assert!(jar.extra.iter().any(|(k, v)| k == "HSID" && v == "h"));
    assert!(!jar.extra.iter().any(|(k, _)| k == "SID"), "寄生域剔除");
}

#[test]
fn runtime_failure_maps_to_api_contract_by_kind() {
    use tianting::domains::hosting::RuntimeFailure;

    // 四类失败按类别映射契约：类别丢失后 handlers 只能解析字符串猜
    let protocol = RuntimeFailure::Protocol("代理配置无效".into());
    let api = protocol.to_api();
    assert_eq!(api.status_code, 503);
    assert_eq!(api.code, "hosting_unavailable");

    let wsl = RuntimeFailure::Wsl("WSL 里没有任何发行版".into());
    let api = wsl.to_api();
    assert_eq!(api.status_code, 503);
    assert_eq!(api.code, "wsl_missing");

    let daemon = RuntimeFailure::Daemon("CDP 响应超时".into());
    let api = daemon.to_api();
    assert_eq!(api.status_code, 502);
    assert_eq!(api.code, "daemon_error");
    assert_eq!(api.message, "CDP 响应超时", "细节原样透传");

    let upstream = RuntimeFailure::Upstream("GetUserInfo HTTP 500".into());
    let api = upstream.to_api();
    assert_eq!(api.status_code, 502);
    assert_eq!(api.code, "upstream_error");

    // Display 保留人类可读细节（日志/NDJSON 用）
    assert_eq!(daemon.to_string(), "CDP 响应超时");
}

#[tokio::test]
async fn headless_spawn_survives_unicode_profile_path() {
    // 2026-10-11 事故回归：有头 × 中文 profile 路径会触发 Edge 单例转交
    // （启动被塞进用户已开着的浏览器，独立实例起不来）。headless 必须能带着
    // 中文路径独立起实例——灌种（seed_browser）全靠它。
    let Some(browser) = tianting::domains::hosting::daemon::detect_browser(None) else {
        return; // 无浏览器的环境跳过
    };
    let dir = tempfile::tempdir().expect("temp");
    let profile = dir.path().join("槽位1").join("profile");
    let port = 9387;
    tianting::domains::hosting::daemon::spawn_daemon(&browser, &profile, port, true)
        .await
        .expect("headless 实例应带着中文路径独立启动");
    assert!(tianting::domains::hosting::daemon::debug_alive(port).await);
    let _ = tianting::domains::hosting::daemon::close_daemon(port).await;
}

#[cfg(windows)]
#[tokio::test]
async fn wsl_dev_channel_spawn_and_stop() {
    // 单一路径的 dev 分支：browser="wsl:<发行版>" 经 WSL 拉起同构的 Linux
    // Chrome（与服务器同为 Linux 家族），收兵走 CDP 优雅关 + pkill 兜底。
    // 仅开发机可跑（需要 WSL + Linux Chrome）。
    // 前置初始化：9p（/mnt/c）上的全新 profile 在 setsid 脱离会话里首建易
    // 夭折（2026-10-14 实测），先前台建好再后台拉起——生产 ext4 无此坑。
    // ASCII 路径：wsl 参数链路上中文会烂（坑 9 同族）。
    let Some(browser) = tianting::domains::hosting::daemon::detect_browser(Some("wsl:Ubuntu-Tianting")) else {
        return;
    };
    let dir = tempfile::tempdir_in("data/wsl").expect("temp");
    let profile = dir.path().join("profile");
    let wsl_profile = profile
        .to_string_lossy()
        .replace('\\', "/")
        .replacen("C:/", "/mnt/c/", 1);
    let _ = std::process::Command::new("wsl").args([
        "-d", "Ubuntu-Tianting", "-u", "root", "-e", "bash", "-c",
        &format!(
            "timeout 8 google-chrome --user-data-dir='{wsl_profile}' --password-store=basic --no-first-run --no-sandbox --headless=new about:blank >/dev/null 2>&1; true"
        ),
    ]).status();
    let port = 9399;
    tianting::domains::hosting::daemon::spawn_daemon(&browser, &profile, port, true)
        .await
        .expect("wsl 通道应拉起 Linux Chrome");
    assert!(tianting::domains::hosting::daemon::debug_alive(port).await);
    tianting::domains::hosting::daemon::stop_daemon(Some(&browser), &profile, port)
        .await
        .expect("收兵应成功");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    assert!(!tianting::domains::hosting::daemon::debug_alive(port).await, "收兵后端口应已无主");
}

#[tokio::test]
async fn hosting_endpoints_require_admin_session() {
    let router = harness();
    let (status, body) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/api/hosting/accounts")
            .header("host", "avum.cc")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 401, "未登录一律 401: {body}");
    assert_eq!(body["error"]["code"], "unauthenticated");

    let (status, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/api/hosting/accounts/槽位1/jar")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "text/plain")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(status, 401, "粘贴录入同样过管理员门槛");

    // 屏窗 WS（screen）是登录窗本体——看得见画面、能打键鼠，比 cookie 罐敏感。
    // 它的门槛在签名上（Admin 提取器），错过就成全站唯一裸端点（实测漏过）。
    let (status, _) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/api/hosting/accounts/槽位1/screen")
            .header("host", "avum.cc")
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 401, "登录窗 WS 同样过管理员门槛，绝不裸奔");
}
