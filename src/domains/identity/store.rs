//! 身份存储：账号、会话、邮箱验证码与发信额度。
//! SQL 与领域规则在此层，HTTP 与密码学细节不在。

use crate::domains::identity::error::{IdentityFailure, IdentityInitError};
use crate::domains::identity::model::{AuthSuccess, PublicUser};
use crate::domains::identity::validation::{validate_password, Email, Username};
use crate::kernel::config::{ADMIN_USERNAME, ADMIN_USER_ID};
use crate::kernel::crypto;
use crate::kernel::sqlite;
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 会话有效期 7 天（存储过期与 Cookie Max-Age 同源，唯一事实）。
pub const SESSION_TTL: f64 = 7.0 * 24.0 * 60.0 * 60.0;
/// 验证码有效期 15 分钟；邮件文案与接口 expiresIn 都以这个值为准。
pub const EMAIL_CODE_TTL: f64 = 900.0;
const EMAIL_CODE_MAX_ATTEMPTS: i64 = 5;
const EMAIL_CODE_DIGITS: u64 = 1_000_000;

/// 发信额度：同一邮箱两次发码最小间隔 60 秒。
const EMAIL_RESEND_INTERVAL: f64 = 60.0;
/// 同一邮箱 24 小时最多 5 封。
const EMAIL_DAILY_LIMIT: i64 = 5;
/// 同一来源 IP 10 分钟最多 10 次。
const SOURCE_TEN_MINUTES: f64 = 600.0;
const SOURCE_TEN_MINUTES_LIMIT: i64 = 10;
/// 同一来源 IP 24 小时最多 30 次。
const SOURCE_DAILY_LIMIT: i64 = 30;
/// 全站 24 小时最多 100 次。
const GLOBAL_DAILY_LIMIT: i64 = 100;
const DAY: f64 = 86400.0;

#[derive(Debug)]
pub enum StoreError {
    /// 领域规则失败（校验、重复、验证码、额度），携带对外契约。
    Domain(IdentityFailure),
    /// 存储层故障。向上一层表现为 500 internal_error。
    Storage(rusqlite::Error),
}

impl StoreError {
    pub fn status(&self) -> u16 {
        match self {
            Self::Domain(failure) => failure.status(),
            Self::Storage(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::Domain(failure) => failure.code(),
            Self::Storage(_) => "internal_error",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Domain(failure) => failure.message().to_string(),
            Self::Storage(_) => "服务暂时不可用，请稍后重试。".to_string(),
        }
    }

    pub fn headers(&self) -> Vec<(String, String)> {
        match self {
            Self::Domain(failure) => failure.headers(),
            Self::Storage(_) => Vec::new(),
        }
    }
}

impl From<IdentityFailure> for StoreError {
    fn from(failure: IdentityFailure) -> Self {
        Self::Domain(failure)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Storage(error)
    }
}

fn now_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn storage_failure(error: rusqlite::Error) -> StoreError {
    StoreError::Storage(error)
}

pub struct IdentityStore {
    db_path: PathBuf,
    session_ttl: f64,
    verification_key: Vec<u8>,
}

/// 额度规则的统计维度（五条二元组）。
enum QuotaScope {
    Email(String),
    Source(Vec<u8>),
    Global,
}

impl QuotaScope {
    fn clause(&self) -> (&'static str, Option<SqlValue>) {
        match self {
            Self::Email(email) => ("email = ?1", Some(SqlValue::Text(email.clone()))),
            Self::Source(hash) => ("source_hash = ?1", Some(SqlValue::Blob(hash.clone()))),
            Self::Global => ("1 = 1", None),
        }
    }
}

struct QuotaRule {
    scope: QuotaScope,
    window: f64,
    limit: i64,
}

impl IdentityStore {
    pub fn new(db_path: &Path) -> Result<Self, IdentityInitError> {
        Self::with_session_ttl(db_path, SESSION_TTL)
    }

    pub fn with_session_ttl(db_path: &Path, session_ttl: f64) -> Result<Self, IdentityInitError> {
        if !session_ttl.is_finite() || session_ttl <= 0.0 {
            return Err(IdentityInitError(
                "session_ttl must be a positive finite number".to_string(),
            ));
        }
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| IdentityInitError(format!("create db dir: {e}")))?;
        }
        let mut store = Self {
            db_path: db_path.to_path_buf(),
            session_ttl,
            verification_key: Vec::new(),
        };
        store.initialize()?;
        Ok(store)
    }

    fn connect(&self) -> Result<Connection, rusqlite::Error> {
        sqlite::open(&self.db_path)
    }

    fn initialize(&mut self) -> Result<(), IdentityInitError> {
        let mut connection = self
            .connect()
            .map_err(|e| IdentityInitError(format!("open db: {e}")))?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| IdentityInitError(format!("journal_mode: {e}")))?;
        let key_path = self.db_path.with_file_name(format!(
            "{}.verification-key",
            self.db_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("avum.sqlite3")
        ));
        if !key_path.exists() {
            let key = crypto::random_bytes(32);
            std::fs::write(&key_path, &key)
                .map_err(|e| IdentityInitError(format!("write key: {e}")))?;
        }
        self.verification_key =
            std::fs::read(&key_path).map_err(|e| IdentityInitError(format!("read key: {e}")))?;
        if self.verification_key.len() != 32 {
            return Err(IdentityInitError(
                "Invalid email verification key".to_string(),
            ));
        }
        // 迁移链（登记表制）：v1 账号/会话 → v2 邮箱列 → v3 验证码/发信额度
        // → v5 清场（DROP 历史上由本域代建的签到四表——签到域已拆独立库，
        // 搬迁由 checkin 域启动时完成，顺序由 main 保证）。v4 空号留作历史。
        let legacy_version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|e| IdentityInitError(format!("user_version: {e}")))?;
        let mut migrations = sqlite::Migrations::new(&mut connection, "identity")
            .map_err(|e| IdentityInitError(format!("migrations table: {e}")))?;
        if migrations
            .current()
            .map_err(|e| IdentityInitError(format!("migrations read: {e}")))?
            == 0
            && legacy_version > 0
        {
            // 预拆分时代的老库：user_version 4 = 身份 v3 全部就位 + 签到表在库
            migrations
                .seed_min(3)
                .map_err(|e| IdentityInitError(format!("migrations seed: {e}")))?;
        }
        migrations
            .step(
                1,
                "CREATE TABLE IF NOT EXISTS users (
                    id TEXT PRIMARY KEY,
                    username TEXT NOT NULL,
                    username_key TEXT NOT NULL UNIQUE,
                    password_salt BLOB NOT NULL,
                    password_hash BLOB NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS sessions (
                    token_hash BLOB PRIMARY KEY,
                    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                    created_at REAL NOT NULL,
                    expires_at REAL NOT NULL
                );
                CREATE INDEX IF NOT EXISTS sessions_user_id ON sessions(user_id);
                CREATE INDEX IF NOT EXISTS sessions_expires_at ON sessions(expires_at);",
            )
            .map_err(|e| IdentityInitError(format!("migrate v1: {e}")))?;
        migrations
            .step(
                2,
                "ALTER TABLE users ADD COLUMN email TEXT;
                 CREATE UNIQUE INDEX IF NOT EXISTS users_email ON users(email);",
            )
            .map_err(|e| IdentityInitError(format!("migrate v2: {e}")))?;
        migrations
            .step(
                3,
                "ALTER TABLE users ADD COLUMN email_verified_at TEXT;
                 CREATE TABLE IF NOT EXISTS email_codes (
                     email TEXT PRIMARY KEY, request_id TEXT NOT NULL,
                     code_hash BLOB NOT NULL, expires_at REAL NOT NULL,
                     attempts INTEGER NOT NULL DEFAULT 0, delivered INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE IF NOT EXISTS email_send_events (
                     request_id TEXT PRIMARY KEY, email TEXT NOT NULL,
                     source_hash BLOB NOT NULL, created_at REAL NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS email_events_created ON email_send_events(created_at);",
            )
            .map_err(|e| IdentityInitError(format!("migrate v3: {e}")))?;
        // v5 清场：签到四表已随一域一库拆往 checkin.db（v4 空号 = 曾是代建签到表）
        migrations
            .step(
                5,
                "DROP TABLE IF EXISTS ledger;
                 DROP TABLE IF EXISTS checkins;
                 DROP TABLE IF EXISTS profiles;
                 DROP TABLE IF EXISTS market;",
            )
            .map_err(|e| IdentityInitError(format!("migrate v5: {e}")))?;
        // v6 角色：管理员不再靠用户名。老库把历史管理员一次性回填为 admin；
        // 之后只认 users.role，换管理员走 ADMIN_USER_ID 或手动改库。
        let admin_name = ADMIN_USERNAME.replace('\'', "''");
        migrations
            .step(
                6,
                &format!(
                    "ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'user';
                     UPDATE users SET role = 'admin' WHERE username = '{admin_name}';"
                ),
            )
            .map_err(|e| IdentityInitError(format!("migrate v6: {e}")))?;
        // v7 注册资料：性别只入库，暂不参与称谓/头像等业务。
        migrations
            .step(
                7,
                "ALTER TABLE users ADD COLUMN gender TEXT NOT NULL DEFAULT 'undisclosed';
                 ALTER TABLE users ADD COLUMN custom_gender TEXT;",
            )
            .map_err(|e| IdentityInitError(format!("migrate v7: {e}")))?;
        // 代码手动指定的管理员：换人只改 kernel::config::ADMIN_USER_ID。
        // 只提升、不降级，避免误伤手工授予的其他 admin。
        if !ADMIN_USER_ID.is_empty() {
            connection
                .execute(
                    "UPDATE users SET role = 'admin' WHERE id = ?1",
                    rusqlite::params![ADMIN_USER_ID],
                )
                .map_err(|e| IdentityInitError(format!("apply admin id: {e}")))?;
        }
        Ok(())
    }

    fn code_hash(&self, email: &str, request_id: &str, code: &str) -> Vec<u8> {
        crypto::hmac_sha256(
            &self.verification_key,
            format!("{email}\0{request_id}\0{code}").as_bytes(),
        )
    }

    fn source_hash(&self, source: &str) -> Vec<u8> {
        crypto::hmac_sha256(&self.verification_key, source.as_bytes())
    }

    fn create_session(&self, connection: &Connection, user_id: &str) -> rusqlite::Result<String> {
        let token = crypto::random_urlsafe(32);
        let now = now_epoch();
        connection.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            rusqlite::params![now],
        )?;
        connection.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                crypto::sha256(token.as_bytes()),
                user_id,
                now,
                now + self.session_ttl
            ],
        )?;
        Ok(token)
    }

    pub fn issue_email_code(
        &self,
        email_value: &serde_json::Value,
        source: &str,
    ) -> Result<serde_json::Value, StoreError> {
        let email = Email::parse(email_value)?;
        let now = now_epoch();
        let request_id = crypto::random_urlsafe(24);
        let code = format!(
            "{:0width$}",
            crypto::random_below(EMAIL_CODE_DIGITS),
            width = 6
        );
        let source_hash = self.source_hash(source);
        let mut connection = self.connect().map_err(storage_failure)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_failure)?;
        let taken: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM users WHERE email = ?1",
                rusqlite::params![email.as_str()],
                |row| row.get(0),
            )
            .ok();
        if taken.is_some() {
            return Err(IdentityFailure::EmailTaken.into());
        }
        transaction.execute(
            "DELETE FROM email_send_events WHERE created_at <= ?1",
            rusqlite::params![now - DAY],
        )?;
        transaction.execute(
            "DELETE FROM email_codes WHERE expires_at <= ?1",
            rusqlite::params![now],
        )?;
        let rules = [
            QuotaRule {
                scope: QuotaScope::Email(email.as_str().to_string()),
                window: EMAIL_RESEND_INTERVAL,
                limit: 1,
            },
            QuotaRule {
                scope: QuotaScope::Email(email.as_str().to_string()),
                window: DAY,
                limit: EMAIL_DAILY_LIMIT,
            },
            QuotaRule {
                scope: QuotaScope::Source(source_hash.clone()),
                window: SOURCE_TEN_MINUTES,
                limit: SOURCE_TEN_MINUTES_LIMIT,
            },
            QuotaRule {
                scope: QuotaScope::Source(source_hash.clone()),
                window: DAY,
                limit: SOURCE_DAILY_LIMIT,
            },
            QuotaRule {
                scope: QuotaScope::Global,
                window: DAY,
                limit: GLOBAL_DAILY_LIMIT,
            },
        ];
        let mut retry: f64 = 0.0;
        for rule in &rules {
            let (clause, value) = rule.scope.clause();
            let sql = format!(
                "SELECT count(*), min(created_at) FROM email_send_events WHERE {clause} AND created_at > ?2"
            );
            let (count, first): (i64, Option<f64>) = transaction
                .query_row(&sql, rusqlite::params![value, now - rule.window], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .map_err(storage_failure)?;
            if count >= rule.limit {
                if let Some(first) = first {
                    retry = retry.max((first + rule.window - now).ceil());
                }
            }
        }
        if retry > 0.0 {
            return Err(IdentityFailure::EmailRateLimited {
                retry_after: retry.max(1.0) as u64,
            }
            .into());
        }
        transaction.execute(
            "INSERT INTO email_send_events VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![request_id, email.as_str(), source_hash, now],
        )?;
        transaction.execute(
            "INSERT INTO email_codes (email, request_id, code_hash, expires_at)
            VALUES (?1, ?2, ?3, ?4) ON CONFLICT(email) DO UPDATE SET
            request_id = excluded.request_id, code_hash = excluded.code_hash,
            expires_at = excluded.expires_at, attempts = 0, delivered = 0",
            rusqlite::params![
                email.as_str(),
                request_id,
                self.code_hash(email.as_str(), &request_id, &code),
                now + EMAIL_CODE_TTL
            ],
        )?;
        transaction.commit().map_err(storage_failure)?;
        Ok(json!({
            "email": email.as_str(),
            "request_id": request_id,
            "code": code,
        }))
    }

    pub fn complete_email_delivery(
        &self,
        request_id: &str,
        accepted: bool,
    ) -> Result<(), StoreError> {
        let connection = self.connect().map_err(storage_failure)?;
        if accepted {
            connection
                .execute(
                    "UPDATE email_codes SET delivered = 1 WHERE request_id = ?1",
                    rusqlite::params![request_id],
                )
                .map_err(storage_failure)?;
        } else {
            connection
                .execute(
                    "DELETE FROM email_codes WHERE request_id = ?1",
                    rusqlite::params![request_id],
                )
                .map_err(storage_failure)?;
        }
        Ok(())
    }

    fn check_email_code(
        &self,
        connection: &Connection,
        email: &Email,
        code: &str,
    ) -> Result<(), IdentityFailure> {
        let row = connection
            .query_row(
                "SELECT request_id, code_hash, expires_at, attempts, delivered FROM email_codes WHERE email = ?1",
                rusqlite::params![email.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>("request_id")?,
                        row.get::<_, Vec<u8>>("code_hash")?,
                        row.get::<_, f64>("expires_at")?,
                        row.get::<_, i64>("attempts")?,
                        row.get::<_, i64>("delivered")?,
                    ))
                },
            )
            .ok();
        let Some((request_id, code_hash, expires_at, attempts, delivered)) = row else {
            return Err(IdentityFailure::CodeInvalidOrExpired);
        };
        if delivered == 0 || expires_at <= now_epoch() || attempts >= EMAIL_CODE_MAX_ATTEMPTS {
            return Err(IdentityFailure::CodeInvalidOrExpired);
        }
        let supplied = self.code_hash(email.as_str(), &request_id, code);
        if subtle_ct_eq(&supplied, &code_hash) {
            return Ok(());
        }
        let _ = connection.execute(
            "UPDATE email_codes SET attempts = attempts + 1 WHERE email = ?1",
            rusqlite::params![email.as_str()],
        );
        Err(IdentityFailure::CodeMismatch)
    }

    pub fn register(
        &self,
        username_value: &serde_json::Value,
        password_value: &serde_json::Value,
        email_value: &serde_json::Value,
        code: &serde_json::Value,
    ) -> Result<AuthSuccess, StoreError> {
        self.register_with_gender(
            username_value,
            password_value,
            email_value,
            code,
            &serde_json::Value::Null,
            &serde_json::Value::Null,
        )
    }

    pub fn register_with_gender(
        &self,
        username_value: &serde_json::Value,
        password_value: &serde_json::Value,
        email_value: &serde_json::Value,
        code: &serde_json::Value,
        gender_value: &serde_json::Value,
        custom_gender_value: &serde_json::Value,
    ) -> Result<AuthSuccess, StoreError> {
        let username = Username::parse(username_value)?;
        if username.display() == ADMIN_USERNAME {
            return Err(IdentityFailure::UsernameReserved.into());
        }
        let (gender, custom_gender) = parse_gender(gender_value, custom_gender_value)?;
        let password_bytes = validate_password(password_value)?;
        let email = Email::parse(email_value)?;
        let Some(code_text) = code.as_str() else {
            return Err(IdentityFailure::CodeMissing.into());
        };
        if !crate::domains::identity::validation::is_valid_code(code_text) {
            return Err(IdentityFailure::CodeMissing.into());
        }
        let user_id = uuid::Uuid::new_v4().to_string();
        let created_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut connection = self.connect().map_err(storage_failure)?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_failure)?;
        let taken: Option<i64> = transaction
            .query_row(
                "SELECT 1 FROM users WHERE email = ?1",
                rusqlite::params![email.as_str()],
                |row| row.get(0),
            )
            .ok();
        if taken.is_some() {
            return Err(IdentityFailure::EmailTaken.into());
        }
        let verification = self.check_email_code(&transaction, &email, code_text);
        if verification.is_ok() {
            let salt = crypto::random_bytes(crypto::SCRYPT_SALT_BYTES);
            let hash = crypto::password_hash(&password_bytes, &salt);
            let insert = transaction.execute(
                "INSERT INTO users
                (id, username, username_key, password_salt, password_hash, created_at, email, email_verified_at, role, gender, custom_gender)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'user', ?9, ?10)",
                rusqlite::params![
                    user_id,
                    username.display(),
                    username.key(),
                    salt,
                    hash,
                    created_at,
                    email.as_str(),
                    created_at,
                    gender,
                    custom_gender
                ],
            );
            if let Err(rusqlite::Error::SqliteFailure(error, _)) = &insert {
                if error.code == rusqlite::ErrorCode::ConstraintViolation {
                    let name_taken: Option<i64> = transaction
                        .query_row(
                            "SELECT 1 FROM users WHERE username_key = ?1",
                            rusqlite::params![username.key()],
                            |row| row.get(0),
                        )
                        .ok();
                    if name_taken.is_some() {
                        return Err(IdentityFailure::UsernameTaken.into());
                    }
                    return Err(IdentityFailure::EmailTaken.into());
                }
            }
            insert.map_err(storage_failure)?;
            let token = self.create_session(&transaction, &user_id)?;
            transaction
                .execute(
                    "DELETE FROM email_codes WHERE email = ?1",
                    rusqlite::params![email.as_str()],
                )
                .map_err(storage_failure)?;
            transaction.commit().map_err(storage_failure)?;
            return Ok(AuthSuccess {
                user: json!({
                    "id": user_id,
                    "username": username.display(),
                    "createdAt": created_at,
                    "role": "user",
                }),
                token,
            });
        }
        // 验证码失败的尝试计数需要随事务提交后再抛错。
        let failure = verification.unwrap_err();
        transaction.commit().map_err(storage_failure)?;
        Err(failure.into())
    }

    /// 直接建一个 role=admin 的账号（mkadmin 工具入口）：不走注册流程、
    /// 不需要验证码——全新部署没有管理员时的那扇门。salt/hash 与注册同源。
    pub fn register_raw_admin(
        &self,
        username_display: &str,
        username_key: &str,
        password_bytes: &[u8],
        email: &str,
    ) -> Result<(), StoreError> {
        let user_id = uuid::Uuid::new_v4().to_string();
        let created_at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let salt = crate::kernel::crypto::random_bytes(crate::kernel::crypto::SCRYPT_SALT_BYTES);
        let hash = crate::kernel::crypto::password_hash(password_bytes, &salt);
        let mut connection = self.connect().map_err(storage_failure)?;
        connection
            .execute(
                "INSERT INTO users
                (id, username, username_key, password_salt, password_hash, created_at, email, email_verified_at, role, gender, custom_gender)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'admin', 'undisclosed', NULL)",
                rusqlite::params![
                    user_id,
                    username_display,
                    username_key,
                    salt,
                    hash,
                    created_at,
                    email,
                    created_at,
                ],
            )
            .map_err(|error| {
                if let rusqlite::Error::SqliteFailure(failure, _) = &error {
                    if failure.code == rusqlite::ErrorCode::ConstraintViolation {
                        return storage_failure(error);
                    }
                }
                storage_failure(error)
            })?;
        Ok(())
    }

    pub fn login(
        &self,
        username_value: &serde_json::Value,
        password_value: &serde_json::Value,
    ) -> Result<AuthSuccess, StoreError> {
        let Some(identifier) =
            crate::domains::identity::validation::normalize_identifier(username_value)
        else {
            // 登录时用户名不是字符串 → invalid_username（400）
            return Err(IdentityFailure::UsernameMissing.into());
        };
        let password_bytes = validate_password(password_value)?;
        let (lookup_key, by_email) = if identifier.contains('@') {
            (Email::parse(&json!(identifier))?.as_str().to_string(), true)
        } else {
            (
                Username::parse(&json!(identifier))?.key().to_string(),
                false,
            )
        };
        let lookup = if by_email {
            "SELECT id, username, created_at, password_salt, password_hash, role FROM users WHERE email = ?1"
        } else {
            "SELECT id, username, created_at, password_salt, password_hash, role FROM users WHERE username_key = ?1"
        };
        let row: Option<(String, String, String, Vec<u8>, Vec<u8>, String)> = {
            let connection = self.connect().map_err(storage_failure)?;
            connection
                .query_row(lookup, rusqlite::params![lookup_key], |row| {
                    Ok((
                        row.get("id")?,
                        row.get("username")?,
                        row.get("created_at")?,
                        row.get("password_salt")?,
                        row.get("password_hash")?,
                        row.get("role")?,
                    ))
                })
                .ok()
        };
        // 用户不存在时用哑盐照常运算，保证响应时间不泄露账号是否存在。
        let (salt, expected_hash) = match &row {
            Some((_, _, _, salt, hash, _)) => (salt.clone(), hash.clone()),
            None => (
                crypto::random_bytes(crypto::SCRYPT_SALT_BYTES),
                vec![0u8; crypto::PASSWORD_HASH_BYTES],
            ),
        };
        let verified = subtle_ct_eq(
            &crypto::password_hash(&password_bytes, &salt),
            &expected_hash,
        );
        if !verified || row.is_none() {
            return Err(IdentityFailure::InvalidCredentials.into());
        }
        let (id, username, created_at, _, _, role) = row.expect("row checked above");
        let connection = self.connect().map_err(storage_failure)?;
        let token = self.create_session(&connection, &id)?;
        Ok(AuthSuccess {
            user: json!({
                "id": id,
                "username": username,
                "createdAt": created_at,
                "role": role,
            }),
            token,
        })
    }

    /// 用户名占用查询（注册表单静默查重用）：纯读，按 casefold 键命中。
    pub fn username_taken(&self, key: &str) -> Result<bool, StoreError> {
        let connection = self.connect().map_err(storage_failure)?;
        let taken = connection
            .query_row(
                "SELECT 1 FROM users WHERE username_key = ?1",
                rusqlite::params![key],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(storage_failure)?
            .is_some();
        Ok(taken)
    }

    pub fn get_user(&self, token: &str) -> Result<Option<PublicUser>, StoreError> {
        let Some(token_hash) = token_hash(token) else {
            return Ok(None);
        };
        let connection = self.connect().map_err(storage_failure)?;
        let row = connection
            .query_row(
                "SELECT users.id, users.username, users.created_at, users.role
                FROM sessions JOIN users ON users.id = sessions.user_id
                WHERE sessions.token_hash = ?1 AND sessions.expires_at > ?2",
                rusqlite::params![token_hash, now_epoch()],
                |row| {
                    Ok(PublicUser {
                        id: row.get(0)?,
                        username: row.get(1)?,
                        created_at: row.get(2)?,
                        role: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(storage_failure)?;
        Ok(row)
    }

    pub fn logout(&self, token: &str) -> Result<(), StoreError> {
        let Some(token_hash) = token_hash(token) else {
            return Ok(());
        };
        let connection = self.connect().map_err(storage_failure)?;
        connection
            .execute(
                "DELETE FROM sessions WHERE token_hash = ?1",
                rusqlite::params![token_hash],
            )
            .map_err(storage_failure)?;
        Ok(())
    }
}

fn token_hash(token: &str) -> Option<Vec<u8>> {
    if token.is_empty() || token.len() > 512 || !token.is_ascii() {
        return None;
    }
    Some(crypto::sha256(token.as_bytes()))
}

/// 注册性别：只做枚举/长度校验并入库，不参与后续业务。
fn parse_gender(
    gender: &serde_json::Value,
    custom: &serde_json::Value,
) -> Result<(String, Option<String>), IdentityFailure> {
    let gender = match gender {
        serde_json::Value::Null => "undisclosed",
        serde_json::Value::String(value) => value.trim(),
        _ => return Err(IdentityFailure::GenderInvalid),
    };
    if !matches!(gender, "male" | "female" | "undisclosed" | "custom") {
        return Err(IdentityFailure::GenderInvalid);
    }
    let custom = match custom {
        serde_json::Value::Null => "",
        serde_json::Value::String(value) => value.trim(),
        _ => return Err(IdentityFailure::GenderInvalid),
    };
    if custom.chars().count() > 32 {
        return Err(IdentityFailure::GenderInvalid);
    }
    let custom = if gender == "custom" && !custom.is_empty() {
        Some(custom.to_string())
    } else {
        None
    };
    Ok((gender.to_string(), custom))
}

fn subtle_ct_eq(left: &[u8], right: &[u8]) -> bool {
    use subtle::ConstantTimeEq;
    left.ct_eq(right).into()
}

impl From<StoreError> for crate::kernel::http::errors::ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Domain(failure) => failure.into(),
            StoreError::Storage(db_error) => {
                tracing::error!(db_error = %db_error, "storage failure; responding 500");
                crate::kernel::http::errors::ApiError::new(
                    "服务暂时不可用，请稍后重试。",
                    500,
                    "internal_error",
                )
            }
        }
    }
}
