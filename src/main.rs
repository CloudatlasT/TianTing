//! 启动装配：参数解析、日志、各域初始化（顺序敏感）、路由组装、serve。
//! 只做装配——领域规则住 domains/，横切基座住 kernel/。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tianting::app::{create_router, AppState};
use tianting::domains::checkin::CheckinStore;
use tianting::domains::docs::DocsStore;
use tianting::domains::hosting::HostingState;
use tianting::domains::identity::IdentityStore;
use tianting::domains::mail::{config_path, configured_mailer};
use tianting::domains::mihomo::MihomoStore;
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
            tracing_subscriber::registry()
                .with(filter)
                .with(console)
                .init();
        }
    }
    guard
}

#[tokio::main]
async fn main() {
    let mut port: u16 = 8189;
    let mut host: String = "127.0.0.1".to_string();
    let mut db: PathBuf = PathBuf::from("data/avum.sqlite3");
    let mut public_dir: PathBuf = PathBuf::from("public");
    let mut log_dir: Option<PathBuf> = None;
    let mut mihomo_bin: Option<PathBuf> = None;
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
            // 受管 mihomo 内核二进制；缺省找 data/mihomo/mihomo
            "--mihomo-bin" => {
                if let Some(value) = arguments.next() {
                    mihomo_bin = Some(value.into());
                }
            }
            other => {
                eprintln!("未知参数：{other}（支持 --host、--port、--db、--public、--log-dir、--mihomo-bin）");
                std::process::exit(2);
            }
        }
    }
    let _log_guard = init_logging(log_dir);
    let data_dir = db
        .parent()
        .unwrap_or_else(|| std::path::Path::new("data"))
        .to_path_buf();
    let mihomo_core_dir = data_dir.join("mihomo");
    let mihomo_bin = mihomo_bin.unwrap_or_else(|| mihomo_core_dir.join("mihomo"));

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
    let mihomo_db_path = data_dir.join("mihomo.db");
    let mihomo_store = match MihomoStore::new(&mihomo_db_path) {
        Ok(store) => store,
        Err(error) => {
            tracing::error!(db = %mihomo_db_path.display(), error = %error, "mihomo 独立存储初始化失败");
            std::process::exit(1);
        }
    };
    let mihomo_store = Arc::new(mihomo_store);
    // hosting 域：账号台账（data/hosting）+ 浏览器运行时（data/browser）
    let hosting = Arc::new(HostingState::new(
        data_dir.join("hosting"),
        data_dir.join("browser"),
    ));
    let state = AppState::new(
        Arc::new(store),
        Arc::new(AuthRateLimiter::new(20, 60.0)),
        mailer,
        Arc::new(checkin_store),
        Arc::new(docs_store),
        None,
        mihomo_store.clone(),
        hosting,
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
        Some(_) => {
            tracing::info!(config = %tianting::domains::docs::picgo::config_path().display(), "图床配置已加载")
        }
        None => tracing::warn!(
            config = %tianting::domains::docs::picgo::config_path().display(),
            "图床配置未找到，图片上传接口将返回 503"
        ),
    }
    // 受管 mihomo 内核：二进制缺失只告警，托管循环会等文件出现再拉起。
    // 内核只开回环控制器，不开 TUN、不接管系统代理。
    if mihomo_bin.is_file() {
        tracing::info!(bin = %mihomo_bin.display(), "mihomo 内核二进制已就位");
    } else {
        tracing::warn!(
            bin = %mihomo_bin.display(),
            "mihomo 内核二进制缺失，内核托管将等待文件出现"
        );
    }
    let core = Arc::new(tianting::domains::mihomo::CoreSupervisor::new(
        mihomo_store.clone(),
        tianting::domains::mihomo::CoreOptions {
            bin: mihomo_bin.clone(),
            work_dir: mihomo_core_dir,
            mixed_port: None, // 巡测内核：入站全关
            slot_key: None,
        },
    ));
    state.mihomo = Arc::new(tianting::domains::mihomo::MihomoState::with_core(
        mihomo_store.clone(),
        core.clone(),
    ));
    // 槽位内核池：每槽位一个 mihomo 实例（浏览器代理出口），生命周期跟会话走
    let slots = Arc::new(tianting::domains::mihomo::SlotCores::new(
        mihomo_store,
        mihomo_bin,
        data_dir.join("mihomo").join("slots"),
    ));
    state.mihomo_slots = slots.clone();
    core.spawn();
    state.mihomo.probe.spawn();
    let probe = state.mihomo.probe.clone();
    // 签到域每日结算：调度住域内，这里只点火
    tianting::domains::checkin::scheduler::spawn(state.checkin.store.clone());
    // 保活心跳：Colab 按内核活动判空闲（约 90 分钟回收），每 10 分钟
    // 对在线会话 exec 一次。只对浏览器在跑的账号动手，不偷偷拉起。
    tianting::domains::hosting::keepalive::spawn(
        state.hosting.store.clone(),
        state.hosting.runtime.clone(),
        state.mihomo_slots.clone(),
        state.hosting.keepalive.clone(),
    );
    // 临时登录会话孤儿收场：页面刷新会把前端手里的会话号丢掉，没人再
    // 轮询/接屏，Chrome + 槽位内核就一直占着。每 60s 扫一次闲置超时
    // （TEMP_IDLE_SECS），到期走「即关即删」同一套收场。调度住 hosting 域
    let hosting_state = state.hosting.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            let reaped = hosting_state.reap_idle_temp_sessions().await;
            if !reaped.is_empty() {
                tracing::info!(sessions = ?reaped, "孤儿临时会话已收场");
            }
        }
    });
    let router = create_router(state);
    let listener = match tokio::net::TcpListener::bind((host.as_str(), port)).await {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(port, error = %error, "无法监听端口");
            std::process::exit(1);
        }
    };
    tracing::info!(addr = %format!("http://{host}:{port}"), "TianTing 已启动");
    let server = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal());
    if let Err(error) = server.await {
        tracing::error!(error = %error, "服务退出");
        core.shutdown().await;
        probe.shutdown().await;
        std::process::exit(1);
    }
    core.shutdown().await;
    probe.shutdown().await;
}

/// 收到 Ctrl+C / SIGTERM 后先收 HTTP，再让内核一起退场。
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
