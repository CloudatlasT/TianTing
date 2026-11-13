//! 图片域测试：存储（登记/消歧/补链/孤儿）+ HTTP（上传转传/中转分发）。
//! harness 与 http_tests.rs 同型但独立（隔离修改互不影响）；
//! 图床用本地 mock 服务器顶替，断言 X-API-Key 与请求行为。

use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::picgo::PicgoConfig;
use tianting::domains::docs::DocsStore;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{MailDeliveryError, Mailer};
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

pub struct Reply {
    pub status: axum::http::StatusCode,
    pub headers: axum::http::HeaderMap,
    pub body: axum::body::Bytes,
}

impl Reply {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("response is JSON")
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

// ---------- mock 图床 ----------

struct MockPicgoLog {
    calls: usize,
    api_key: Option<String>,
}

struct MockPicgo {
    url: String,
    log: Arc<Mutex<MockPicgoLog>>,
    fail: Arc<std::sync::atomic::AtomicBool>,
}

impl MockPicgo {
    fn calls(&self) -> usize {
        self.log.lock().expect("mock log").calls
    }
    fn api_key(&self) -> Option<String> {
        self.log.lock().expect("mock log").api_key.clone()
    }
    fn set_fail(&self, value: bool) {
        self.fail.store(value, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 本地 mock 图床：记录 X-API-Key 与调用次数；fail 置 true 时返回失败契约
async fn spawn_mock_picgo() -> MockPicgo {
    let log = Arc::new(Mutex::new(MockPicgoLog {
        calls: 0,
        api_key: None,
    }));
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (log2, fail2) = (log.clone(), fail.clone());
    let app = axum::Router::new().route(
        "/api/1/upload",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, _body: axum::body::Bytes| async move {
                {
                    let mut state = log2.lock().expect("mock log");
                    state.calls += 1;
                    state.api_key = headers
                        .get("x-api-key")
                        .and_then(|value| value.to_str().ok())
                        .map(String::from);
                }
                if fail2.load(std::sync::atomic::Ordering::Relaxed) {
                    return axum::Json(serde_json::json!({
                        "status_code": 500,
                        "error": {"message": "mock failure", "code": 0}
                    }));
                }
                axum::Json(serde_json::json!({
                    "status_code": 200,
                    "image": {"url": "https://origin.picgo.net/2026/10/07/mock.jpg"}
                }))
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("mock serve");
    });
    MockPicgo {
        url: format!("http://{address}/api/1/upload"),
        log,
        fail,
    }
}

// ---------- harness ----------

struct Harness {
    router: axum::Router,
    mailer: Arc<RecordingMailer>,
    cookie: Option<String>,
    db_path: std::path::PathBuf,
    _directory: tempfile::TempDir,
}

/// 造 router：picgo 传 None 即测 503 路径
fn build_router(
    db_path: &Path,
    picgo: Option<PicgoConfig>,
    mailer: Arc<RecordingMailer>,
) -> axum::Router {
    let checkin_db_path = db_path.with_extension("checkin.sqlite3");
    let checkin_store =
        CheckinStore::new(&checkin_db_path, Path::new("public")).expect("checkin store");
    let state = AppState::new(
        Arc::new(IdentityStore::new(db_path).expect("store")),
        Arc::new(AuthRateLimiter::new(100, 60.0)),
        mailer,
        Arc::new(checkin_store),
        Arc::new(DocsStore::new(&db_path.with_extension("docs.sqlite3")).expect("docs")),
        picgo.map(Arc::new),
        Arc::new(
            tianting::domains::mihomo::MihomoStore::new(&db_path.with_extension("mihomo.sqlite3"))
                .expect("mihomo store"),
        ),
        Arc::new(tianting::domains::hosting::HostingState::new(
            db_path.with_extension("hosting"),
            db_path.with_extension("browser"),
        )),
        "avum.cc",
        Path::new("public").to_path_buf(),
    );
    create_router(state)
}

/// 测试里没有后台窗口：直接改 role 模拟“管理员已指定”。
fn promote_admin(db_path: &Path, username: &str) {
    let connection = rusqlite::Connection::open(db_path).expect("fixture db");
    let changed = connection
        .execute(
            "UPDATE users SET role = 'admin' WHERE username = ?1",
            rusqlite::params![username],
        )
        .expect("promote admin");
    assert_eq!(changed, 1, "admin user {username} should exist");
}

/// admin=true 注册“站务管理员”并提升 role，否则普通用户 alice
async fn harness(admin: bool) -> (Harness, MockPicgo) {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let mailer = RecordingMailer::new();
    let mock = spawn_mock_picgo().await;
    let router = build_router(
        &db_path,
        Some(PicgoConfig::new(
            "test-key-123".to_string(),
            mock.url.clone(),
        )),
        mailer.clone(),
    );
    let mut harness = Harness {
        router,
        mailer,
        cookie: None,
        db_path,
        _directory: directory,
    };
    harness.cookie = register_and_login(&harness, admin).await;
    (harness, mock)
}

impl Harness {
    /// 从 RecordingMailer 捞最近发出的验证码
    async fn issue_code(&self, email: &str) -> String {
        let request = Request::builder()
            .method("POST")
            .uri("/api/auth/email-code")
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json")
            .body(Body::from(format!(r#"{{"email":"{email}"}}"#)))
            .unwrap();
        let reply = send(&self.router, request).await;
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        let sent = self.mailer.sent.lock().expect("sent lock").clone();
        sent.last().expect("code recorded").1.clone()
    }
}

/// 真实注册流程（注册即发会话 cookie），返回 __Host-avum_session=... 整串
async fn register_and_login(harness: &Harness, admin: bool) -> Option<String> {
    let (username, email) = if admin {
        ("站务管理员", "admin@qq.com")
    } else {
        ("alice", "alice@qq.com")
    };
    let code = harness.issue_code(email).await;
    let payload = format!(
        r#"{{"username":"{username}","password":"password123","email":"{email}","code":"{code}"}}"#
    );
    let request = Request::builder()
        .method("POST")
        .uri("/api/auth/register")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .body(Body::from(payload))
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 201, "{:?}", reply.body);
    if admin {
        promote_admin(&harness.db_path, username);
    }
    reply.header("set-cookie").map(|cookie| {
        cookie
            .split(';')
            .next()
            .expect("cookie pair")
            .trim()
            .to_string()
    })
}

// ---------- 存储层 ----------

#[test]
fn register_dedupes_names_with_suffix() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = DocsStore::new(&directory.path().join("p.sqlite3")).expect("docs store");
    let (_, first) = store
        .register_image("猫", 100, 50, 1024, "image/png", "picgo", "abc")
        .expect("register first");
    let (_, second) = store
        .register_image("猫", 100, 50, 1024, "image/png", "picgo", "abc")
        .expect("register second");
    let (_, third) = store
        .register_image("猫", 100, 50, 1024, "image/png", "picgo", "abc")
        .expect("register third");
    assert_eq!(first, "猫");
    assert_eq!(second, "猫-2");
    assert_eq!(third, "猫-3");
}

#[test]
fn link_activates_and_lookup_reads_metadata() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = DocsStore::new(&directory.path().join("p.sqlite3")).expect("docs store");
    let (id, name) = store
        .register_image("图", 800, 600, 2048, "image/jpeg", "picgo", "def")
        .expect("register");
    assert_eq!(
        store
            .link_image(&id, "https://origin.picgo.net/a.jpg")
            .expect("link"),
        true
    );
    let record = store.lookup_image(&name).expect("lookup").expect("exists");
    assert_eq!(record.status, "active");
    assert_eq!(record.width, 800);
    assert_eq!(record.height, 600);
    assert_eq!(record.mime, "image/jpeg");
    assert_eq!(record.direct_url, "https://origin.picgo.net/a.jpg");
}

#[test]
fn failed_records_stay_lookupable_but_not_active() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = DocsStore::new(&directory.path().join("p.sqlite3")).expect("docs store");
    let (id, name) = store
        .register_image("败", 10, 10, 8, "image/png", "picgo", "ghi")
        .expect("register");
    store.mark_image_failed(&id).expect("mark failed");
    let record = store.lookup_image(&name).expect("lookup").expect("exists");
    assert_eq!(record.status, "failed");
}

#[test]
fn orphan_scan_uses_img_marker_reference() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = DocsStore::new(&directory.path().join("p.sqlite3")).expect("docs store");
    store
        .register_image("被引用", 1, 1, 1, "image/png", "picgo", "a")
        .expect("register referenced");
    store
        .register_image("孤儿", 1, 1, 1, "image/png", "picgo", "b")
        .expect("register orphan");
    let contents = vec!["正文里嵌了 ⟦img:被引用⟧ 一枚".to_string()];
    let orphans = store.orphan_images(&contents).expect("orphan scan");
    assert_eq!(orphans, vec!["孤儿".to_string()]);
}

// ---------- HTTP：上传 ----------

const PNG_BYTES: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, b't', b'e', b's', b't',
];

/// 仓库里真实 WebP：RIFF 头 + 偏移 8 的 WEBP，文件末尾不是 WEBP。
const WEBP_BYTES: &[u8] = include_bytes!("../public/card/comet-day.webp");

fn upload_request(cookie: Option<&str>, query: &str, body: &[u8]) -> Request {
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/api/docs/img?{query}"))
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "image/png");
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    builder
        .body(Body::from(body.to_vec()))
        .expect("request builds")
}

#[tokio::test]
async fn upload_accepts_real_webp() {
    let (harness, _mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let request = Request::builder()
        .method("POST")
        .uri("/api/docs/img?name=webp&width=100&height=100")
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "image/webp")
        .header("cookie", &cookie)
        .body(Body::from(WEBP_BYTES.to_vec()))
        .expect("request builds");
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "webp upload: {:?}", reply.body);
    assert_eq!(reply.json()["name"], "webp");
}

#[tokio::test]
async fn upload_requires_login() {
    let (harness, _mock) = harness(false).await;
    let reply = send(
        &harness.router,
        upload_request(None, "name=%E7%8C%AB&width=100&height=50", PNG_BYTES),
    )
    .await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn upload_rejects_non_admin() {
    let (harness, _mock) = harness(false).await;
    let cookie = harness.cookie.clone().expect("alice cookie");
    let reply = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E7%8C%AB&width=100&height=50",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(reply.status, 403);
}

#[tokio::test]
async fn upload_full_flow_returns_name_and_short_url() {
    let (harness, mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let reply = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E7%8C%AB&width=100&height=50",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.json()["name"], "猫");
    assert_eq!(reply.json()["url"], "/i/猫");
    assert_eq!(mock.calls(), 1);
    assert_eq!(mock.api_key().as_deref(), Some("test-key-123"));
}

#[tokio::test]
async fn upload_rejects_bad_magic_bytes() {
    let (harness, _mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let reply = send(
        &harness.router,
        upload_request(Some(&cookie), "name=x&width=1&height=1", b"not-an-image"),
    )
    .await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn upload_marks_failed_when_picgo_rejects() {
    let (harness, mock) = harness(true).await;
    mock.set_fail(true);
    let cookie = harness.cookie.clone().expect("admin cookie");
    let reply = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E8%B4%A5%E5%9B%BE&width=10&height=10",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(reply.status, 502);
    // 记录留痕但非 active：中转必须 404
    let redirect = send(
        &harness.router,
        redirect_request(Some(&cookie), "败图", "image"),
    )
    .await;
    assert_eq!(redirect.status, 404);
}

#[tokio::test]
async fn upload_with_unconfigured_picgo_is_503() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let mailer = RecordingMailer::new();
    let router = build_router(&db_path, None, mailer.clone());
    let harness = Harness {
        router,
        mailer,
        cookie: None,
        db_path,
        _directory: directory,
    };
    let cookie = register_and_login(&harness, true)
        .await
        .expect("admin cookie");
    let reply = send(
        &harness.router,
        upload_request(Some(&cookie), "name=%E5%9B%BE&width=5&height=5", PNG_BYTES),
    )
    .await;
    assert_eq!(reply.status, 503);
}

// ---------- HTTP：中转 ----------

fn redirect_request(cookie: Option<&str>, name: &str, dest: &str) -> Request {
    let mut builder = Request::builder()
        .uri(format!("/i/{name}"))
        .header("host", "avum.cc")
        .header("sec-fetch-dest", dest);
    if let Some(cookie) = cookie {
        builder = builder.header("cookie", cookie);
    }
    builder.body(Body::empty()).expect("request builds")
}

#[tokio::test]
async fn redirect_follows_full_upload() {
    let (harness, _mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let upload = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E9%80%9A%E8%B7%AF&width=4&height=3",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(upload.status, 200, "{:?}", upload.body);

    // <img> 加载：302 到图床直链
    let reply = send(
        &harness.router,
        redirect_request(Some(&cookie), "通路", "image"),
    )
    .await;
    assert_eq!(reply.status, 302);
    assert_eq!(
        reply.header("location").as_deref(),
        Some("https://origin.picgo.net/2026/10/07/mock.jpg")
    );
}

#[tokio::test]
async fn redirect_blocks_address_bar_and_anonymous() {
    let (harness, _mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let upload = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E5%AE%88%E9%97%A8&width=4&height=3",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(upload.status, 200);

    // 地址栏直接打开（document）→ 404，哪怕带着有效登录
    let document = send(
        &harness.router,
        redirect_request(Some(&cookie), "守门", "document"),
    )
    .await;
    assert_eq!(document.status, 404);

    // 无 cookie → 404
    let anonymous = send(&harness.router, redirect_request(None, "守门", "image")).await;
    assert_eq!(anonymous.status, 404);

    // 不存在的名字 → 404
    let missing = send(
        &harness.router,
        redirect_request(Some(&cookie), "没有的", "image"),
    )
    .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
async fn meta_endpoint_serves_logged_in_and_404s_others() {
    let (harness, _mock) = harness(true).await;
    let cookie = harness.cookie.clone().expect("admin cookie");
    let upload = send(
        &harness.router,
        upload_request(
            Some(&cookie),
            "name=%E5%85%83%E6%95%B0%E6%8D%AE&width=64&height=48",
            PNG_BYTES,
        ),
    )
    .await;
    assert_eq!(upload.status, 200);

    let request = Request::builder()
        .uri("/api/docs/img/meta/元数据")
        .header("host", "avum.cc")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let meta = reply.json();
    assert_eq!(meta["width"], 64);
    assert_eq!(meta["height"], 48);
    assert_eq!(meta["mime"], "image/png");

    let anonymous = Request::builder()
        .uri("/api/docs/img/meta/元数据")
        .header("host", "avum.cc")
        .body(Body::empty())
        .unwrap();
    let reply = send(&harness.router, anonymous).await;
    assert_eq!(reply.status, 404);
}

#[test]
fn sha256_dedup_reuses_active_record() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = DocsStore::new(&directory.path().join("p.sqlite3")).expect("docs store");
    let (id, name) = store
        .register_image("首传", 10, 10, 8, "image/png", "picgo", "same-hash")
        .expect("register first");
    store
        .link_image(&id, "https://origin.picgo.net/first.jpg")
        .expect("link");
    // 同指纹再查：命中 active 记录，直接复用（第二次粘贴不上传图床）
    let reused = store
        .find_active_by_sha256("same-hash")
        .expect("dedup lookup")
        .expect("reused record");
    assert_eq!(reused.name, name);
    assert_eq!(reused.status, "active");
    // 查一个没有的指纹：空
    let missing = store
        .find_active_by_sha256("other-hash")
        .expect("dedup lookup");
    assert!(missing.is_none());
}
