//! HTTP 横切层：站点边界、错误翻译、请求体校验、静态资产、鉴权抽象。
//! 路由组装不在这里——AppState 与 create_router 住顶层 app.rs（组装层）。

pub mod assets;
pub mod auth;
pub mod errors;
pub mod extract;
pub mod site;

pub use errors::ApiError;
pub use site::Site;

use axum::response::{IntoResponse, Response};

/// 兜底 404（API JSON 契约）。
pub async fn not_found() -> ApiError {
    ApiError::new("页面或接口不存在", 404, "not_found")
}

/// 已注册路径的方法不符。
pub async fn method_not_allowed() -> ApiError {
    ApiError::new("不支持此请求方法", 405, "method_not_allowed")
}

/// 给 axum handler 用的简单转换（404/405 兜底直接作为响应）。
pub fn into_response(error: ApiError) -> Response {
    error.into_response()
}
