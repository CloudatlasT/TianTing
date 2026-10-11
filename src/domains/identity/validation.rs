//! 输入校验与 newtype：校验通过的值封装为类型，
//! 未校验的原始字符串在类型上无法进入存储层。

use crate::domains::identity::error::IdentityFailure;
use regex::Regex;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

fn email_pattern() -> &'static Regex {
    static EMAIL: OnceLock<Regex> = OnceLock::new();
    EMAIL.get_or_init(|| {
        Regex::new(r"^[a-z0-9](?:[a-z0-9._-]{0,62}[a-z0-9])?@qq\.com\z").expect("static regex")
    })
}

fn code_pattern() -> &'static Regex {
    static CODE: OnceLock<Regex> = OnceLock::new();
    CODE.get_or_init(|| Regex::new(r"^[0-9]{6}\z").expect("static regex"))
}

/// 已校验的 QQ 邮箱：NFKC 规范化、去除首尾空白、小写。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Email(String);

impl Email {
    pub fn parse(value: &serde_json::Value) -> Result<Self, IdentityFailure> {
        let Some(raw) = value.as_str() else {
            return Err(IdentityFailure::EmailMissing);
        };
        let value: String = raw.nfkc().collect();
        let value = value.trim().to_lowercase();
        if !email_pattern().is_match(&value) || value.contains("..") {
            return Err(IdentityFailure::EmailInvalid);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// 已校验的用户名：`display` 为 NFKC 规范化后的展示名，`key` 为 casefold 后的唯一键。
#[derive(Debug, Clone)]
pub struct Username {
    display: String,
    key: String,
}

impl Username {
    pub fn parse(value: &serde_json::Value) -> Result<Self, IdentityFailure> {
        let Some(raw) = value.as_str() else {
            return Err(IdentityFailure::UsernameMissing);
        };
        let value: String = raw.nfkc().collect();
        let value = value.trim();
        let length = value.chars().count();
        if !(3..=32).contains(&length)
            || value
                .chars()
                .any(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
        {
            return Err(IdentityFailure::UsernameInvalid);
        }
        Ok(Self {
            display: value.to_string(),
            key: caseless::default_case_fold_str(value),
        })
    }

    pub fn display(&self) -> &str {
        &self.display
    }

    pub fn key(&self) -> &str {
        &self.key
    }
}

/// 口令校验：8–128 个字符，保留空格，按 UTF-8 字节参与哈希。
pub fn validate_password(value: &serde_json::Value) -> Result<Vec<u8>, IdentityFailure> {
    let Some(raw) = value.as_str() else {
        return Err(IdentityFailure::PasswordInvalid);
    };
    if !(8..=128).contains(&raw.chars().count()) {
        return Err(IdentityFailure::PasswordInvalid);
    }
    Ok(raw.as_bytes().to_vec())
}

/// 登录标识符的规范化：NFKC + 去首尾空白；不含 `@` 的按用户名处理。
pub fn normalize_identifier(value: &serde_json::Value) -> Option<String> {
    let raw = value.as_str()?;
    let identifier: String = raw.nfkc().collect();
    Some(identifier.trim().to_string())
}

pub fn is_valid_code(code: &str) -> bool {
    code_pattern().is_match(code)
}
