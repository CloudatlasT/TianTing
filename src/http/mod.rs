pub mod assets;
pub mod errors;
pub mod extract;
pub mod handlers;
pub mod picgo;
pub mod site;

use crate::limiter::AuthRateLimiter;
use crate::mail::Mailer;
use crate::storage::{FortuneStore, IdentityStore};
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::Router;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tower_http::catch_panic::CatchPanicLayer;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob: https://images.unsplash.com https://api.yppp.net https://list.yppp.net https://origin.picgo.net; connect-src 'self' http://127.0.0.1:8765 https://images.unsplash.com https://api.yppp.net https://list.yppp.net; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<IdentityStore>,
    pub fortune: Arc<FortuneStore>,
    pub docs: Arc<crate::storage::DocsStore>,
    pub limiter: Arc<AuthRateLimiter>,
    pub username_limiter: Arc<AuthRateLimiter>,
    pub card_limiter: Arc<AuthRateLimiter>,
    pub mailer: Arc<dyn Mailer>,
    /// 图床转传配置；None（未配置 picgo.json）时上传端点 503，其余功能不受影响。
    /// 测试里直接给字段赋值注入本地 mock。
    pub picgo: Option<Arc<picgo::PicgoConfig>>,
    pub password_slots: Arc<Semaphore>,
    pub mail_slots: Arc<Semaphore>,
    pub public_host: String,
    pub public_dir: PathBuf,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<IdentityStore>,
        fortune: Arc<FortuneStore>,
        docs: Arc<crate::storage::DocsStore>,
        limiter: Arc<AuthRateLimiter>,
        mailer: Arc<dyn Mailer>,
        public_host: &str,
        public_dir: PathBuf,
    ) -> Self {
        Self {
            store,
            fortune,
            docs,
            limiter,
            // 用户名查重是纯读接口，独立限流（30 次/分/IP），
            // 不与登录注册共享预算，避免打字查重把真实注册挤出配额。
            username_limiter: Arc::new(AuthRateLimiter::new(30, 60.0)),
            // 签到是写接口（发奖励），独立小预算防连点/脚本：10 次/分/IP。
            card_limiter: Arc::new(AuthRateLimiter::new(10, 60.0)),
            mailer,
            picgo: None,
            password_slots: Arc::new(Semaphore::new(2)),
            mail_slots: Arc::new(Semaphore::new(2)),
            public_host: public_host.to_lowercase(),
            public_dir,
        }
    }
}

async fn index() -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::FOUND;
    response
        .headers_mut()
        .insert(header::LOCATION, HeaderValue::from_static("/login"));
    response
}

async fn login_page(State(state): State<AppState>, request: Request) -> Response {
    let if_none_match = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    assets::serve_public(
        &state,
        "login.html",
        "text/html; charset=utf-8",
        if_none_match.as_deref(),
    )
    .await
}

/// 卡片页：与会话绑定。未登录不伺服页面本体，直接 302 回登录页——
/// 卡片页 HTML 不跨过会话门槛（登录后的视图切换由 SPA 完成，不走这里）。
async fn card_page(State(state): State<AppState>, request: Request) -> Response {
    let Some(site) = request.extensions().get::<site::Site>().cloned() else {
        return errors::internal_error().into_response();
    };
    let authorized = match site::cookie_value(&request, &site.cookie) {
        Some(token) => {
            let store = state.store.clone();
            match tokio::task::spawn_blocking(move || store.get_user(&token)).await {
                Ok(Ok(Some(_))) => true,
                Ok(Ok(None)) | Ok(Err(crate::storage::StoreError::Domain(_))) => false,
                Ok(Err(error)) => return errors::ApiError::from(error).into_response(),
                Err(_) => return errors::internal_error().into_response(),
            }
        }
        None => false,
    };
    if !authorized {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::FOUND;
        response
            .headers_mut()
            .insert(header::LOCATION, HeaderValue::from_static("/login"));
        return response;
    }
    let if_none_match = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    assets::serve_public(
        &state,
        "login.html",
        "text/html; charset=utf-8",
        if_none_match.as_deref(),
    )
    .await
}

/// /plove：空白工作页。不挂 login.html 壳——那会跑登录/卡页逻辑；零脚本零样式，
/// CSP 下天然合规。未加会话守卫：页面暂无内容可保护，有内容时再上门槛
async fn plove_page(State(state): State<AppState>, request: Request) -> Response {
    let if_none_match = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    assets::serve_public(
        &state,
        "plove.html",
        "text/html; charset=utf-8",
        if_none_match.as_deref(),
    )
    .await
}

/// /docs：原 plove 工作台文档/内容管理页面
async fn docs_page(State(state): State<AppState>, request: Request) -> Response {
    let if_none_match = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    assets::serve_public(
        &state,
        "docs.html",
        "text/html; charset=utf-8",
        if_none_match.as_deref(),
    )
    .await
}

macro_rules! asset_handler {
    ($name:ident, $file:literal, $media:literal) => {
        async fn $name(State(state): State<AppState>, request: Request) -> Response {
            let if_none_match = request
                .headers()
                .get(header::IF_NONE_MATCH)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            assets::serve_public(&state, $file, $media, if_none_match.as_deref()).await
        }
    };
}

asset_handler!(
    login_background_style,
    "login-background.css",
    "text/css; charset=utf-8"
);
asset_handler!(
    login_background_script,
    "login-background.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(comet_card_style, "comet-card.css", "text/css; charset=utf-8");
asset_handler!(
    comet_card_script,
    "comet-card.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(
    loading_overlay_style,
    "loading-overlay.css",
    "text/css; charset=utf-8"
);
asset_handler!(
    loading_overlay_script,
    "loading-overlay.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(
    identity_badge_script,
    "identity-badge.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(docs_style, "docs.css", "text/css; charset=utf-8");
asset_handler!(
    docs_boot_script,
    "docs-boot.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(
    docs_live_preview_script,
    "docs-live-preview.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(plove_style, "plove.css", "text/css; charset=utf-8");
asset_handler!(
    plove_blank_script,
    "plove-blank.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(
    plove_idle_script,
    "plove-idle.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(
    cm_core_script,
    "vendor/cm-core.js",
    "text/javascript; charset=utf-8"
);
asset_handler!(comet_day_image, "comet-day.webp", "image/webp");
asset_handler!(comet_night_image, "comet-night.webp", "image/webp");
asset_handler!(card_avatar_image, "card-avatar.png", "image/png");
asset_handler!(
    card_corpus_data,
    "card-data/corpus.json",
    "application/json"
);
asset_handler!(
    card_events_data,
    "card-data/events.json",
    "application/json"
);
asset_handler!(
    card_settings_data,
    "card-data/settings.json",
    "application/json"
);

async fn not_found() -> errors::ApiError {
    errors::ApiError::new("页面或接口不存在", 404, "not_found")
}

async fn method_not_allowed() -> errors::ApiError {
    errors::ApiError::new("不支持此请求方法", 405, "method_not_allowed")
}

async fn boundary(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let started = std::time::Instant::now();
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let site = match site::request_site(request.headers().get(header::HOST), &state.public_host) {
        Ok(site) => site,
        Err(error) => return error.into_response(),
    };
    request.extensions_mut().insert(site);
    let mut response = next.run(request).await;
    tracing::info!(
        method = %method,
        path = %path,
        status = response.status().as_u16(),
        duration_ms = started.elapsed().as_millis() as u64,
        "request"
    );
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    response
}

fn panic_to_response(panic: Box<dyn std::any::Any + Send>) -> Response {
    let detail = panic
        .downcast_ref::<&str>()
        .map(|text| text.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_string());
    tracing::error!(detail = %detail, "handler panicked; responded 500");
    errors::internal_error().into_response()
}

pub fn create_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index).fallback(method_not_allowed))
        .route("/login", get(login_page).fallback(method_not_allowed))
        .route("/login/", get(login_page).fallback(method_not_allowed))
        .route("/card", get(card_page).fallback(method_not_allowed))
        .route("/card/", get(card_page).fallback(method_not_allowed))
        .route("/plove", get(plove_page).fallback(method_not_allowed))
        .route("/plove/", get(plove_page).fallback(method_not_allowed))
        .route("/docs", get(docs_page).fallback(method_not_allowed))
        .route("/docs/", get(docs_page).fallback(method_not_allowed))
        .route(
            "/assets/login-background.css",
            get(login_background_style).fallback(method_not_allowed),
        )
        .route(
            "/assets/login-background.js",
            get(login_background_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/comet-card.css",
            get(comet_card_style).fallback(method_not_allowed),
        )
        .route(
            "/assets/comet-card.js",
            get(comet_card_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/loading-overlay.css",
            get(loading_overlay_style).fallback(method_not_allowed),
        )
        .route(
            "/assets/loading-overlay.js",
            get(loading_overlay_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/identity-badge.js",
            get(identity_badge_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/docs.css",
            get(docs_style).fallback(method_not_allowed),
        )
        .route(
            "/assets/docs-boot.js",
            get(docs_boot_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/docs-live-preview.js",
            get(docs_live_preview_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/plove.css",
            get(plove_style).fallback(method_not_allowed),
        )
        .route(
            "/assets/plove-blank.js",
            get(plove_blank_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/plove-idle.js",
            get(plove_idle_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/vendor/cm-core.js",
            get(cm_core_script).fallback(method_not_allowed),
        )
        .route(
            "/assets/comet-day.webp",
            get(comet_day_image).fallback(method_not_allowed),
        )
        .route(
            "/assets/comet-night.webp",
            get(comet_night_image).fallback(method_not_allowed),
        )
        .route(
            "/assets/card-avatar.png",
            get(card_avatar_image).fallback(method_not_allowed),
        )
        .route(
            "/assets/card-data/corpus.json",
            get(card_corpus_data).fallback(method_not_allowed),
        )
        .route(
            "/assets/card-data/events.json",
            get(card_events_data).fallback(method_not_allowed),
        )
        .route(
            "/assets/card-data/settings.json",
            get(card_settings_data).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/email-code",
            post(handlers::email_code).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/username-check",
            post(handlers::username_check).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/register",
            post(handlers::register).fallback(method_not_allowed),
        )
        .route(
            "/api/auth/login",
            post(handlers::login).fallback(method_not_allowed),
        )
        .route("/api/auth/me", get(handlers::me).fallback(method_not_allowed))
        .route(
            "/api/auth/logout",
            post(handlers::logout).fallback(method_not_allowed),
        )
        .route(
            "/api/card/snapshot",
            get(handlers::card_snapshot).fallback(method_not_allowed),
        )
        .route(
            "/api/card/checkin",
            post(handlers::card_checkin).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/content",
            get(handlers::docs_get_content)
                .post(handlers::docs_save_content)
                .fallback(method_not_allowed),
        )
        .route(
            "/api/docs/reorder",
            post(handlers::docs_reorder_sections).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/section",
            delete(handlers::docs_delete_section).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/section/restore",
            post(handlers::docs_restore_section).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/img",
            post(handlers::docs_upload_image).fallback(method_not_allowed),
        )
        .route(
            "/i/{name}",
            get(handlers::docs_image_redirect).fallback(method_not_allowed),
        )
        .route(
            "/api/docs/img/meta/{name}",
            get(handlers::docs_image_meta).fallback(method_not_allowed),
        )
        .fallback(not_found)
        // 内层兜底 panic，外层 boundary 保证 500 也带全安全头。
        .layer(CatchPanicLayer::custom(panic_to_response))
        .layer(middleware::from_fn_with_state(state.clone(), boundary))
        .with_state(state)
}
