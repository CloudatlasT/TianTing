use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{MailDeliveryError, Mailer};
use tianting::domains::mihomo::MihomoStore;
use tianting::kernel::limiter::AuthRateLimiter;
use tower::ServiceExt;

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

/// 测试里没有后台窗口：直接改 role 模拟“管理员已指定”。
pub fn promote_admin(db_path: &Path, username: &str) {
    let connection = rusqlite::Connection::open(db_path).expect("fixture db");
    let changed = connection
        .execute(
            "UPDATE users SET role = 'admin' WHERE username = ?1",
            rusqlite::params![username],
        )
        .expect("promote admin");
    assert_eq!(changed, 1, "admin user {username} should exist");
}

pub fn harness(auth_limit: usize) -> TestHarness {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let docs_db_path = directory.path().join("test_docs.sqlite3");
    let checkin_db_path = directory.path().join("test_checkin.sqlite3");
    let mihomo_db_path = directory.path().join("test_mihomo.sqlite3");
    let store = IdentityStore::new(&db_path).expect("store");
    let docs_store = DocsStore::new(&docs_db_path).expect("docs store");
    let checkin_store =
        CheckinStore::new(&checkin_db_path, Path::new("public")).expect("checkin store");
    let mihomo_store = MihomoStore::new(&mihomo_db_path).expect("mihomo store");
    let mailer = RecordingMailer::new();
    let state = AppState::new(
        Arc::new(store),
        Arc::new(AuthRateLimiter::new(auth_limit, 60.0)),
        mailer.clone(),
        Arc::new(checkin_store),
        Arc::new(docs_store),
        None,
        Arc::new(mihomo_store),
        Arc::new(tianting::domains::hosting::HostingState::new(
            directory.path().join("hosting"),
            directory.path().join("browser"),
        )),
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
    assert_eq!(
        reply.status, 200,
        "email-code should succeed: {:?}",
        reply.body
    );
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

    let request = json_post("/api/auth/logout", "avum.cc", "https://avum.cc", "{}");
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
async fn me_storage_failure_is_500_not_401() {
    let harness = harness(100);
    let token = register_and_login(&harness).await;
    // 拆掉底层表——存储故障必须 500（SessionAuthority 契约：Err 与"没登录"严格区分），不能被吞成 401
    let connection = rusqlite::Connection::open(&harness.db_path).expect("fixture db");
    connection
        .execute("DROP TABLE sessions", [])
        .expect("drop sessions table");
    drop(connection);
    let request = Request::builder()
        .method("GET")
        .uri("/api/auth/me")
        .header("host", "avum.cc")
        .header("cookie", format!("__Host-avum_session={token}"))
        .body(Body::empty())
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 500);
    assert_eq!(reply.error_code(), "internal_error");
}

/// 注册并登录一次，返回会话 cookie 的 token。
async fn register_and_login(harness: &TestHarness) -> String {
    let code = issue_code(harness, "12345678@qq.com").await;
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
    cookie_token(&reply, "__Host-avum_session").expect("session token")
}

/// 注册“站务管理员”并把 role 提升为 admin，返回 __Host-avum_session=... 整串。
async fn register_admin(harness: &TestHarness) -> String {
    let code = issue_code(harness, "admin@qq.com").await;
    let request = json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"站务管理员","password":"password123","email":"admin@qq.com","code":"{code}"}}"#
        ),
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);
    promote_admin(&harness.db_path, "站务管理员");
    let token = cookie_token(&reply, "__Host-avum_session").expect("admin session");
    format!("__Host-avum_session={token}")
}

#[tokio::test]
async fn docs_save_accepts_content_over_generic_json_limit() {
    let harness = harness(100);
    let admin_cookie = register_admin(&harness).await;
    let content = "a".repeat(5_000);
    let body =
        serde_json::json!({ "title": "长文", "subtitle": "测试", "content": content }).to_string();
    let reply = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(body))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, 200, "5KB docs save: {:?}", reply.body);
}

#[tokio::test]
async fn docs_save_rejects_content_over_100kb() {
    let harness = harness(100);
    let admin_cookie = register_admin(&harness).await;
    let content = "a".repeat(100_001);
    let body =
        serde_json::json!({ "title": "超长", "subtitle": "", "content": content }).to_string();
    let reply = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(body))
            .unwrap(),
    )
    .await;
    assert_eq!(reply.status, 400, "over 100KB: {:?}", reply.body);
    assert_eq!(reply.error_code(), "content_too_large");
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
    // 资产清单直接迭代 kernel 的 ASSETS 单表——表里每个路由都必须 200 且
    // 媒体类型正确，新增资产只改表，测试自动跟上
    for asset in tianting::kernel::http::assets::ASSETS {
        let reply = send(&harness.router, get(asset.route, "avum.cc")).await;
        assert_eq!(reply.status, 200, "{}", asset.route);
        assert_eq!(
            reply.header("content-type").as_deref(),
            Some(asset.media),
            "{}",
            asset.route
        );
    }
}

#[tokio::test]
async fn docs_plove_and_mihomo_pages_are_served() {
    let harness = harness(100);
    for path in [
        "/plove", "/plove/", "/docs", "/docs/", "/mihomo", "/mihomo/",
    ] {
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
async fn subdomain_hosts_are_public_but_foreign_hosts_invalid() {
    let harness = harness(100);
    // 主域与其子域同待遇：隧道/CDN 以具体子域名（如 plove.avum.cc）到达
    let apex = send(&harness.router, get("/", "avum.cc")).await;
    let sub = send(&harness.router, get("/", "plove.avum.cc")).await;
    assert_eq!(sub.status, apex.status);
    // 主域之外的域仍然拒收
    let reply = send(&harness.router, get("/", "sub.notavum.cc")).await;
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
    assert_eq!(
        reply.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        reply.header("referrer-policy").as_deref(),
        Some("same-origin")
    );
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
    assert!(
        (1..=60).contains(&retry_after),
        "retry-after = {retry_after}"
    );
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
    let docs_db_path = directory.path().join("test_docs2.sqlite3");
    let docs_store = DocsStore::new(&docs_db_path).expect("docs store");
    let checkin_db_path = directory.path().join("test_checkin2.sqlite3");
    let checkin_store =
        CheckinStore::new(&checkin_db_path, Path::new("public")).expect("checkin store");
    let state = AppState::new(
        Arc::new(store),
        Arc::new(AuthRateLimiter::new(100, 60.0)),
        Arc::new(tianting::domains::mail::UnavailableMailer),
        Arc::new(checkin_store),
        Arc::new(docs_store),
        None,
        Arc::new(
            MihomoStore::new(&directory.path().join("test_mihomo2.sqlite3")).expect("mihomo store"),
        ),
        Arc::new(tianting::domains::hosting::HostingState::new(
            directory.path().join("hosting"),
            directory.path().join("browser"),
        )),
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
    let taken = send(
        &harness.router,
        json_post(
            "/api/auth/username-check",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"silentfox"}"#,
        ),
    )
    .await;
    assert_eq!(taken.status, 200, "{:?}", taken.body);
    assert_eq!(taken.json()["ok"], true);
    assert_eq!(taken.json()["available"], false);
    assert!(taken.json()["reason"]
        .as_str()
        .unwrap_or_default()
        .contains("已被使用"));

    // 未占用 → available，且不带 reason（前端静默）
    let free = send(
        &harness.router,
        json_post(
            "/api/auth/username-check",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"othername"}"#,
        ),
    )
    .await;
    assert_eq!(free.status, 200, "{:?}", free.body);
    assert_eq!(free.json()["available"], true);
    assert!(free.json().get("reason").is_none());

    // 形状不合法（太短）→ 视为未占用，半截输入不亮红叉
    let short = send(
        &harness.router,
        json_post(
            "/api/auth/username-check",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"ab"}"#,
        ),
    )
    .await;
    assert_eq!(short.status, 200, "{:?}", short.body);
    assert_eq!(short.json()["available"], true);

    // 缺字段/多余字段 → 400
    let empty = send(
        &harness.router,
        json_post(
            "/api/auth/username-check",
            "avum.cc",
            "https://avum.cc",
            r#"{}"#,
        ),
    )
    .await;
    assert_eq!(empty.status, 400);
    let extra = send(
        &harness.router,
        json_post(
            "/api/auth/username-check",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"othername","email":"87654321@qq.com"}"#,
        ),
    )
    .await;
    assert_eq!(extra.status, 400);
}

#[tokio::test]
async fn username_check_has_independent_rate_limit() {
    // 30 次/分 独立预算：第 31 次起 429，且不影响登录注册的配额
    let harness = harness(100);
    let mut limited = false;
    for index in 0..35 {
        let reply = send(
            &harness.router,
            json_post(
                "/api/auth/username-check",
                "avum.cc",
                "https://avum.cc",
                r#"{"username":"ab"}"#,
            ),
        )
        .await;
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
    let reply = send(
        &harness.router,
        json_post(
            "/api/auth/login",
            "avum.cc",
            "https://avum.cc",
            r#"{"username":"nobody","password":"password123"}"#,
        ),
    )
    .await;
    assert_eq!(
        reply.status,
        axum::http::StatusCode::UNAUTHORIZED,
        "{:?}",
        reply.body
    );
}

#[tokio::test]
async fn card_endpoints_gate_and_shape() {
    let harness = harness(100);

    // 匿名快照：401（与会话域同款契约）
    let anon = send(&harness.router, get("/api/card/snapshot", "avum.cc")).await;
    assert_eq!(anon.status, 401);
    assert_eq!(anon.error_code(), "unauthenticated");

    // 签到体不是空对象：400（限流先于会话判定，但合法 Origin/形状下走得到 401）
    let wrong_body = send(
        &harness.router,
        json_post(
            "/api/card/checkin",
            "avum.cc",
            "https://avum.cc",
            r#"{"x":1}"#,
        ),
    )
    .await;
    assert_eq!(wrong_body.status, 400);
    assert_eq!(wrong_body.error_code(), "invalid_fields");

    // 登录后快照：占位即答案（陌路人待机形状）
    let code = issue_code(&harness, "card@qq.com").await;
    let register = send(&harness.router, json_post(
        "/api/auth/register", "avum.cc", "https://avum.cc",
        &format!(r#"{{"username":"cards","password":"password123","email":"card@qq.com","code":"{code}"}}"#),
    )).await;
    assert_eq!(register.status, 201, "{:?}", register.body);
    let token = cookie_token(&register, "__Host-avum_session").expect("session");
    let snapshot = send(
        &harness.router,
        Request::builder()
            .method("GET")
            .uri("/api/card/snapshot")
            .header("host", "avum.cc")
            .header("cookie", format!("__Host-avum_session={token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(snapshot.status, 200, "{:?}", snapshot.body);
    let body = snapshot.json();
    assert_eq!(body["name"], "cards");
    assert_eq!(body["signedIn"], false);
    assert_eq!(body["walletBalance"], 0);
    assert!(body["luck"].is_null());
}

#[tokio::test]
async fn docs_content_authorization_and_persistence() {
    let harness = harness(100);

    // 1. 游客读取：公开可读；全新库播了 intro 种子栏目，can_edit 为 false
    let guest_reply = send(&harness.router, get("/api/docs/content", "avum.cc")).await;
    assert_eq!(guest_reply.status, 200);
    let guest_json = guest_reply.json();
    assert_eq!(guest_json["can_edit"], false);
    let sections = guest_json["sections"].as_array().expect("sections array");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0]["id"], "intro");
    assert_eq!(sections[0]["title"], "『绘妄』酒馆");
    assert_eq!(sections[0]["subtitle"], "前言");
    assert!(sections[0]["content"].as_str().is_some());

    // 2. 匿名写：拒绝 401
    let anon_save = send(
        &harness.router,
        json_post(
            "/api/docs/content",
            "avum.cc",
            "https://avum.cc",
            r##"{"content":"# 恶意内容"}"##,
        ),
    )
    .await;
    assert_eq!(anon_save.status, 401);

    // 3. 管理员（站务管理员，测试里直接改 role）登录：新建栏目返回新 id，更新 intro 落库
    let code = issue_code(&harness, "admin@qq.com").await;
    let register = send(&harness.router, json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"站务管理员","password":"password123","email":"admin@qq.com","code":"{code}"}}"#
        ),
    )).await;
    assert_eq!(register.status, 201, "{:?}", register.body);
    promote_admin(&harness.db_path, "站务管理员");
    let token = cookie_token(&register, "__Host-avum_session").expect("admin session");
    let admin_cookie = format!("__Host-avum_session={token}");

    let create = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(
                r##"{"title":"新栏目","subtitle":"附言","content":"# 新栏目\n\n正文。"}"##
                    .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(create.status, 200, "{:?}", create.body);
    let created = create.json();
    assert_eq!(created["ok"], true);
    let new_id = created["id"].as_str().expect("new section id").to_string();
    assert!(new_id.starts_with("s-"));
    assert_ne!(new_id, "intro");

    let update = send(&harness.router, Request::builder()
        .method("POST")
        .uri("/api/docs/content")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .header("cookie", &admin_cookie)
        .body(Body::from(
            r##"{"id":"intro","title":"『绘妄』酒馆","subtitle":"前言","content":"# 更新后的前言"}"##
                .to_string(),
        ))
        .unwrap()).await;
    assert_eq!(update.status, 200, "{:?}", update.body);
    assert_eq!(update.json()["id"], "intro");

    // 4. 游客再读：两栏按序，intro 内容已更新
    let guest_reply = send(&harness.router, get("/api/docs/content", "avum.cc")).await;
    let sections = guest_reply.json()["sections"]
        .as_array()
        .expect("sections")
        .clone();
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0]["id"], "intro");
    assert_eq!(sections[0]["content"], "# 更新后的前言");
    assert_eq!(sections[1]["id"], new_id);
    assert_eq!(sections[1]["title"], "新栏目");
    assert_eq!(sections[1]["subtitle"], "附言");

    // 4.5 重排：新栏排到最前；带 position 新建则插到中间
    let reorder = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/reorder")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(format!(r##"{{"ids":["{new_id}","intro"]}}"##)))
            .unwrap(),
    )
    .await;
    assert_eq!(reorder.status, 200, "{:?}", reorder.body);

    let create2 = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(
                r##"{"title":"中间栏","content":"中间","position":1}"##.to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(create2.status, 200, "{:?}", create2.body);
    let created2 = create2.json();
    let middle_id = created2["id"]
        .as_str()
        .expect("middle section id")
        .to_string();

    // 游客三读：重排与插位都生效
    let guest_reply = send(&harness.router, get("/api/docs/content", "avum.cc")).await;
    let sections = guest_reply.json()["sections"]
        .as_array()
        .expect("sections")
        .clone();
    assert_eq!(sections.len(), 3);
    assert_eq!(sections[0]["id"], new_id);
    assert_eq!(sections[1]["id"], middle_id);
    assert_eq!(sections[2]["id"], "intro");

    // 5. 非管理员写：403
    let code = issue_code(&harness, "bob@qq.com").await;
    let register = send(&harness.router, json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"bob","password":"password123","email":"bob@qq.com","code":"{code}"}}"#
        ),
    )).await;
    assert_eq!(register.status, 201, "{:?}", register.body);
    let token = cookie_token(&register, "__Host-avum_session").expect("bob session");
    // 普通登录用户也不该拿到编辑入口
    let bob_read = send(
        &harness.router,
        Request::builder()
            .method("GET")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("cookie", format!("__Host-avum_session={token}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(bob_read.status, 200);
    assert_eq!(bob_read.json()["can_edit"], false);
    let forbidden = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", format!("__Host-avum_session={token}"))
            .body(Body::from(
                r##"{"title":"越权","content":"不应写入"}"##.to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(forbidden.status, 403);
}

#[tokio::test]
async fn docs_delete_section_archives_and_restores() {
    let harness = harness(100);

    // 1. 匿名删：401
    let anon_delete = send(
        &harness.router,
        Request::builder()
            .method("DELETE")
            .uri("/api/docs/section")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .body(Body::from(r##"{"id":"intro"}"##.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(anon_delete.status, 401, "{:?}", anon_delete.body);

    // 2. 管理员登录，建一栏再删它
    let code = issue_code(&harness, "admin@qq.com").await;
    let register = send(&harness.router, json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"站务管理员","password":"password123","email":"admin@qq.com","code":"{code}"}}"#
        ),
    )).await;
    assert_eq!(register.status, 201, "{:?}", register.body);
    promote_admin(&harness.db_path, "站务管理员");
    let token = cookie_token(&register, "__Host-avum_session").expect("admin session");
    let admin_cookie = format!("__Host-avum_session={token}");

    let create = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/content")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(
                r##"{"title":"待删栏","content":" temporary"}"##.to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(create.status, 200, "{:?}", create.body);
    let doomed_id = create.json()["id"].as_str().expect("doomed id").to_string();

    // 3. 非管理员删：403
    let code = issue_code(&harness, "bob@qq.com").await;
    let register = send(&harness.router, json_post(
        "/api/auth/register",
        "avum.cc",
        "https://avum.cc",
        &format!(
            r#"{{"username":"bob","password":"password123","email":"bob@qq.com","code":"{code}"}}"#
        ),
    )).await;
    assert_eq!(register.status, 201, "{:?}", register.body);
    let bob_token = cookie_token(&register, "__Host-avum_session").expect("bob session");
    let forbidden = send(
        &harness.router,
        Request::builder()
            .method("DELETE")
            .uri("/api/docs/section")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", format!("__Host-avum_session={bob_token}"))
            .body(Body::from(format!(r##"{{"id":"{doomed_id}"}}"##)))
            .unwrap(),
    )
    .await;
    assert_eq!(forbidden.status, 403, "{:?}", forbidden.body);

    // 4. 管理员删：200；再删一次（幂等）仍 200；库里不再有这一行
    let delete = send(
        &harness.router,
        Request::builder()
            .method("DELETE")
            .uri("/api/docs/section")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(format!(r##"{{"id":"{doomed_id}"}}"##)))
            .unwrap(),
    )
    .await;
    assert_eq!(delete.status, 200, "{:?}", delete.body);
    assert_eq!(delete.json()["ok"], true);

    let delete_again = send(
        &harness.router,
        Request::builder()
            .method("DELETE")
            .uri("/api/docs/section")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(format!(r##"{{"id":"{doomed_id}"}}"##)))
            .unwrap(),
    )
    .await;
    assert_eq!(delete_again.status, 200, "{:?}", delete_again.body);

    let guest_reply = send(&harness.router, get("/api/docs/content", "avum.cc")).await;
    let sections = guest_reply.json()["sections"]
        .as_array()
        .expect("sections")
        .clone();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0]["id"], "intro");

    // 4.5 解档找回：原行原 id 回到指定位（插到最前），列表恢复两栏
    let restore = send(
        &harness.router,
        Request::builder()
            .method("POST")
            .uri("/api/docs/section/restore")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(format!(
                r##"{{"id":"{doomed_id}","position":0}}"##
            )))
            .unwrap(),
    )
    .await;
    assert_eq!(restore.status, 200, "{:?}", restore.body);
    assert_eq!(restore.json()["ok"], true);
    assert_eq!(restore.json()["id"], doomed_id.as_str());

    let guest_reply = send(&harness.router, get("/api/docs/content", "avum.cc")).await;
    let sections = guest_reply.json()["sections"]
        .as_array()
        .expect("sections")
        .clone();
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0]["id"], doomed_id.as_str());
    assert_eq!(sections[0]["title"], "待删栏");
    assert_eq!(sections[1]["id"], "intro");

    // 5. 缺 id 字段：400
    let missing_id = send(
        &harness.router,
        Request::builder()
            .method("DELETE")
            .uri("/api/docs/section")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .header("cookie", &admin_cookie)
            .body(Body::from(r##"{}"##.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(missing_id.status, 400, "{:?}", missing_id.body);
}
