//! hosting 域端点的集成测试。
//! 走 TestHarness 的 oneshot router（照 http_tests 模式，自带一份最小副本：
//! tests/ 下每个文件是独立 crate，不跨文件共享代码）。
//! 浏览器 spawn/screencast 不在这里测——tempdir 里没有 Chrome，session 走
//! 503 路径；真实拉起的联调留给 #[ignore] 集成测试与人工验证。

use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{MailDeliveryError, Mailer};
use tianting::domains::mihomo::MihomoStore;
use tianting::kernel::limiter::AuthRateLimiter;

struct RecordingMailer {
    sent: Mutex<Vec<String>>,
}

impl RecordingMailer {
    fn new() -> Arc<Self> {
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
        _email: &str,
        code: &str,
        _display_name: &str,
    ) -> Result<(), MailDeliveryError> {
        self.sent.lock().expect("sent lock").push(code.to_string());
        Ok(())
    }
}

struct TestHarness {
    _directory: tempfile::TempDir,
    router: axum::Router,
    db_path: PathBuf,
    mailer: Arc<RecordingMailer>,
}

fn harness(auth_limit: usize) -> TestHarness {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let store = IdentityStore::new(&db_path).expect("store");
    let docs_store = DocsStore::new(&directory.path().join("test_docs.sqlite3")).expect("docs");
    let checkin_store = CheckinStore::new(
        &directory.path().join("test_checkin.sqlite3"),
        Path::new("public"),
    )
    .expect("checkin");
    let mihomo_store =
        MihomoStore::new(&directory.path().join("test_mihomo.sqlite3")).expect("mihomo");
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
        db_path,
        mailer,
    }
}

struct Reply {
    status: axum::http::StatusCode,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
}

impl Reply {
    fn error_code(&self) -> String {
        serde_json::from_slice::<serde_json::Value>(&self.body)
            .ok()
            .and_then(|value| value["error"]["code"].as_str().map(str::to_string))
            .unwrap_or_default()
    }

    fn header(&self, name: &str) -> Option<String> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(|value| value.to_string())
    }
}

async fn send(router: &axum::Router, request: Request) -> Reply {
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

fn request(method: &str, path: &str, token: Option<&str>) -> Request {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "avum.cc");
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-avum_session={token}"));
    }
    builder.body(Body::empty()).expect("request builds")
}

async fn issue_code(harness: &TestHarness, email: &str) -> String {
    let payload = format!(r#"{{"email":"{email}"}}"#);
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/email-code")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .header("content-length", payload.len().to_string())
        .body(Body::from(payload))
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    harness
        .mailer
        .sent
        .lock()
        .expect("sent lock")
        .last()
        .expect("code recorded")
        .clone()
}

fn cookie_token(reply: &Reply) -> String {
    reply
        .header("set-cookie")
        .expect("register sets cookie")
        .split(';')
        .next()
        .unwrap()
        .strip_prefix("__Host-avum_session=")
        .expect("session cookie")
        .to_string()
}

/// 注册并把 role 提升为 admin，返回会话 token。
async fn register_admin(harness: &TestHarness) -> String {
    let code = issue_code(harness, "admin@qq.com").await;
    let payload = r#"{"username":"站务管理员","password":"password123","email":"admin@qq.com","code":"CODE"}"#
        .replace("CODE", &code);
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/register")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .header("content-length", payload.len().to_string())
        .body(Body::from(payload))
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);
    {
        let connection = rusqlite::Connection::open(&harness.db_path).expect("fixture db");
        let changed = connection
            .execute(
                "UPDATE users SET role = 'admin' WHERE username = ?1",
                ["站务管理员"],
            )
            .expect("promote admin");
        assert_eq!(changed, 1);
    }
    cookie_token(&reply)
}

/// 注册普通用户，返回会话 token。
async fn register_user(harness: &TestHarness) -> String {
    let code = issue_code(harness, "user@qq.com").await;
    let payload =
        r#"{"username":"alice","password":"password123","email":"user@qq.com","code":"CODE"}"#
            .replace("CODE", &code);
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/register")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .header("content-length", payload.len().to_string())
        .body(Body::from(payload))
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);
    cookie_token(&reply)
}

#[tokio::test]
async fn hosting_endpoints_require_admin() {
    let harness = harness(100);
    let user = register_user(&harness).await;

    // 未登录 401
    let reply = send(
        &harness.router,
        request("GET", "/api/hosting/accounts", None),
    )
    .await;
    assert_eq!(reply.status, 401);

    // 普通用户 403（列表/创建/会话都不行）
    for (method, path) in [
        ("GET", "/api/hosting/accounts"),
        ("POST", "/api/hosting/accounts"),
        ("POST", "/api/hosting/accounts/1/session"),
        ("DELETE", "/api/hosting/accounts/1/session"),
    ] {
        let reply = send(&harness.router, request(method, path, Some(&user))).await;
        assert_eq!(reply.status, 403, "{method} {path}");
    }
}

#[tokio::test]
async fn admin_creates_and_lists_accounts() {
    let harness = harness(100);
    let admin = register_admin(&harness).await;

    let reply = send(
        &harness.router,
        request("POST", "/api/hosting/accounts", Some(&admin)),
    )
    .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(value["account"]["id"], 1);
    assert_eq!(value["account"]["state"], "empty");
    assert_eq!(value["account"]["profileLogin"], false);

    let reply = send(
        &harness.router,
        request("POST", "/api/hosting/accounts", Some(&admin)),
    )
    .await;
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(value["account"]["id"], 2, "递增主键不回收");

    let reply = send(
        &harness.router,
        request("GET", "/api/hosting/accounts", Some(&admin)),
    )
    .await;
    assert_eq!(reply.status, 200);
    let value: serde_json::Value = serde_json::from_slice(&reply.body).unwrap();
    let ids: Vec<u64> = value["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![1, 2]);
}

#[tokio::test]
async fn session_on_missing_account_is_404() {
    let harness = harness(100);
    let admin = register_admin(&harness).await;
    let reply = send(
        &harness.router,
        request("POST", "/api/hosting/accounts/99/session", Some(&admin)),
    )
    .await;
    assert_eq!(reply.status, 404);
    assert_eq!(reply.error_code(), "account_missing");
}

#[tokio::test]
async fn session_without_runtime_is_503() {
    let harness = harness(100);
    let admin = register_admin(&harness).await;
    let reply = send(
        &harness.router,
        request("POST", "/api/hosting/accounts", Some(&admin)),
    )
    .await;
    assert_eq!(reply.status, 200);
    // tempdir 的 browser root 里没有 Chrome → runtime_missing 503（不是 500）
    let reply = send(
        &harness.router,
        request("POST", "/api/hosting/accounts/1/session", Some(&admin)),
    )
    .await;
    assert_eq!(reply.status, 503);
    assert_eq!(reply.error_code(), "runtime_missing");
}

// ---- 手动集成测试：CDP 优雅关必须让 cookie 落盘 ----
// 2026-11-18 实测出的坑：SIGTERM 直杀时 Chrome 不 flush cookie（内存 3 条
// → Default/Cookies 0 条），转正 rename profile 等于把登录态扔掉。
// 修法 = stop 先走 CDP Browser.close。这个测试锁住「落盘」这个行为。
// 需要 data/browser 里的 Chrome（tools/fetch-browser.sh 产物）与外网：
//   cargo test --test hosting_tests -- --ignored stop_flushes_cookies --nocapture
#[tokio::test]
#[ignore = "需要 data/browser 里的 Chrome、Xvfb 与外网"]
async fn stop_flushes_cookies() {
    use tianting::domains::hosting::browser::BrowserRuntime;

    let root = std::path::PathBuf::from("data/browser");
    if !root.join("chrome-linux64/chrome").exists() {
        eprintln!("跳过：data/browser 里没有 Chrome");
        return;
    }
    let runtime = BrowserRuntime::new(root);
    let profile = std::path::PathBuf::from("/tmp/tianting-stop-flush-test");
    let _ = std::fs::remove_dir_all(&profile);
    let port = 9377u16;
    runtime
        .spawn(&profile, port, false, None)
        .await
        .expect("浏览器拉起");

    // 访问一个会产生 cookie 的站点（直连可达，不依赖代理）
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .expect("客户端");
    let _ = client
        .put(format!("http://127.0.0.1:{port}/json/new?https://www.baidu.com/"))
        .send()
        .await;
    tokio::time::sleep(std::time::Duration::from_secs(12)).await;

    BrowserRuntime::stop(&profile, port).await.expect("优雅关停");

    let db = profile.join("Default/Cookies");
    assert!(db.exists(), "Cookies 库不存在：{db:?}");
    let connection = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("打开 Cookies 库");
    let count: i64 = connection
        .query_row("SELECT count(*) FROM cookies", [], |row| row.get(0))
        .expect("计数");
    assert!(
        count > 0,
        "CDP 优雅关后 cookie 必须落盘（SIGTERM 直杀会写 0 条），实际 {count}"
    );
    eprintln!("落盘 cookie 数：{count}");
    let _ = std::fs::remove_dir_all(&profile);
}
