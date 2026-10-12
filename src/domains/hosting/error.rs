//! hosting 域·运行时失败分类：协议/WSL/浏览器/上游四类可按类别映射
//! API 状态与错误码，不再用 String 串到底（类别丢失后 handlers 只能猜）。

use crate::kernel::http::errors::ApiError;

/// 运行时失败。Display 保留人类可读的中文细节（日志/NDJSON 用）；
/// [`RuntimeFailure::to_api`] 按类别映射对外契约。
#[derive(Debug, Clone)]
pub enum RuntimeFailure {
    /// 协议层装配失败：代理配置无效、HTTP 客户端构建失败（端点 503）
    Protocol(String),
    /// WSL 环境不可用：发行版缺失、wsl 调用失败（端点 503 wsl_missing）
    Wsl(String),
    /// 浏览器守护层失败：拉起/CDP 交互/桥接（端点 502 daemon_error）
    Daemon(String),
    /// 上游 RPC 异常：非 200/401/403 的状态或网络故障（端点 502 upstream_error）
    Upstream(String),
}

impl std::fmt::Display for RuntimeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RuntimeFailure::Protocol(detail)
            | RuntimeFailure::Wsl(detail)
            | RuntimeFailure::Daemon(detail)
            | RuntimeFailure::Upstream(detail) => write!(f, "{detail}"),
        }
    }
}

impl std::error::Error for RuntimeFailure {}

impl RuntimeFailure {
    /// 失败 → API 契约：按类别映射状态码与错误码
    /// （协议 503 / WSL 503 / 浏览器 502 / 上游 502），调用方不解析字符串猜类别。
    pub fn to_api(&self) -> ApiError {
        match self {
            RuntimeFailure::Protocol(detail) => ApiError::new(
                &format!("账号托管运行时不可用：{detail}"),
                503,
                "hosting_unavailable",
            ),
            RuntimeFailure::Wsl(detail) => ApiError::new(detail, 503, "wsl_missing"),
            RuntimeFailure::Daemon(detail) => ApiError::new(detail, 502, "daemon_error"),
            RuntimeFailure::Upstream(detail) => ApiError::new(detail, 502, "upstream_error"),
        }
    }
}