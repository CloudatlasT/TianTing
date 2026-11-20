//! 书馆书架测试：存储（迁移种子/CRUD/重排/归档级联/换架）+ HTTP
//! （library 公开读 + can_edit 指示、书架写权限矩阵、生命周期、书换架、
//! 相片名单权限）。harness 与 image_tests.rs 同型但独立；书架切面不碰
//! 图床，picgo 传 None 即可。

use axum::body::Body;
use axum::extract::Request;
use http_body_util::BodyExt;
use std::path::Path;
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::identity::IdentityStore;
use tianting::kernel::limiter::AuthRateLimiter;
use tower::ServiceExt;

pub struct RecordingMailer {
    pub sent: std::sync::Mutex<Vec<(String, String, String)>>,
}

impl RecordingMailer {
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            sent: std::sync::Mutex::new(Vec::new()),
        })
    }
}

impl tianting::domains::mail::Mailer for RecordingMailer {
    fn ready(&self) -> bool {
        true
    }
    fn send_code(
        &self,
        email: &str,
        code: &str,
        display_name: &str,
    ) -> Result<(), tianting::domains::mail::MailDeliveryError> {
        self.sent
            .lock()
            .expect("test mailer lock")
            .push((email.to_string(), code.to_string(), display_name.to_string()));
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

// ---------- harness ----------

struct Harness {
    router: axum::Router,
    mailer: std::sync::Arc<RecordingMailer>,
    cookie: Option<String>,
    db_path: std::path::PathBuf,
    _directory: tempfile::TempDir,
}

fn build_router(db_path: &Path, mailer: std::sync::Arc<RecordingMailer>) -> axum::Router {
    let checkin_db_path = db_path.with_extension("checkin.sqlite3");
    let checkin_store =
        CheckinStore::new(&checkin_db_path, Path::new("public")).expect("checkin store");
    let state = AppState::new(
        std::sync::Arc::new(IdentityStore::new(db_path).expect("store")),
        std::sync::Arc::new(AuthRateLimiter::new(100, 60.0)),
        mailer,
        std::sync::Arc::new(checkin_store),
        std::sync::Arc::new(
            DocsStore::new(&db_path.with_extension("docs.sqlite3")).expect("docs"),
        ),
        None,
        std::sync::Arc::new(
            tianting::domains::mihomo::MihomoStore::new(&db_path.with_extension("mihomo.sqlite3"))
                .expect("mihomo store"),
        ),
        std::sync::Arc::new(tianting::domains::hosting::HostingState::new(
            db_path.with_extension("hosting"),
            db_path.with_extension("browser"),
        )),
        "avum.cc",
        Path::new("public").to_path_buf(),
    );
    create_router(state)
}

/// 测试里没有后台窗口：直接改 role 模拟"管理员已指定"。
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

/// admin=true 注册"站务管理员"并提升 role，否则普通用户 alice
async fn harness(admin: bool) -> Harness {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("test.sqlite3");
    let mailer = RecordingMailer::new();
    let router = build_router(&db_path, mailer.clone());
    let mut harness = Harness {
        router,
        mailer,
        cookie: None,
        db_path,
        _directory: directory,
    };
    harness.cookie = register_and_login(&harness, admin).await;
    harness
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

    /// 带会话 cookie 发 JSON 请求（method/uri/body 变参）
    async fn send_json(&self, method: &str, uri: &str, body: &str) -> Reply {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "avum.cc")
            .header("origin", "https://avum.cc")
            .header("content-type", "application/json");
        let mut request = match body {
            "" => builder.body(Body::empty()).unwrap(),
            _ => builder.body(Body::from(body.to_string())).unwrap(),
        };
        if let Some(cookie) = &self.cookie {
            request
                .headers_mut()
                .insert("cookie", cookie.parse().expect("cookie header"));
        }
        send(&self.router, request).await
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

/// 最老形状的历史库（只有 id/content/updated_at 三列、无登记表）：
/// v1 补列 → v2 建架挂列 + 默认架种子，老栏目数据无损落入默认架
#[test]
fn legacy_docs_db_upgrades_to_shelves_without_data_loss() {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("docs.sqlite3");
    let connection = rusqlite::Connection::open(&db_path).expect("legacy docs db");
    connection
        .execute_batch(
            "CREATE TABLE documents (
                 id TEXT PRIMARY KEY,
                 content TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE images (
                 id TEXT PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 width INTEGER NOT NULL,
                 height INTEGER NOT NULL,
                 bytes INTEGER NOT NULL,
                 mime TEXT NOT NULL,
                 source TEXT NOT NULL DEFAULT 'picgo',
                 direct_url TEXT NOT NULL DEFAULT '',
                 status TEXT NOT NULL DEFAULT 'uploading',
                 sha256 TEXT NOT NULL DEFAULT '',
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             INSERT INTO documents (id, content, updated_at)
                 VALUES ('intro', '老库正文', 1700000000000),
                        ('s-123', '另一篇', 1700000000001);",
        )
        .expect("legacy schema");
    drop(connection);

    let store = DocsStore::new(&db_path).expect("upgrade");
    let library = store.list_library().expect("library");
    assert_eq!(library.len(), 1, "老库升级后只有默认架");
    assert_eq!(library[0].shelf.id, "default");
    let titles: Vec<&str> = library[0]
        .books
        .iter()
        .map(|book| book.title.as_str())
        .collect();
    assert!(titles.contains(&"『绘妄』酒馆"), "intro 行补了缺省标题");
    assert_eq!(library[0].books.len(), 2, "两篇老栏目都在默认架");
    // 老正文原封不动
    let sections = store.list_sections().expect("sections");
    let intro = sections.iter().find(|s| s.id == "intro").expect("intro");
    assert_eq!(intro.content, "老库正文");
}

#[test]
fn shelf_migration_seeds_default_shelf() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store =
        DocsStore::new(&directory.path().join("docs.sqlite3")).expect("docs store");
    let library = store.list_library().expect("library");
    assert_eq!(library.len(), 1, "全新库只有一个默认架");
    assert_eq!(library[0].shelf.id, "default");
    assert_eq!(library[0].shelf.name, "未归类");
    // 迁移种子栏目（intro）已挂默认架
    assert_eq!(library[0].books.len(), 1, "种子 intro 挂在默认架");
    assert_eq!(library[0].books[0].id, "intro");
}

#[test]
fn shelf_crud_reorder_and_positions() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store =
        DocsStore::new(&directory.path().join("docs.sqlite3")).expect("docs store");
    let a = store.create_shelf("诗卷", "", None).expect("create a");
    let b = store.create_shelf("画册", "图-1", None).expect("create b");
    let c = store.create_shelf("札记", "", None).expect("create c");
    let names: Vec<String> = store
        .list_library()
        .expect("library")
        .into_iter()
        .map(|entry| entry.shelf.name)
        .collect();
    assert_eq!(names, vec!["未归类", "诗卷", "画册", "札记"], "缺省排队尾");

    store.reorder_shelves(&[c.clone(), b.clone(), a.clone()]).expect("reorder");
    let names: Vec<String> = store
        .list_library()
        .expect("library")
        .into_iter()
        .map(|entry| entry.shelf.name)
        .collect();
    assert_eq!(names, vec!["未归类", "札记", "画册", "诗卷"]);

    assert!(store.update_shelf(&b, "画册·修订", "图-2").expect("update"));
    let library = store.list_library().expect("library");
    let updated = library.iter().find(|e| e.shelf.id == b).expect("shelf b");
    assert_eq!(updated.shelf.name, "画册·修订");
    assert_eq!(updated.shelf.photo, "图-2");
    assert!(!store.update_shelf("shelf-不存在", "x", "").expect("update missing"));
}

#[test]
fn archive_shelf_moves_books_back_to_default_and_restore() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store =
        DocsStore::new(&directory.path().join("docs.sqlite3")).expect("docs store");
    let shelf = store.create_shelf("诗卷", "", None).expect("create");
    let book_a = store
        .create_section("第一章", "序", "正文甲", None)
        .expect("book a");
    let book_b = store
        .create_section("第二章", "", "正文乙", None)
        .expect("book b");
    assert!(store.move_section(&book_a, &shelf).expect("move a"));
    assert!(store.move_section(&book_b, &shelf).expect("move b"));

    let library = store.list_library().expect("library");
    let target = library.iter().find(|e| e.shelf.id == shelf).expect("shelf");
    assert_eq!(target.books.len(), 2, "两本书挂在诗卷架上");

    // 归档架：书级联移回默认架，正文不动
    let moved = store.archive_shelf(&shelf).expect("archive");
    assert_eq!(moved, Some(2), "级联移回两本");
    let library = store.list_library().expect("library");
    assert!(library.iter().all(|e| e.shelf.id != shelf), "归档架不再出现");
    let default = library.iter().find(|e| e.shelf.id == "default").expect("default");
    let ids: Vec<&str> = default.books.iter().map(|b| b.id.as_str()).collect();
    assert!(ids.contains(&book_a.as_str()) && ids.contains(&book_b.as_str()));
    let content = store.list_sections().expect("sections");
    assert_eq!(content.len(), 3, "书数据不随架存亡（intro + 两本）");

    // 默认架不许归档（兜底容器）
    assert_eq!(store.archive_shelf("default").expect("archive default"), None);
    // 解档放回队尾
    assert!(store.restore_shelf(&shelf, 0).expect("restore"));
    let library = store.list_library().expect("library");
    assert!(library.iter().any(|e| e.shelf.id == shelf), "解档后回来");
    // 再归档一次返回 None（已在档），幂等不重放级联
    store.archive_shelf(&shelf).expect("archive again");
    assert_eq!(store.archive_shelf(&shelf).expect("archive twice"), None);
}

#[test]
fn move_section_validates_shelf_and_archived_book() {
    let directory = tempfile::tempdir().expect("temp dir");
    let store =
        DocsStore::new(&directory.path().join("docs.sqlite3")).expect("docs store");
    let book = store
        .create_section("随笔", "", "正文", None)
        .expect("book");
    // 目标架不存在 → false
    assert!(!store.move_section(&book, "shelf-404").expect("move to missing"));
    // 已归档的书不许挂架
    assert!(store.archive_section(&book).expect("archive book"));
    let shelf = store.create_shelf("诗卷", "", None).expect("create shelf");
    assert!(!store.move_section(&book, &shelf).expect("move archived book"));
    // 解档后可挂
    assert!(store.restore_section(&book, 0).expect("restore book"));
    assert!(store.move_section(&book, &shelf).expect("move ok"));
    let library = store.list_library().expect("library");
    let target = library.iter().find(|e| e.shelf.id == shelf).expect("shelf");
    assert_eq!(target.books.len(), 1);
}

// ---------- HTTP 端点 ----------

#[tokio::test]
async fn library_is_public_with_can_edit_indicator() {
    let visitor = harness(false).await;
    let reply = visitor
        .send_json("GET", "/api/docs/library", "")
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let body = reply.json();
    assert_eq!(body["can_edit"], false, "游客无编辑权");
    assert_eq!(body["shelves"][0]["id"], "default", "游客也看得到书馆骨架");

    let admin = harness(true).await;
    let reply = admin.send_json("GET", "/api/docs/library", "").await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["can_edit"], true);
}

#[tokio::test]
async fn shelf_write_requires_admin() {
    let visitor = harness(false).await;
    let reply = visitor
        .send_json("POST", "/api/docs/shelf", r#"{"name":"诗卷"}"#)
        .await;
    assert_eq!(reply.status, 403, "游客建架被拒");

    let admin = harness(true).await;
    let reply = admin
        .send_json("POST", "/api/docs/shelf", r#"{"name":" 诗卷 ","photo":"图-1"}"#)
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let id = reply.json()["id"].as_str().expect("new shelf id").to_string();
    assert!(id.starts_with("shelf-"), "书架 id 前缀 {id}");
    assert!(reply.json()["ok"] == true);

    // 非法名字被拦
    let reply = admin.send_json("POST", "/api/docs/shelf", r#"{"name":"  "}"#).await;
    assert_eq!(reply.status, 400, "空名被拦");
    let reply = admin.send_json("POST", "/api/docs/shelf", r#"{}"#).await;
    assert_eq!(reply.status, 400, "缺 name 被拦");

    // 更新与 404
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/shelf",
            &format!(r#"{{"id":"{id}","name":"诗卷·重编","photo":""}}"#),
        )
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/shelf",
            r#"{"id":"shelf-404","name":"幽灵架"}"#,
        )
        .await;
    assert_eq!(reply.status, 404, "更新不存在架");
}

#[tokio::test]
async fn shelf_lifecycle_over_http() {
    let admin = harness(true).await;
    let reply = admin
        .send_json("POST", "/api/docs/shelf", r#"{"name":"画册"}"#)
        .await;
    let id = reply.json()["id"].as_str().expect("shelf id").to_string();

    // 建书挂架
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/content",
            r#"{"title":"第一页","subtitle":"序","content":"正文"}"#,
        )
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let book = reply.json()["id"].as_str().expect("book id").to_string();
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/section/move",
            &format!(r#"{{"id":"{book}","shelf_id":"{id}"}}"#),
        )
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);

    // library 里书出现在架上
    let reply = admin.send_json("GET", "/api/docs/library", "").await;
    let body = reply.json();
    let shelf_entry = body["shelves"]
        .as_array()
        .expect("shelves array")
        .iter()
        .find(|s| s["id"] == id.as_str())
        .expect("created shelf");
    assert_eq!(shelf_entry["books"][0]["id"], book.as_str());
    assert_eq!(shelf_entry["books"][0]["title"], "第一页");

    // 重排书架
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/shelves/reorder",
            &format!(r#"{{"ids":["{id}","default"]}}"#),
        )
        .await;
    assert_eq!(reply.status, 200);
    let reply = admin.send_json("GET", "/api/docs/library", "").await;
    let body = reply.json();
    let shelves = body["shelves"].as_array().expect("shelves");
    assert_eq!(shelves[0]["id"], id.as_str(), "画册排到最前");

    // 归档架：library 不见，书回默认架
    let reply = admin
        .send_json("DELETE", "/api/docs/shelf", &format!(r#"{{"id":"{id}"}}"#))
        .await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let reply = admin.send_json("GET", "/api/docs/library", "").await;
    let body = reply.json();
    assert!(body["shelves"]
        .as_array()
        .expect("shelves")
        .iter()
        .all(|s| s["id"] != id.as_str()));
    let default_shelf = body["shelves"]
        .as_array()
        .expect("shelves")
        .iter()
        .find(|s| s["id"] == "default")
        .expect("default shelf");
    assert!(
        default_shelf["books"]
            .as_array()
            .expect("books")
            .iter()
            .any(|b| b["id"] == book.as_str()),
        "级联移回默认架"
    );

    // 解档找回；重复删除幂等；默认架拒绝归档
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/shelf/restore",
            &format!(r#"{{"id":"{id}","position":0}}"#),
        )
        .await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.json()["ok"], true);
    let reply = admin
        .send_json("DELETE", "/api/docs/shelf", r#"{"id":"default"}"#)
        .await;
    assert_eq!(reply.status, 400, "默认架拒绝归档");
    let reply = admin
        .send_json("DELETE", "/api/docs/shelf", r#"{"id":"shelf-404"}"#)
        .await;
    assert_eq!(reply.status, 200, "删不存在架幂等 ok");
}

#[tokio::test]
async fn move_section_rejects_missing_or_archived() {
    let admin = harness(true).await;
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/section/move",
            r#"{"id":"s-404","shelf_id":"default"}"#,
        )
        .await;
    assert_eq!(reply.status, 404, "书不存在");

    let shelf = admin
        .send_json("POST", "/api/docs/shelf", r#"{"name":"诗卷"}"#)
        .await
        .json()["id"]
        .as_str()
        .expect("shelf id")
        .to_string();
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/section/move",
            &format!(r#"{{"id":"intro","shelf_id":"{shelf}"}}"#),
        )
        .await;
    assert_eq!(reply.status, 200);
    let reply = admin
        .send_json(
            "POST",
            "/api/docs/section/move",
            &format!(r#"{{"id":"intro","shelf_id":"shelf-404"}}"#),
        )
        .await;
    assert_eq!(reply.status, 404, "架不存在");
}

#[tokio::test]
async fn shelf_endpoints_reject_missing_fields() {
    let admin = harness(true).await;
    let reply = admin
        .send_json("POST", "/api/docs/shelves/reorder", r#"{}"#)
        .await;
    assert_eq!(reply.status, 400, "缺 ids");
    let reply = admin
        .send_json("POST", "/api/docs/section/move", r#"{"id":"intro"}"#)
        .await;
    assert_eq!(reply.status, 400, "缺 shelf_id");
    let reply = admin
        .send_json("DELETE", "/api/docs/shelf", r#"{}"#)
        .await;
    assert_eq!(reply.status, 400, "缺 id");
    let reply = admin
        .send_json("POST", "/api/docs/shelf/restore", r#"{}"#)
        .await;
    assert_eq!(reply.status, 400, "缺 id");
}

#[tokio::test]
async fn image_listing_requires_admin() {
    let visitor = harness(false).await;
    let reply = visitor.send_json("GET", "/api/docs/imgs", "").await;
    assert_eq!(reply.status, 403, "游客拿不到相片名单");

    let admin = harness(true).await;
    let reply = admin.send_json("GET", "/api/docs/imgs", "").await;
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.json()["images"].as_array().expect("images").len(),
        0,
        "没有上传过图时空名单"
    );
}
