use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use tower::ServiceExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tianting::storage::{FortuneStore, IdentityStore, PloveStore};
use tianting::limiter::AuthRateLimiter;
use tianting::mail::{MailDeliveryError, Mailer};
use tianting::http::{create_router, AppState};

pub struct RecordingMailer {
    pub sent: Mutex<Vec<(String, String, String)>>,
}

impl RecordingMailer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            sent: Mutex::new(Vec::new()),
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
        self.sent.lock().expect("test mailer lock").push((
            email.to_string(),
            code.to_string(),
            display_name.to_string(),
        ));
        Ok(())
    }
}

pub struct TestHarness {
    _directory: tempfile::TempDir,
    pub router: axum::Router,
    pub mailer: Arc<RecordingMailer>,
    pub db_path: PathBuf,
}

pub fn harness(auth_limit: usize) -> TestHarness {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let plove_db_path = directory.path().join("test_plove.sqlite3");
    let store = IdentityStore::new(&db_path).expect("store");
    let plove_store = PloveStore::new(&plove_db_path).expect("plove store");
    let mailer = RecordingMailer::new();
    let state = AppState::new(
        Arc::new(store),
        Arc::new(FortuneStore::new(&db_path, Path::new("public")).expect("fortune store")),
        Arc::new(plove_store),
        Arc::new(AuthRateLimiter::new(auth_limit, 60.0)),
        mailer.clone(),
        "avum.cc",
        Path::new("public").to_path_buf(),
    );
    TestHarness {
        _directory: directory,
        router: create_router(state),
        mailer,
        db_path,
    }
}

pub struct Reply {
    pub status: axum::http::StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: axum::body::Bytes,
}

impl Reply {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("response is JSON")
    }

    pub fn error_code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    pub fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string())
    }
}

pub async fn send(router: &axum::Router, request: Request) -> Reply {
    let response = router
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    Reply {
        status,
        headers,
        body,
    }
}

pub fn json_post(path: &str, host: &str, origin: &str, payload: &str) -> Request {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("host", host)
        .header("origin", origin)
        .header("content-type", "application/json")
        .header("content-length", payload.len().to_string())
        .body(Body::from(payload.to_string()))
        .expect("request builds")
}

pub fn get(path: &str, host: &str) -> Request {
    Request::builder()
        .method("GET")
        .uri(path)
        .header("host", host)
        .body(Body::empty())
        .expect("request builds")
}

pub async fn issue_code(harness: &TestHarness, email: &str) -> String {
    let request = json_post(
        "/api/auth/email-code",
        "avum.cc",
        "https://avum.cc",
        &format!(r#"{{"email":"{email}"}}"#),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "email-code should succeed: {:?}", reply.body);
    let sent = harness.mailer.sent.lock().expect("sent lock").clone();
    sent.last().expect("code recorded").1.clone()
}

pub fn cookie_token(reply: &Reply, cookie_name: &str) -> Option<String> {
    reply
        .header("set-cookie")?
        .split(';')
        .next()?
        .strip_prefix(cookie_name)?
        .strip_prefix('=')
        .map(|value| value.to_string())
}

#[tokio::test]
async fn register_login_me_logout_round_trip() {
    let harness = harness(100);
    let code = issue_code(&harness, "12345678@qq.com").await;
    let request = json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"alice","password":"password123","email":"12345678@qq.com","code":"{code}"}}"#
        ),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);
    let user = reply.json()["user"].clone();
    assert_eq!(user["username"], "alice");
    assert!(user["createdAt"].is_string());
    assert!(user["id"].is_string());
    let cookie = reply.header("set-cookie").expect("session cookie");
    assert!(cookie.starts_with("__Host-avum_session="));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(cookie.contains("Path=/"));
    assert!(cookie.contains("Secure"));

    let token = cookie_token(&reply, "__Host-avum_session").expect("token");
    let request = Request::builder()
        .method("GET")
        .uri("/api/auth/me")
        .header("host", "avum.cc")
        .header("cookie", format!("__Host-avum_session={token}"))
        .body(Body::empty())
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["user"]["username"], "alice");

    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://avum.cc",
        r#"{"username":"12345678@qq.com","password":"password123"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);

    let request = json_post(
        "/api/auth/logout",
        "avum.cc",
        "https://avum.cc",
        "{}",
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200);
    assert!(reply.header("set-cookie").unwrap().contains("Max-Age=0"));
}

#[tokio::test]
async fn me_without_session_is_unauthenticated() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/api/auth/me", "avum.cc")).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error_code(), "unauthenticated");
}

#[tokio::test]
async fn root_redirects_to_login() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/", "avum.cc")).await;
    assert_eq!(reply.status, 302);
    assert_eq!(reply.header("location").as_deref(), Some("/login"));
}

#[tokio::test]
async fn login_page_and_assets_are_served() {
    let harness = harness(100);
    for (path, media) in [
        ("/login", "text/html; charset=utf-8"),
        ("/login/", "text/html; charset=utf-8"),
        ("/assets/login-background.css", "text/css; charset=utf-8"),
        ("/assets/login-background.js", "text/javascript; charset=utf-8"),
        ("/assets/loading-overlay.css", "text/css; charset=utf-8"),
        ("/assets/loading-overlay.js", "text/javascript; charset=utf-8"),
        ("/assets/plove.css", "text/css; charset=utf-8"),
        ("/assets/plove-boot.js", "text/javascript; charset=utf-8"),
        ("/assets/plove-live-preview.js", "text/javascript; charset=utf-8"),
        ("/assets/vendor/cm-core.js", "text/javascript; charset=utf-8"),
        ("/assets/comet-card.css", "text/css; charset=utf-8"),
        ("/assets/comet-card.js", "text/javascript; charset=utf-8"),
    ] {
        let reply = send(&harness.router, get(path, "avum.cc")).await;
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(reply.header("content-type").as_deref(), Some(media));
    }
    let reply = send(&harness.router, get("/assets/comet-day.webp", "avum.cc")).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type").as_deref(), Some("image/webp"));
}

#[tokio::test]
async fn plove_page_is_served() {
    let harness = harness(100);
    for path in ["/plove", "/plove/"] {
        let reply = send(&harness.router, get(path, "avum.cc")).await;
        assert_eq!(reply.status, 200, "{path}");
        assert_eq!(
            reply.header("content-type").as_deref(),
            Some("text/html; charset=utf-8")
        );
    }
}

#[tokio::test]
async fn unknown_paths_return_json_not_found() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/nope", "avum.cc")).await;
    assert_eq!(reply.status, 404);
    assert_eq!(reply.error_code(), "not_found");
}

#[tokio::test]
async fn wrong_method_is_method_not_allowed() {
    let harness = harness(100);
    let request = json_post("/api/auth/me", "avum.cc", "https://avum.cc", "{}");
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 405);
    assert_eq!(reply.error_code(), "method_not_allowed");
}

#[tokio::test]
async fn mismatched_origin_is_rejected() {
    let harness = harness(100);
    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://evil.example.com",
        r#"{"username":"alice","password":"password123"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 403);
    assert_eq!(reply.error_code(), "invalid_origin");
}

#[tokio::test]
async fn unknown_host_is_invalid() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/", "sub.avum.cc")).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.error_code(), "invalid_host");
}

#[tokio::test]
async fn non_json_content_type_is_unsupported() {
    let harness = harness(100);
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/login")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "text/plain")
        .body(Body::from("{}"))
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 415);
    assert_eq!(reply.error_code(), "unsupported_media_type");
}

#[tokio::test]
async fn oversized_body_is_rejected() {
    let harness = harness(100);
    let big = "x".repeat(5000);
    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://avum.cc",
        &format!(r#"{{"username":"{big}","password":"password123"}}"#),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 413);
    assert_eq!(reply.error_code(), "payload_too_large");
}

#[tokio::test]
async fn wrong_credentials_are_unauthorized() {
    let harness = harness(100);
    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://avum.cc",
        r#"{"username":"nobody","password":"password123"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error_code(), "invalid_credentials");
}

#[tokio::test]
async fn extra_or_missing_fields_are_invalid() {
    let harness = harness(100);
    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://avum.cc",
        r#"{"username":"alice","password":"password123","email":"12345678@qq.com"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.error_code(), "invalid_fields");

    let request = json_post(
        "/api/auth/email-code",
        "avum.cc",
        "https://avum.cc",
        r#"{"email":"12345678@qq.com","extra":1}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.error_code(), "invalid_fields");
}

#[tokio::test]
async fn security_headers_are_present_on_every_response() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/login", "avum.cc")).await;
    assert_eq!(reply.header("cache-control").as_deref(), Some("no-store"));
    assert_eq!(reply.header("x-content-type-options").as_deref(), Some("nosniff"));
    assert_eq!(reply.header("referrer-policy").as_deref(), Some("same-origin"));
    assert_eq!(reply.header("x-frame-options").as_deref(), Some("DENY"));
    let csp = reply.header("content-security-policy").expect("csp");
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("frame-ancestors 'none'"));
}

#[tokio::test]
async fn auth_rate_limit_returns_429_with_retry_after() {
    let harness = harness(3);
    for _ in 0..3 {
        let request = json_post(
            "/api/auth/login",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"alice","password":"password123"}"#,
        );
        let reply = send(&harness.router, request).await;
        assert_eq!(reply.status, 401);
    }
    let request = json_post(
        "/api/auth/login",
        "avum.cc",
        "https://avum.cc",
        r#"{"username":"alice","password":"password123"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 429);
    assert_eq!(reply.error_code(), "rate_limited");
    // Retry-After 取最早一次超窗时间，随测试执行耗时在 1..=60 之间浮动
    let retry_after: u64 = reply
        .header("retry-after")
        .as_deref()
        .expect("retry-after present")
        .parse()
        .expect("retry-after is a number");
    assert!((1..=60).contains(&retry_after), "retry-after = {retry_after}");
}

#[tokio::test]
async fn registering_again_with_same_email_conflicts() {
    let harness = harness(100);
    let code = issue_code(&harness, "12345678@qq.com").await;
    let request = json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"alice","password":"password123","email":"12345678@qq.com","code":"{code}"}}"#
        ),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201);

    let request = json_post(
        "/api/auth/email-code",
        "avum.cc",
        "https://avum.cc",
        r#"{"email":"12345678@qq.com"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.error_code(), "email_taken");
}

#[tokio::test]
async fn invalid_verification_code_fails_register() {
    let harness = harness(100);
    issue_code(&harness, "12345678@qq.com").await;
    let request = json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        r#"{"username":"alice","password":"password123","email":"12345678@qq.com","code":"000000"}"#,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.error_code(), "invalid_code");
}

#[tokio::test]
async fn unconfigured_mailer_returns_email_unavailable() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let store = IdentityStore::new(&db_path).expect("store");
    let plove_db_path = directory.path().join("test_plove2.sqlite3");
    let plove_store = PloveStore::new(&plove_db_path).expect("plove store");
    let state = AppState::new(
        Arc::new(store),
        Arc::new(FortuneStore::new(&db_path, Path::new("public")).expect("fortune store")),
        Arc::new(plove_store),
        Arc::new(AuthRateLimiter::new(100, 60.0)),
        Arc::new(tianting::mail::UnavailableMailer),
        "avum.cc",
        Path::new("public").to_path_buf(),
    );
    let router = create_router(state);
    let request = json_post(
        "/api/auth/email-code",
        "avum.cc",
        "https://avum.cc",
        r#"{"email":"12345678@qq.com"}"#,
    );
    let reply = send(&router, request).await;
    assert_eq!(reply.status, 503);
    assert_eq!(reply.error_code(), "email_unavailable");
}

#[tokio::test]
async fn username_check_reports_only_real_conflicts() {
    let harness = harness(100);
    let code = issue_code(&harness, "87654321@qq.com").await;
    let request = json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"SilentFox","password":"password123","email":"87654321@qq.com","code":"{code}"}}"#
        ),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);

    // 同名不同大小写：casefold 命中 → 占用 + 原因
    let taken = send(&harness.router, json_post(
        "/api/auth/username-check", "avum.cc", "https://avum.cc", r#"{"username":"silentfox"}"#,
    )).await;
    assert_eq!(taken.status, 200, "{:?}", taken.body);
    assert_eq!(taken.json()["ok"], true);
    assert_eq!(taken.json()["available"], false);
    assert!(taken.json()["reason"].as_str().unwrap_or_default().contains("已被使用"));

    // 未占用 → available，且不带 reason（前端静默）
    let free = send(&harness.router, json_post(
        "/api/auth/username-check", "avum.cc", "https://avum.cc", r#"{"username":"othername"}"#,
    )).await;
    assert_eq!(free.status, 200, "{:?}", free.body);
    assert_eq!(free.json()["available"], true);
    assert!(free.json().get("reason").is_none());

    // 形状不合法（太短）→ 视为未占用，半截输入不亮红叉
    let short = send(&harness.router, json_post(
        "/api/auth/username-check", "avum.cc", "https://avum.cc", r#"{"username":"ab"}"#,
    )).await;
    assert_eq!(short.status, 200, "{:?}", short.body);
    assert_eq!(short.json()["available"], true);

    // 缺字段/多余字段 → 400
    let empty = send(&harness.router, json_post(
        "/api/auth/username-check", "avum.cc", "https://avum.cc", r#"{}"#,
    )).await;
    assert_eq!(empty.status, 400);
    let extra = send(&harness.router, json_post(
        "/api/auth/username-check", "avum.cc", "https://avum.cc",
        r#"{"username":"othername","email":"87654321@qq.com"}"#,
    )).await;
    assert_eq!(extra.status, 400);
}

#[tokio::test]
async fn username_check_has_independent_rate_limit() {
    // 30 次/分 独立预算：第 31 次起 429，且不影响登录注册的配额
    let harness = harness(100);
    let mut limited = false;
    for index in 0..35 {
        let reply = send(&harness.router, json_post(
            "/api/auth/username-check", "avum.cc", "https://avum.cc",
            r#"{"username":"ab"}"#,
        )).await;
        if reply.status == axum::http::StatusCode::TOO_MANY_REQUESTS {
            assert!(index >= 30, "提前限流于第 {} 次", index);
            assert_eq!(reply.error_code(), "rate_limited");
            assert!(reply.header("retry-after").is_some());
            limited = true;
            break;
        }
        assert_eq!(reply.status, 200, "{:?}", reply.body);
    }
    assert!(limited, "35 次内应触发独立限流");

    // 登录接口的限流预算未被查重消耗：仍可正常使用
    let reply = send(&harness.router, json_post(
        "/api/auth/login", "avum.cc", "https://avum.cc",
        r#"{"username":"nobody","password":"password123"}"#,
    )).await;
    assert_eq!(reply.status, axum::http::StatusCode::UNAUTHORIZED, "{:?}", reply.body);
}

#[tokio::test]
async fn plove_content_authorization_and_persistence() {
    let harness = harness(100);

    // 1. 游客读取：公开可读，can_edit 为 false
    let guest_req = Request::builder()
        .uri("/api/plove/content")
        .header("host", "avum.cc")
        .body(Body::empty())
        .unwrap();
    let guest_reply = send(&harness.router, guest_req).await;
    assert_eq!(guest_reply.status, 200);
    let guest_json: serde_json::Value = serde_json::from_slice(&guest_reply.body).unwrap();
    assert_eq!(guest_json["can_edit"], false);
    assert!(guest_json["content"].as_str().is_some());

    // 2. 匿名写：拒绝 401
    let anon_save = send(&harness.router, json_post(
        "/api/plove/content", "avum.cc", "https://avum.cc",
        r##"{"content":"# 恶意内容"}"##,
    )).await;
    assert_eq!(anon_save.status, 401);
}

