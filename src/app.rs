//! 组装层：AppState（各域状态的 DI 容器）+ 全站路由 + 鉴权提取器实现。
//! 只做装配与粘合，不承载任何领域规则；main.rs 与测试从这里拿 router。

use axum::extract::FromRef;
use axum::extract::FromRequestParts;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{extract::Request, Router};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::catch_panic::CatchPanicLayer;

use crate::domains::checkin::{CheckinState, CheckinStore};
use crate::domains::docs::{DocsState, DocsStore, PicgoConfig};
use crate::domains::hosting::HostingState;
use crate::domains::identity::{IdentityState, IdentityStore};
use crate::domains::mail::Mailer;
use crate::domains::mihomo::{MihomoState, MihomoStore, SlotCores};
use crate::kernel::http::assets::{serve_public, ASSETS};
use crate::kernel::http::auth::{forbidden, unauthenticated, Principal, SessionAuthority};
use crate::kernel::http::errors::{internal_error, ApiError};
use crate::kernel::http::site::{self, Site};
use crate::kernel::http::{method_not_allowed, not_found};
use crate::kernel::limiter::AuthRateLimiter;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data: blob: https://images.unsplash.com https://api.yppp.net https://list.yppp.net https://origin.picgo.net; connect-src 'self' https://images.unsplash.com https://api.yppp.net https://list.yppp.net; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// 全站依赖容器：域状态分组挂载，域间协作只经 trait 端口
/// （`sessions` 即会话权威端口，由身份域实现）。
#[derive(Clone)]
pub struct AppState {
    pub sessions: Arc<dyn SessionAuthority>,
    pub identity: Arc<IdentityState>,
    pub checkin: Arc<CheckinState>,
    pub docs: Arc<DocsState>,
    pub mihomo: Arc<MihomoState>,
    pub mihomo_slots: Arc<SlotCores>,
    pub hosting: Arc<HostingState>,
    pub public_host: String,
    pub public_dir: PathBuf,
}

impl AppState {
    /// 组装入口：与旧版签名同形，测试与 main 都走这里。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        store: Arc<IdentityStore>,
        limiter: Arc<AuthRateLimiter>,
        mailer: Arc<dyn Mailer>,
        checkin: Arc<CheckinStore>,
        docs: Arc<DocsStore>,
        picgo: Option<Arc<PicgoConfig>>,
        mihomo: Arc<MihomoStore>,
        hosting: Arc<HostingState>,
        public_host: &str,
        public_dir: PathBuf,
    ) -> Self {
        let slots = Arc::new(SlotCores::disabled(mihomo.clone()));
        Self::with_slots(
            store,
            limiter,
            mailer,
            checkin,
            docs,
            picgo,
            mihomo,
            hosting,
            slots,
            public_host,
            public_dir,
        )
    }

    /// 生产装配走这里：槽位内核池由 main 按二进制在位与否显式给。
    #[allow(clippy::too_many_arguments)]
    pub fn with_slots(
        store: Arc<IdentityStore>,
        limiter: Arc<AuthRateLimiter>,
        mailer: Arc<dyn Mailer>,
        checkin: Arc<CheckinStore>,
        docs: Arc<DocsStore>,
        picgo: Option<Arc<PicgoConfig>>,
        mihomo: Arc<MihomoStore>,
        hosting: Arc<HostingState>,
        mihomo_slots: Arc<SlotCores>,
        public_host: &str,
        public_dir: PathBuf,
    ) -> Self {
        Self {
            sessions: store.clone(),
            identity: Arc::new(IdentityState::new(store, limiter, mailer)),
            checkin: Arc::new(CheckinState::new(checkin)),
            docs: Arc::new(DocsState::new(docs, picgo)),
            mihomo: Arc::new(MihomoState::new(mihomo)),
            mihomo_slots,
            hosting,
            public_host: public_host.to_lowercase(),
            public_dir,
        }
    }
}

// ---- 鉴权提取器：全站唯一的会话/管理员样板，handler 签名里直接声明 ----

/// 当前站点（boundary 中间件解析并塞进 extensions）。
impl<S> FromRequestParts<S> for Site
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Site>()
            .cloned()
            .ok_or_else(|| internal_error().into_response())
    }
}

/// 已登录用户。未带会话/会话无效 → 401；存储故障 → 500。
pub struct CurrentUser(pub Principal);

fn principal_from_parts(
    parts: &http::request::Parts,
    sessions: &dyn SessionAuthority,
) -> Result<Principal, ApiError> {
    let Some(site) = parts.extensions.get::<Site>() else {
        return Err(internal_error());
    };
    let Some(token) = site::cookie_value_in(&parts.headers, site.cookie) else {
        return Err(unauthenticated());
    };
    match sessions.user_by_token(&token)? {
        Some(principal) => Ok(principal),
        None => Err(unauthenticated()),
    }
}

impl<S> FromRequestParts<S> for CurrentUser
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let app = AppState::from_ref(state);
        principal_from_parts(parts, app.sessions.as_ref()).map(Self)
    }
}

/// 可选登录态：无 cookie/会话无效 → None（读接口的 can_edit 指示用），
/// 存储故障仍 Err 500——静默吞错误是老代码的坏味道，不延续。
impl axum::extract::OptionalFromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        state: &AppState,
    ) -> Result<Option<Self>, Self::Rejection> {
        let Some(site) = parts.extensions.get::<Site>() else {
            return Err(internal_error());
        };
        match site::cookie_value_in(&parts.headers, site.cookie) {
            None => Ok(None),
            Some(token) => Ok(state.sessions.user_by_token(&token)?.map(Self)),
        }
    }
}

/// 管理员（登录 + users.role = admin）。
pub struct Admin(pub Principal);

impl<S> FromRequestParts<S> for Admin
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut http::request::Parts,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        let app = AppState::from_ref(state);
        let principal = principal_from_parts(parts, app.sessions.as_ref())?;
        if !principal.is_admin {
            return Err(forbidden());
        }
        Ok(Self(principal))
    }
}

// ---- 页面 handler：三张 HTML 壳 + 首页重定向 ----

async fn index() -> Response {
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::FOUND;
    response
        .headers_mut()
        .insert(header::LOCATION, HeaderValue::from_static("/login"));
    response
}

// ---- 静态资产：由 kernel::http::assets::ASSETS 单表生成 ----

fn assets_router() -> Router<AppState> {
    let mut router = Router::new();
    for asset in ASSETS {
        let file: &'static str = asset.file;
        let media: &'static str = asset.media;
        router = router.route(
            asset.route,
            get(
                move |State(state): State<AppState>, request: Request| async move {
                    let if_none_match = request
                        .headers()
                        .get(header::IF_NONE_MATCH)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_string);
                    serve_public(&state.public_dir, file, media, if_none_match.as_deref()).await
                },
            )
            .fallback(method_not_allowed),
        );
    }
    router
}

// ---- 边界中间件：站点解析 + 安全头 + 请求日志 ----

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
    internal_error().into_response()
}

/// 全站路由：页面 + 资产 + 各域 API，统一兜底与安全边界。
pub fn create_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index).fallback(method_not_allowed))
        .route(
            "/login",
            get(crate::pages::login_page).fallback(method_not_allowed),
        )
        .route(
            "/login/",
            get(crate::pages::login_page).fallback(method_not_allowed),
        )
        .route(
            "/card",
            get(crate::pages::card_page).fallback(method_not_allowed),
        )
        .route(
            "/card/",
            get(crate::pages::card_page).fallback(method_not_allowed),
        )
        .route(
            "/plove",
            get(crate::pages::plove_page).fallback(method_not_allowed),
        )
        .route(
            "/plove/",
            get(crate::pages::plove_page).fallback(method_not_allowed),
        )
        .route(
            "/mihomo",
            get(crate::pages::mihomo_page).fallback(method_not_allowed),
        )
        .route(
            "/mihomo/",
            get(crate::pages::mihomo_page).fallback(method_not_allowed),
        )
        .route(
            "/docs",
            get(crate::pages::docs_page).fallback(method_not_allowed),
        )
        .route(
            "/docs/",
            get(crate::pages::docs_page).fallback(method_not_allowed),
        )
        .merge(assets_router())
        .merge(crate::domains::identity::router())
        .merge(crate::domains::checkin::router())
        .merge(crate::domains::docs::router())
        .merge(crate::domains::mihomo::router())
        .merge(crate::domains::hosting::router())
        .fallback(not_found)
        // 内层兜底 panic，外层 boundary 保证 500 也带全安全头。
        .layer(CatchPanicLayer::custom(panic_to_response))
        .layer(middleware::from_fn_with_state(state.clone(), boundary))
        .with_state(state)
}
