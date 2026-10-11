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
use tianting::domains::hosting::handlers::{build_jar, jar_from_cookies, sanitize_display_name};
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
}
