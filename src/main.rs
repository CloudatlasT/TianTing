use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tianting::http::{create_router, AppState};
use tianting::limiter::AuthRateLimiter;
use tianting::mail::{config_path, configured_mailer};
use tianting::storage::{FortuneStore, IdentityStore, PloveStore};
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

#[tokio::main]
async fn main() {
    let mut port: u16 = 8189;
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
                    log_dir = Some(PathBuf::from(value));
                }
            }
            other => {
                eprintln!("未知参数：{other}（支持 --port、--db、--public、--log-dir）");
                std::process::exit(2);
            }
        }
    }
    let _log_guard = init_logging(log_dir);
    let store = match IdentityStore::new(&db) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %db.display(), error = %error.0, "数据库初始化失败");
            std::process::exit(1);
        }
    };
    let limiter = Arc::new(AuthRateLimiter::new(20, 60.0));
    let mailer = configured_mailer();
    if mailer.ready() {
        tracing::info!(config = %config_path().display(), "发信配置已加载");
    } else {
        tracing::warn!(
            config = %config_path().display(),
            "发信配置未找到，验证码接口将返回 503"
        );
    }
    // 签到域：事件库/等级表读 public/card-data/*.json（前端同源，单一数据源）。
    // 必须在 IdentityStore 之后构建——库表迁移由身份域的 v4 迁移负责。
    let fortune_store = match FortuneStore::new(&db, &public_dir) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %db.display(), error = %error, "签到域初始化失败");
            std::process::exit(1);
        }
    };
    let plove_db_path = db.parent().unwrap_or_else(|| std::path::Path::new("data")).join("plove.db");
    let plove_store = match PloveStore::new(&plove_db_path) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %plove_db_path.display(), error = %error, "plove 独立存储初始化失败");
            std::process::exit(1);
        }
    };
    let state = AppState::new(
        Arc::new(store),
        Arc::new(fortune_store),
        Arc::new(plove_store),
        limiter,
        mailer,
        "avum.cc",
        public_dir,
    );
    // 图床转传配置：未配置时图片上传端点返回 503，其余功能照常
    let mut state = state;
    state.picgo = tianting::http::picgo::load_config().map(Arc::new);
    match &state.picgo {
        Some(_) => tracing::info!(config = %tianting::http::picgo::config_path().display(), "图床配置已加载"),
        None => tracing::warn!(
            config = %tianting::http::picgo::config_path().display(),
            "图床配置未找到，图片上传接口将返回 503"
        ),
    }
    // 每日结算任务：北京时间 0 点跑市场日更新 + 全员计息（原身 Koishi 的
    // 0 点 setTimeout 任务语义）；启动时先补跑错过的天（桌面部署会关机）。
    {
        let fortune = state.fortune.clone();
        tokio::spawn(async move {
            let today = tianting::domain::fortune::beijing_today();
            let now = tianting::domain::fortune::beijing_now().to_rfc3339();
            let catch_up_store = fortune.clone();
            let catch_up = tokio::task::spawn_blocking(move || {
                catch_up_store.catch_up_if_needed(&today, &now)
            })
            .await;
            match catch_up {
                Ok(Ok(true)) => tracing::info!("签到域：启动补偿结算完成"),
                Ok(Ok(false)) => {}
                Ok(Err(error)) => tracing::warn!(error = %error, "签到域：启动补偿结算失败"),
                Err(_) => tracing::warn!("签到域：启动补偿结算任务崩溃"),
            }
            loop {
                tokio::time::sleep(tianting::domain::fortune::duration_until_next_beijing_midnight())
                    .await;
                let fortune = fortune.clone();
                let now = tianting::domain::fortune::beijing_now().to_rfc3339();
                let settled =
                    tokio::task::spawn_blocking(move || fortune.daily_settlement(&now)).await;
                match settled {
                    Ok(Ok(accounts)) => tracing::info!(accounts, "签到域：每日结算完成"),
                    Ok(Err(error)) => tracing::warn!(error = %error, "签到域：每日结算失败"),
                    Err(_) => tracing::warn!("签到域：每日结算任务崩溃"),
                }
            }
        });
    }
    let router = create_router(state);
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(port, error = %error, "无法监听端口");
            std::process::exit(1);
        }
    };
    tracing::info!(addr = %format!("http://127.0.0.1:{port}"), "TianTing 已启动");
    if let Err(error) = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    {
        tracing::error!(error = %error, "服务退出");
        std::process::exit(1);
    }
}
