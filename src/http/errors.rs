//! HTTP 传输层错误：把领域错误与存储错误翻译成对外的 JSON 响应。

use crate::domain::error::IdentityFailure;
use crate::storage::StoreError;
use axum::response::{IntoResponse, Response};
use axum::{http::StatusCode, Json};

#[derive(Debug, Clone)]
pub struct ApiError {
    pub message: String,
    pub status_code: u16,
    pub code: &'static str,
    pub headers: Vec<(String, String)>,
}

impl ApiError {
    pub fn new(message: &str, status_code: u16, code: &'static str) -> Self {
        Self {
            message: message.to_string(),
            status_code,
            code,
            headers: Vec::new(),
        }
    }

    pub fn with_header(mut self, name: &str, value: String) -> Self {
        self.headers.push((name.to_string(), value));
        self
    }

    fn body(&self) -> serde_json::Value {
        serde_json::json!({"error": {"code": self.code, "message": self.message}})
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status =
            StatusCode::from_u16(self.status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut response = (status, Json(self.body())).into_response();
        for (name, value) in self.headers {
            if let (Ok(name), Ok(value)) = (
                name.parse::<axum::http::header::HeaderName>(),
                axum::http::HeaderValue::from_str(&value),
            ) {
                response.headers_mut().insert(name, value);
            }
        }
        response
    }
}

impl From<IdentityFailure> for ApiError {
    fn from(failure: IdentityFailure) -> Self {
        ApiError {
            message: failure.message().to_string(),
            status_code: failure.status(),
            code: failure.code(),
            headers: failure.headers(),
        }
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Domain(failure) => failure.into(),
            StoreError::Storage(db_error) => {
                tracing::error!(db_error = %db_error, "storage failure; responding 500");
                ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
            }
        }
    }
}

pub fn internal_error() -> ApiError {
    ApiError::new("服务暂时不可用，请稍后重试。", 500, "internal_error")
}
