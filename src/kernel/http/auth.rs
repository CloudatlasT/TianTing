//! 会话权威抽象与鉴权类型。
//!
//! 身份域是全站会话的唯一权威，但别的域不允许摸它——一律经由
//! [`SessionAuthority`] trait 端口（app.rs 组装时注入）。`CurrentUser` /
//! `Admin` 提取器的 FromRequestParts 实现住 app.rs（它们依赖组装层类型），
//! 本文件只放类型与判定逻辑本身。

use crate::kernel::http::errors::ApiError;

/// 已登录用户的通用侧写（跨域最小集）。JSON 契约形状仍归身份域的 PublicUser。
#[derive(Debug, Clone)]
pub struct Principal {
    pub id: String,
    pub username: String,
    pub created_at: String,
    /// 是否管理员。来源是身份域 users.role，不再看用户名。
    pub is_admin: bool,
}

/// 会话权威端口：由身份域实现，其余域只认这个接口。
pub trait SessionAuthority: Send + Sync {
    /// token → 当前用户。None = 会话不存在或已过期；
    /// Err = 存储层故障（500），与"没登录"严格区分。
    fn user_by_token(&self, token: &str) -> Result<Option<Principal>, ApiError>;
}

/// 401 统一拒绝（未带会话或会话无效）。
pub fn unauthenticated() -> ApiError {
    ApiError::new("请先登录", 401, "unauthenticated")
}

/// 403 统一拒绝（登录了但不是管理员）。
pub fn forbidden() -> ApiError {
    ApiError::new("仅管理员可执行此操作", 403, "forbidden")
}
