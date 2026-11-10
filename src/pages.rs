//! 页面壳 handler：四张 HTML 壳的伺服（login 壳同时服务 /login 与 /card）。
//! 注意：axum 的 Body 是 Send 不 Sync——`&Request` 不得跨 await，
//! 这里先把 If-None-Match 抠出来传值，别把请求引用带进异步深处。

use crate::app::AppState;
use crate::kernel::http::assets::serve_public;
use crate::kernel::http::errors::internal_error;
use crate::kernel::http::site::{self, Site};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

async fn serve_page(
    state: &AppState,
    if_none_match: Option<String>,
    file: &'static str,
) -> Response {
    serve_public(
        &state.public_dir,
        file,
        "text/html; charset=utf-8",
        if_none_match.as_deref(),
    )
    .await
}

fn conditional_header(request: &Request) -> Option<String> {
    request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

pub async fn login_page(State(state): State<AppState>, request: Request) -> Response {
    let conditional = conditional_header(&request);
    serve_page(&state, conditional, "login.html").await
}

pub async fn plove_page(State(state): State<AppState>, request: Request) -> Response {
    let conditional = conditional_header(&request);
    serve_page(&state, conditional, "plove.html").await
}

pub async fn mihomo_page(State(state): State<AppState>, request: Request) -> Response {
    let conditional = conditional_header(&request);
    serve_page(&state, conditional, "mihomo.html").await
}

pub async fn docs_page(State(state): State<AppState>, request: Request) -> Response {
    let conditional = conditional_header(&request);
    serve_page(&state, conditional, "docs.html").await
}

/// 卡片页：与会话绑定。未登录不伺服页面本体，直接 302 回登录页——
/// 卡片页 HTML 不跨过会话门槛（登录后的视图切换由 SPA 完成，不走这里）。
/// 存储故障 = 500（SessionAuthority 契约），与"没登录"严格区分。
pub async fn card_page(State(state): State<AppState>, request: Request) -> Response {
    let Some(site) = request.extensions().get::<Site>().cloned() else {
        return internal_error().into_response();
    };
    let authorized = match site::cookie_value(&request, site.cookie) {
        Some(token) => match state.sessions.user_by_token(&token) {
            Ok(found) => found.is_some(),
            Err(error) => return error.into_response(),
        },
        None => false,
    };
    if !authorized {
        let mut response = Response::new(axum::body::Body::empty());
        *response.status_mut() = StatusCode::FOUND;
        response
            .headers_mut()
            .insert(header::LOCATION, HeaderValue::from_static("/login"));
        return response;
    }
    let conditional = conditional_header(&request);
    serve_page(&state, conditional, "login.html").await
}
