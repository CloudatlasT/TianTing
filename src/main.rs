//! 启动装配：参数解析、日志、各域初始化（顺序敏感）、路由组装、serve。
//! 只做装配——领域规则住 domains/，横切基座住 kernel/。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{config_path, configured_mailer};
use tianting::kernel::limiter::AuthRateLimiter;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

fn init_logging(log_dir: Option<PathBuf>) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let console = tracing_subscriber::fmt::layer().with_target(false);
    let mut guard = None;
    match log_dir {
        Some(directory) => {
            let file_appender = tracing_appender::rolling::daily(&directory, "tianting.log");
            let (writer, worker) = tracing_appender::non_blocking(file_appender);
            guard = Some(worker);
            let file_layer = tracing_subscriber::fmt::layer().with_writer(writer);
            tracing_subscriber::registry()
                .with(filter)
                .with(console)
                .with(file_layer)
                .init();
        }
        None => {
            tracing_subscriber::registry().with(filter).with(console).init();
        }
    }
    guard
}

/// 管家停机令：axum serve 退出前触发呼吸窗口全部收班（静态槽，装配期写入）。
static SHUTDOWN_HOSTING: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> = std::sync::OnceLock::new();

#[tokio::main]
async fn main() {
    let mut port: u16 = 8189;
    let mut host: String = "127.0.0.1".to_string();
    let mut db: PathBuf = PathBuf::from("data/avum.sqlite3");
    let mut public_dir: PathBuf = PathBuf::from("public");
    let mut log_dir: Option<PathBuf> = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--port" => {
                port = arguments
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(port);
            }
            // 手机/局域网测试用 --host 0.0.0.0;缺省仍只听回环
            "--host" => {
                if let Some(value) = arguments.next() {
                    host = value;
                }
            }
            "--db" => {
                if let Some(value) = arguments.next() {
                    db = PathBuf::from(value);
                }
            }
            "--public" => {
                if let Some(value) = arguments.next() {
                    public_dir = PathBuf::from(value);
                }
            }
            "--log-dir" => {
                if let Some(value) = arguments.next() {
                    log_dir = Some(value.into());
                }
            }
            other => {
                eprintln!("未知参数：{other}（支持 --host、--port、--db、--public、--log-dir）");
                std::process::exit(2);
            }
        }
    }
    let _log_guard = init_logging(log_dir);
    let data_dir = db.parent().unwrap_or_else(|| std::path::Path::new("data")).to_path_buf();

    // 初始化顺序敏感：签到域先于身份域——签到 v1 迁移要把老库里身份域
    // 代建的签到四表搬进 checkin.db，身份域随后 v5 清场 DROP；若身份域先行
    // 或签到失败，要么搬空要么丢数据。任何一步失败直接退出，不带病运行。
    let checkin_store = match CheckinStore::new(&data_dir.join("checkin.db"), &public_dir) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(error = %error, "签到域初始化失败");
            std::process::exit(1);
        }
    };
    let store = match IdentityStore::new(&db) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %db.display(), error = %error.0, "数据库初始化失败");
            std::process::exit(1);
        }
    };
    let mailer = configured_mailer();
    if mailer.ready() {
        tracing::info!(config = %config_path().display(), "发信配置已加载");
    } else {
        tracing::warn!(
            config = %config_path().display(),
            "发信配置未找到，验证码接口将返回 503"
        );
    }
    let docs_db_path = data_dir.join("docs.db");
    let docs_store = match DocsStore::new(&docs_db_path) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %docs_db_path.display(), error = %error.0, "docs 独立存储初始化失败");
            std::process::exit(1);
        }
    };
    let state = AppState::new(
        Arc::new(store),
        Arc::new(AuthRateLimiter::new(20, 60.0)),
        mailer,
        Arc::new(checkin_store),
        Arc::new(docs_store),
        None,
        "avum.cc",
        public_dir,
    );
    // 图床转传配置：未配置时图片上传端点返回 503，其余功能照常
    let mut state = state;
    state.docs = Arc::new(tianting::domains::docs::DocsState::new(
        state.docs.store.clone(),
        tianting::domains::docs::picgo::load_config().map(Arc::new),
    ));
    match &state.docs.picgo {
        Some(_) => tracing::info!(config = %tianting::domains::docs::picgo::config_path().display(), "图床配置已加载"),
        None => tracing::warn!(
            config = %tianting::domains::docs::picgo::config_path().display(),
            "图床配置未找到，图片上传接口将返回 503"
        ),
    }
    // 账号托管域：hosting.json/浏览器探测失败不拦启动，端点侧 503 如实上抛
    state.hosting = tianting::domains::hosting::HostingState::init(data_dir.join("hosting"));
    match &state.hosting {
        Some(hosting) => {
            let accounts = hosting.accounts.list().len();
            tracing::info!(accounts, "账号托管域就绪");
            // 管家上岗（第二层心脏）：呼吸窗口保鲜一切真登录账号。停机令由
            // ctrl_c 令牌触发，随 axum serve 退出一起收班
            let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
            tokio::spawn(tianting::domains::hosting::scheduler::run(
                std::sync::Arc::new(hosting.clone()),
                shutdown_rx,
            ));
            SHUTDOWN_HOSTING.set(shutdown_tx);
        }
        None => tracing::warn!("账号托管域装配失败，/api/hosting/* 将返回 503"),
    }
    // 签到域每日结算：调度住域内，这里只点火
    tianting::domains::checkin::scheduler::spawn(state.checkin.store.clone());
    let router = create_router(state);
    let listener = match tokio::net::TcpListener::bind((host.as_str(), port)).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(port, error = %error, "无法监听端口");
            std::process::exit(1);
        }
    };
    tracing::info!(addr = %format!("http://{host}:{port}"), "TianTing 已启动");
    if let Err(error) = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    {
        tracing::error!(error = %error, "服务退出");
        std::process::exit(1);
    }
    // 服务退出：通知管家收班（呼吸窗口停排；守护浏览器留给 systemd/下次启动接管）
    if let Some(shutdown) = SHUTDOWN_HOSTING.get() {
        let _ = shutdown.send(true);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}
