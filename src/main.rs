use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tianting::http::{create_router, AppState};
use tianting::limiter::AuthRateLimiter;
use tianting::mail::{config_path, configured_mailer};
use tianting::storage::IdentityStore;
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
    let state = AppState::new(Arc::new(store), limiter, mailer, "avum.cc", public_dir);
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
