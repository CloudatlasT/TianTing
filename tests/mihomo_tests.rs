//! mihomo 域端点与解析的集成测试。
//! 订阅抓取用本地 mock 服务器（照 image_tests 的 spawn_mock 模式），
//! 其余走 TestHarness 的 onshot router（照 http_tests 模式，自带一份
//! 最小副本：tests/ 下每个文件是独立 crate，不跨文件共享代码）。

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
use tianting::domains::mihomo::{MihomoStore, ProbeOutcome};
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
        self.sent
            .lock()
            .expect("test mailer lock")
            .push(code.to_string());
        Ok(())
    }
}

struct TestHarness {
    _directory: tempfile::TempDir,
    router: axum::Router,
    mailer: Arc<RecordingMailer>,
    db_path: PathBuf,
}

fn harness(auth_limit: usize) -> TestHarness {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    // mock 订阅源跑在 127.0.0.1；显式白名单放行，生产默认不放行。
    std::env::set_var("TIANTING_MIHOMO_PRIVATE_HOSTS", "127.0.0.1");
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
        mailer,
        db_path,
    }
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

struct Reply {
    status: axum::http::StatusCode,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("response is JSON")
    }

    fn error_code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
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

fn json_post(path: &str, payload: &str, token: Option<&str>) -> Request {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "avum.cc")
        .header("origin", "https://avum.cc")
        .header("content-type", "application/json")
        .header("content-length", payload.len().to_string());
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-avum_session={token}"));
    }
    builder
        .body(Body::from(payload.to_string()))
        .expect("request builds")
}

fn empty_post(path: &str, token: &str) -> Request {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "avum.cc")
        .header("cookie", format!("__Host-avum_session={token}"))
        .body(Body::empty())
        .expect("request builds")
}

fn get(path: &str, token: Option<&str>) -> Request {
    let mut builder = Request::builder()
        .method("GET")
        .uri(path)
        .header("host", "avum.cc");
    if let Some(token) = token {
        builder = builder.header("cookie", format!("__Host-avum_session={token}"));
    }
    builder.body(Body::empty()).expect("request builds")
}

fn delete(path: &str, token: &str) -> Request {
    Request::builder()
        .method("DELETE")
        .uri(path)
        .header("host", "avum.cc")
        .header("cookie", format!("__Host-avum_session={token}"))
        .body(Body::empty())
        .expect("request builds")
}

/// 注册一个用户并返回会话 cookie token。
async fn register_user(harness: &TestHarness, username: &str, email: &str) -> String {
    let request = json_post(
        "/api/auth/email-code",
        &format!(r#"{{"email":"{email}"}}"#),
        None,
    );
    let reply = send(&harness.router, request).await;
    assert_eq!(reply.status, 200, "email-code: {:?}", reply.body);
    let code = harness
        .mailer
        .sent
        .lock()
        .expect("sent lock")
        .last()
        .expect("code recorded")
        .clone();
    let request = json_post(
        "/api/auth/register",
        &format!(
            r#"{{"username":"{username}","password":"correct-horse","email":"{email}","code":"{code}"}}"#
        ),
        None,
    );
    let reply = send(&harness.router, request).await;
    assert!(
        reply.status == 200 || reply.status == 201,
        "register: {:?}",
        reply.body
    );
    reply
        .header("set-cookie")
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .strip_prefix("__Host-avum_session=")
        .unwrap_or_default()
        .to_string()
}

/// 管理员会话：mihomo 现在整域 Admin。
async fn login_user(harness: &TestHarness) -> String {
    let token = register_user(harness, "路人甲", "12345678@qq.com").await;
    promote_admin(&harness.db_path, "路人甲");
    token
}

/// 普通登录用户：只用于验证 403，不给任何 mihomo 权限。
async fn login_normal_user(harness: &TestHarness) -> String {
    register_user(harness, "路人乙", "87654321@qq.com").await
}

/// 本地 mock 订阅源：任意路径都返回共享缓冲里的当前内容，
/// 附带 subscription-userinfo 头。
async fn spawn_mock_subscription(body: Arc<Mutex<String>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("addr");
    let app = axum::Router::new().fallback(move || {
        let body = body.clone();
        async move {
            let text = body.lock().expect("mock body lock").clone();
            (
                [(
                    axum::http::header::HeaderName::from_static("subscription-userinfo"),
                    axum::http::header::HeaderValue::from_static(
                        "upload=1024; download=2048; total=1073741824000; expire=1798761600",
                    ),
                )],
                text,
            )
        }
    });
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("mock serve");
    });
    format!("http://{address}/sub")
}

const SUB_YAML: &str = r#"mode: Rule
proxies:
    - { name: HK-TEST-02-1.0倍率, type: anytls, server: hk02.example.com, port: 25001, password: secret }
    - { name: UK-A-BGP-0.8倍率, type: vless, server: uka.example.com, port: 10017, uuid: x }
proxy-groups:
    - { name: '🚀 节点选择', type: select, proxies: [HK-TEST-02-1.0倍率, UK-A-BGP-0.8倍率, DIRECT] }
rules:
    - 'DOMAIN-SUFFIX,example.com,DIRECT'"#;

const SUB_YAML_MORE: &str = r#"mode: Rule
proxies:
    - { name: HK-TEST-02-1.0倍率, type: anytls, server: hk02.example.com, port: 25001, password: secret }
    - { name: UK-A-BGP-0.8倍率, type: vless, server: uka.example.com, port: 10017, uuid: x }
    - { name: JP-NEW-1.0倍率, type: trojan, server: jp.example.com, port: 443, password: s }
proxy-groups:
    - { name: '🚀 节点选择', type: select, proxies: [HK-TEST-02-1.0倍率, UK-A-BGP-0.8倍率, DIRECT] }
rules:
    - 'DOMAIN-SUFFIX,example.com,DIRECT'"#;

#[tokio::test]
async fn mihomo_endpoints_require_admin() {
    let harness = harness(100);
    let token = login_normal_user(&harness).await;
    for reply in [
        send(&harness.router, get("/api/mihomo/subs", Some(&token))).await,
        send(&harness.router, get("/api/mihomo/core", Some(&token))).await,
        send(&harness.router, get("/api/mihomo/metrics", Some(&token))).await,
        send(
            &harness.router,
            json_post(
                "/api/mihomo/subs",
                r#"{"url":"https://example.com/sub"}"#,
                Some(&token),
            ),
        )
        .await,
        send(
            &harness.router,
            json_post("/api/mihomo/probe", r#"{}"#, Some(&token)),
        )
        .await,
    ] {
        assert_eq!(
            reply.status, 403,
            "normal user must be forbidden: {:?}",
            reply.body
        );
    }
}

#[tokio::test]
async fn mihomo_endpoints_require_authentication() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/api/mihomo/subs", None)).await;
    assert_eq!(reply.status, 401);
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            r#"{"url":"https://example.com/sub"}"#,
            None,
        ),
    )
    .await;
    assert_eq!(reply.status, 401);
    let reply = send(&harness.router, get("/api/mihomo/core", None)).await;
    assert_eq!(reply.status, 401);
    let reply = send(&harness.router, get("/api/mihomo/metrics", None)).await;
    assert_eq!(reply.status, 401);
    let reply = send(
        &harness.router,
        json_post("/api/mihomo/probe", r#"{}"#, None),
    )
    .await;
    assert_eq!(reply.status, 401);
    let reply = send(
        &harness.router,
        json_post("/api/mihomo/probe/node", r#"{"name":"X"}"#, None),
    )
    .await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn probe_node_unknown_returns_404() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/probe/node",
            r#"{"name":"不存在的节点"}"#,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(reply.status, 404, "probe node: {:?}", reply.body);
}

#[tokio::test]
async fn metrics_without_subscription_returns_empty() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let reply = send(&harness.router, get("/api/mihomo/metrics", Some(&token))).await;
    assert_eq!(reply.status, 200, "metrics: {:?}", reply.body);
    let body = reply.json();
    assert_eq!(body["nodes"].as_array().map(Vec::len), Some(0));
    assert!(body["measuredAt"].is_null());
}

#[test]
fn probe_results_latest_and_prune() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store = MihomoStore::new(&directory.path().join("probe.sqlite3")).expect("mihomo store");
    let sample = |name: &str, delay: Option<i64>| ProbeOutcome {
        node: name.to_string(),
        delay_ms: delay,
        ok_count: i64::from(delay.is_some()),
        total_count: 3,
    };
    store
        .save_probe_results("sub", 100, &[sample("A", Some(42)), sample("B", None)])
        .expect("save round 1");
    store
        .save_probe_results("sub", 200, &[sample("A", Some(88))])
        .expect("save round 2");

    let latest = store.latest_probe_results("sub").expect("latest");
    assert_eq!(latest.len(), 2, "one row per node");
    let node_a = latest.iter().find(|row| row.node == "A").expect("A");
    assert_eq!(node_a.delay_ms, Some(88), "latest round wins");
    assert_eq!(node_a.ts, 200);
    let node_b = latest.iter().find(|row| row.node == "B").expect("B");
    assert_eq!(node_b.delay_ms, None);

    // 修剪 ts<150 的旧结果：A@100 与 B@100 都该被清掉
    let removed = store.prune_probe_results(150).expect("prune");
    assert_eq!(removed, 2);
    let latest = store.latest_probe_results("sub").expect("latest");
    assert_eq!(latest.len(), 1);
    assert_eq!(latest[0].node, "A");
}

#[tokio::test]
async fn subscription_round_trip() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let body = Arc::new(Mutex::new(SUB_YAML.to_string()));
    let url = spawn_mock_subscription(body.clone()).await;

    // 导入 → 摘要与解析结果
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            &format!(r#"{{"url":"{url}"}}"#),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(reply.status, 200, "create: {:?}", reply.body);
    let sub = reply.json()["sub"].clone();
    let id = sub["id"].as_str().expect("sub id").to_string();
    assert_eq!(sub["name"], "127.0.0.1");
    assert_eq!(sub["nodeCount"], 2);
    assert_eq!(sub["groupCount"], 1);

    // 列表：一条订阅，尚未激活
    let reply = send(&harness.router, get("/api/mihomo/subs", Some(&token))).await;
    assert_eq!(reply.status, 200);
    let listing = reply.json();
    assert_eq!(listing["subs"].as_array().map(Vec::len), Some(1));
    assert_eq!(listing["activeId"], serde_json::Value::Null);

    // 节点/分组内容 + userinfo 头透传
    let reply = send(
        &harness.router,
        get(&format!("/api/mihomo/subs/{id}/nodes"), Some(&token)),
    )
    .await;
    assert_eq!(reply.status, 200);
    let nodes_text = String::from_utf8_lossy(&reply.body).into_owned();
    let nodes_body = reply.json();
    assert_eq!(nodes_body["nodes"].as_array().map(Vec::len), Some(2));
    assert_eq!(nodes_body["nodes"][0]["protocol"], "AnyTLS");
    assert_eq!(nodes_body["nodes"][0]["rate"], 1.0);
    assert_eq!(nodes_body["groups"][0]["name"], "🚀 节点选择");
    // 原文（含密码/uuid）只给内核，绝不出现在任何响应里
    assert!(!nodes_text.contains("password"));
    assert!(!nodes_text.contains("uuid"));
    assert!(nodes_body.get("raw").is_none());
    assert!(nodes_body["userinfo"]
        .as_str()
        .unwrap_or_default()
        .contains("total=1073741824000"));

    // 激活
    let reply = send(
        &harness.router,
        empty_post(&format!("/api/mihomo/subs/{id}/select"), &token),
    )
    .await;
    assert_eq!(reply.status, 200, "select: {:?}", reply.body);
    let reply = send(&harness.router, get("/api/mihomo/subs", Some(&token))).await;
    assert_eq!(reply.json()["activeId"], id);

    // 刷新：mock 内容换成 3 节点版本 → 计数变 3
    *body.lock().expect("mock body lock") = SUB_YAML_MORE.to_string();
    let reply = send(
        &harness.router,
        empty_post(&format!("/api/mihomo/subs/{id}/refresh"), &token),
    )
    .await;
    assert_eq!(reply.status, 200, "refresh: {:?}", reply.body);
    assert_eq!(reply.json()["sub"]["nodeCount"], 3);

    // 删除 → 激活清空，节点端点 404
    let reply = send(
        &harness.router,
        delete(&format!("/api/mihomo/subs/{id}"), &token),
    )
    .await;
    assert_eq!(reply.status, 200, "delete: {:?}", reply.body);
    assert_eq!(reply.json()["activeId"], serde_json::Value::Null);
    let reply = send(
        &harness.router,
        get(&format!("/api/mihomo/subs/{id}/nodes"), Some(&token)),
    )
    .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn duplicate_url_upserts_instead_of_duplicating() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let body = Arc::new(Mutex::new(SUB_YAML.to_string()));
    let url = spawn_mock_subscription(body.clone()).await;

    let payload = format!(r#"{{"url":"{url}"}}"#);
    let first = send(
        &harness.router,
        json_post("/api/mihomo/subs", &payload, Some(&token)),
    )
    .await;
    assert_eq!(first.status, 200);
    let first_id = first.json()["sub"]["id"].as_str().unwrap().to_string();

    let second = send(
        &harness.router,
        json_post("/api/mihomo/subs", &payload, Some(&token)),
    )
    .await;
    assert_eq!(second.status, 200);
    let second_id = second.json()["sub"]["id"].as_str().unwrap().to_string();
    assert_eq!(first_id, second_id, "same URL should keep the same row");

    let reply = send(&harness.router, get("/api/mihomo/subs", Some(&token))).await;
    assert_eq!(reply.json()["subs"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn invalid_url_is_rejected() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    for url in ["ftp://example.com/sub", "not a url", ""] {
        let reply = send(
            &harness.router,
            json_post(
                "/api/mihomo/subs",
                &format!(r#"{{"url":"{url}"}}"#),
                Some(&token),
            ),
        )
        .await;
        assert_eq!(reply.status, 400, "url {url:?}: {:?}", reply.body);
        assert_eq!(reply.error_code(), "invalid_fields");
    }
}

#[tokio::test]
async fn unreachable_upstream_maps_to_502() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    // 127.0.0.1 上没人监听的端口：连接必然被拒
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            r#"{"url":"http://127.0.0.1:1/sub"}"#,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(reply.status, 502);
    assert_eq!(reply.error_code(), "upstream_bad");
}

#[tokio::test]
async fn delete_repoints_active_to_newest_remaining() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let body = Arc::new(Mutex::new(SUB_YAML.to_string()));
    let url = spawn_mock_subscription(body.clone()).await;

    let first = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            &format!(r#"{{"url":"{url}/one"}}"#),
            Some(&token),
        ),
    )
    .await;
    let second = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            &format!(r#"{{"url":"{url}/two"}}"#),
            Some(&token),
        ),
    )
    .await;
    let first_id = first.json()["sub"]["id"].as_str().unwrap().to_string();
    let second_id = second.json()["sub"]["id"].as_str().unwrap().to_string();

    send(
        &harness.router,
        empty_post(&format!("/api/mihomo/subs/{second_id}/select"), &token),
    )
    .await;
    let reply = send(
        &harness.router,
        delete(&format!("/api/mihomo/subs/{second_id}"), &token),
    )
    .await;
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.json()["activeId"],
        first_id,
        "active should fall back to remaining sub"
    );
}

#[tokio::test]
async fn rename_subscription_updates_name() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let body = Arc::new(Mutex::new(SUB_YAML.to_string()));
    let url = spawn_mock_subscription(body.clone()).await;
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs",
            &format!(r#"{{"url":"{url}"}}"#),
            Some(&token),
        ),
    )
    .await;
    let id = reply.json()["sub"]["id"].as_str().unwrap().to_string();

    // 重命名
    let reply = send(
        &harness.router,
        json_post(
            &format!("/api/mihomo/subs/{id}/rename"),
            r#"{"name":"我家机场"}"#,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(reply.status, 200, "rename: {:?}", reply.body);
    assert_eq!(reply.json()["sub"]["name"], "我家机场");
    let reply = send(&harness.router, get("/api/mihomo/subs", Some(&token))).await;
    assert_eq!(reply.json()["subs"][0]["name"], "我家机场");

    // 空名 / 超长名 / 未知 id
    for payload in [r#"{"name":"  "}"#, r#"{"name":""}"#] {
        let reply = send(
            &harness.router,
            json_post(
                &format!("/api/mihomo/subs/{id}/rename"),
                payload,
                Some(&token),
            ),
        )
        .await;
        assert_eq!(reply.status, 400, "payload {payload}: {:?}", reply.body);
    }
    let reply = send(
        &harness.router,
        json_post(
            "/api/mihomo/subs/no-such/rename",
            r#"{"name":"x"}"#,
            Some(&token),
        ),
    )
    .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn unknown_subscription_id_is_404() {
    let harness = harness(100);
    let token = login_user(&harness).await;
    let reply = send(
        &harness.router,
        get("/api/mihomo/subs/no-such-id/nodes", Some(&token)),
    )
    .await;
    assert_eq!(reply.status, 404);
    let reply = send(
        &harness.router,
        empty_post("/api/mihomo/subs/no-such-id/select", &token),
    )
    .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn page_still_served() {
    let harness = harness(100);
    let reply = send(&harness.router, get("/mihomo", None)).await;
    assert_eq!(reply.status, 200);
}
