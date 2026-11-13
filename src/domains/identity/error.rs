//! 领域错误：每个变体对应一条对外契约（状态码、错误码、文案）。
//! 文案与错误码是 API 契约的一部分，不得改动。

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdentityFailure {
    /// “请输入用户名。”（用户名字段不是字符串）
    UsernameMissing,
    /// “用户名需为 3–32 个字母、数字、下划线或连字符。”
    UsernameInvalid,
    /// “密码需为 8–128 个字符。”
    PasswordInvalid,
    /// “请填写 QQ 邮箱。”
    EmailMissing,
    /// “请填写有效的 QQ 邮箱，仅支持 @qq.com。”
    EmailInvalid,
    /// “请输入 6 位邮箱验证码。”
    CodeMissing,
    /// “验证码无效或已过期，请重新获取。”
    CodeInvalidOrExpired,
    /// “验证码不正确。”
    CodeMismatch,
    /// “该 QQ 邮箱已被使用。”
    EmailTaken,
    /// “该用户名已被使用。”
    UsernameTaken,
    /// “该用户名为保留名称，请换一个。”
    UsernameReserved,
    /// “性别选项不合法。”
    GenderInvalid,
    /// “用户名、邮箱或密码不正确。”
    InvalidCredentials,
    /// “验证码发送过于频繁，请稍后再试。”
    EmailRateLimited { retry_after: u64 },
}

impl IdentityFailure {
    pub fn status(&self) -> u16 {
        match self {
            Self::EmailTaken | Self::UsernameTaken | Self::UsernameReserved => 409,
            Self::InvalidCredentials => 401,
            Self::EmailRateLimited { .. } => 429,
            _ => 400,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::UsernameMissing | Self::UsernameInvalid => "invalid_username",
            Self::PasswordInvalid => "invalid_password",
            Self::EmailMissing | Self::EmailInvalid => "invalid_email",
            Self::CodeMissing | Self::CodeInvalidOrExpired | Self::CodeMismatch => "invalid_code",
            Self::EmailTaken => "email_taken",
            Self::UsernameTaken => "username_taken",
            Self::UsernameReserved => "username_reserved",
            Self::GenderInvalid => "invalid_gender",
            Self::InvalidCredentials => "invalid_credentials",
            Self::EmailRateLimited { .. } => "email_rate_limited",
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::UsernameMissing => "请输入用户名。",
            Self::UsernameInvalid => "用户名需为 3–32 个字母、数字、下划线或连字符。",
            Self::PasswordInvalid => "密码需为 8–128 个字符。",
            Self::EmailMissing => "请填写 QQ 邮箱。",
            Self::EmailInvalid => "请填写有效的 QQ 邮箱，仅支持 @qq.com。",
            Self::CodeMissing => "请输入 6 位邮箱验证码。",
            Self::CodeInvalidOrExpired => "验证码无效或已过期，请重新获取。",
            Self::CodeMismatch => "验证码不正确。",
            Self::EmailTaken => "该 QQ 邮箱已被使用。",
            Self::UsernameTaken => "该用户名已被使用。",
            Self::UsernameReserved => "该用户名为保留名称，请换一个。",
            Self::GenderInvalid => "性别选项不合法。",
            Self::InvalidCredentials => "用户名、邮箱或密码不正确。",
            Self::EmailRateLimited { .. } => "验证码发送过于频繁，请稍后再试。",
        }
    }

    pub fn headers(&self) -> Vec<(String, String)> {
        match self {
            Self::EmailRateLimited { retry_after } => {
                vec![("Retry-After".to_string(), (*retry_after).max(1).to_string())]
            }
            _ => Vec::new(),
        }
    }
}

/// 数据库初始化失败（密钥损坏、版本不支持等），仅在进程启动时出现。
#[derive(Debug)]
pub struct IdentityInitError(pub String);

// ---- HTTP 翻译：领域错误 → 对外 JSON（kernel::http::errors 的领域半边住这里）----

impl From<IdentityFailure> for crate::kernel::http::errors::ApiError {
    fn from(failure: IdentityFailure) -> Self {
        crate::kernel::http::errors::ApiError {
            message: failure.message().to_string(),
            status_code: failure.status(),
            code: failure.code(),
            headers: failure.headers(),
        }
    }
}
