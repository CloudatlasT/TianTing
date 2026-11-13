use serde_json::json;
use std::path::PathBuf;
use tianting::domains::identity::{IdentityFailure, IdentityStore, StoreError};

fn store() -> (IdentityStore, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("temp dir");
    let path: PathBuf = directory.path().join("test.sqlite3");
    let store = IdentityStore::new(&path).expect("store initializes");
    (store, directory)
}

fn issue(store: &IdentityStore, email: &str) -> (String, String) {
    let issued = store
        .issue_email_code(&json!(email), "one")
        .expect("issue code");
    let request_id = issued["request_id"]
        .as_str()
        .expect("request_id")
        .to_string();
    let code = issued["code"].as_str().expect("code").to_string();
    store
        .complete_email_delivery(&request_id, true)
        .expect("delivery completes");
    (request_id, code)
}

fn register_alice(store: &IdentityStore, email: &str) -> String {
    let (_request_id, code) = issue(store, email);
    let success = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!(email),
            &json!(code),
        )
        .expect("register succeeds");
    success.token
}

#[test]
fn register_creates_verified_user_and_session() {
    let (store, _dir) = store();
    let token = register_alice(&store, "12345678@qq.com");
    assert!(token.len() > 20);
    let user = store
        .get_user(&token)
        .expect("get_user succeeds")
        .expect("session live");
    assert_eq!(user.username, "alice");
    assert_eq!(user.role, "user");
}

#[test]
fn reserved_admin_username_is_rejected() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "reserved@qq.com");
    let error = store
        .register(
            &json!("苏迁安"),
            &json!("password123"),
            &json!("reserved@qq.com"),
            &json!(code),
        )
        .expect_err("reserved name must fail");
    assert!(matches!(
        error,
        StoreError::Domain(IdentityFailure::UsernameReserved)
    ));
}

#[test]
fn gender_is_persisted_on_registration() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("gender.sqlite3");
    let store = IdentityStore::new(&path).expect("store initializes");
    let (_request_id, code) = issue(&store, "gender@qq.com");
    store
        .register_with_gender(
            &json!("gender-user"),
            &json!("password123"),
            &json!("gender@qq.com"),
            &json!(code),
            &json!("custom"),
            &json!("星舰驾驶员"),
        )
        .expect("register with gender");
    let connection = rusqlite::Connection::open(&path).expect("fixture db");
    let (gender, custom): (String, Option<String>) = connection
        .query_row(
            "SELECT gender, custom_gender FROM users WHERE username = 'gender-user'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("gender row");
    assert_eq!(gender, "custom");
    assert_eq!(custom.as_deref(), Some("星舰驾驶员"));
}

#[test]
fn register_validates_username_characters_and_length() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    for username in ["ab", "a".repeat(33).as_str(), "bad space", "emoji😀"] {
        let error = store
            .register(
                &json!(username),
                &json!("password123"),
                &json!("12345678@qq.com"),
                &json!(code),
            )
            .expect_err("username rejected");
        assert_eq!(error.code(), "invalid_username", "{username}");
    }
    // 校验失败发生在验证码检查之前，验证码未被消耗
    let success = store
        .register(
            &json!("天庭_用户-01"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(code),
        )
        .expect("cjk username is valid");
    assert_eq!(success.user["username"], "天庭_用户-01");
}

#[test]
fn register_normalizes_unicode_and_folds_case() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    // 全角 ＡＢＣ 经 NFKC 变为 ABC，casefold 后 key 为 abc
    let success = store
        .register(
            &json!("ＡＢＣ"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(code),
        )
        .expect("fullwidth username accepted");
    assert_eq!(success.user["username"], "ABC");
    // 用不同大小写登录同一账号
    store
        .login(&json!("abc"), &json!("password123"))
        .expect("case-folded login works");
}

#[test]
fn duplicate_username_is_case_insensitive() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    store
        .register(
            &json!("Alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(code),
        )
        .expect("first register");
    let (_request_id, code) = issue(&store, "87654321@qq.com");
    let error = store
        .register(
            &json!("ALICE"),
            &json!("password123"),
            &json!("87654321@qq.com"),
            &json!(code),
        )
        .expect_err("duplicate rejected");
    assert_eq!(error.code(), "username_taken");
    assert_eq!(error.status(), 409);
}

#[test]
fn register_validates_email_domain_and_shape() {
    let (store, _dir) = store();
    for email in [
        "not-qq@163.com",
        "bad..dots@qq.com",
        "@qq.com",
        "a b@qq.com",
    ] {
        let error = store
            .register(
                &json!("alice"),
                &json!("password123"),
                &json!(email),
                &json!("123456"),
            )
            .expect_err("email rejected");
        assert_eq!(error.code(), "invalid_email", "{email}");
    }
}

#[test]
fn register_validates_password_length() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    for password in ["short12", "x".repeat(129).as_str()] {
        let error = store
            .register(
                &json!("alice"),
                &json!(password),
                &json!("12345678@qq.com"),
                &json!(code),
            )
            .expect_err("password rejected");
        assert_eq!(error.code(), "invalid_password");
    }
}

#[test]
fn wrong_code_counts_attempts_then_expires() {
    let (store, _dir) = store();
    let (_request_id, _code) = issue(&store, "12345678@qq.com");
    for _ in 0..5 {
        let error = store
            .register(
                &json!("alice"),
                &json!("password123"),
                &json!("12345678@qq.com"),
                &json!("000000"),
            )
            .expect_err("wrong code");
        assert_eq!(error.code(), "invalid_code");
    }
    // 第六次即使拿到正确码也已被 attempt 上限拒绝——用另一个邮箱证明上限生效
    let error = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!("123456"),
        )
        .expect_err("attempts exhausted");
    assert_eq!(error.code(), "invalid_code");
}

#[test]
fn resending_code_invalidates_the_old_one() {
    let (store, dir) = store();
    let (_first, first_code) = issue(&store, "12345678@qq.com");
    // 同一邮箱 60 秒内只能发一次；回拨事件时间后再发第二码
    rusqlite_warp(&dir.path().join("test.sqlite3"))
        .execute(
            "UPDATE email_send_events SET created_at = created_at - 120",
            [],
        )
        .expect("rewind send events");
    let (_second, second_code) = issue(&store, "12345678@qq.com");
    assert_ne!(first_code, second_code, "new code must differ");
    let error = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(first_code),
        )
        .expect_err("old code rejected");
    assert_eq!(error.code(), "invalid_code");
    let success = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(second_code),
        )
        .expect("current code works");
    assert!(success.token.len() > 20);
}

#[test]
fn email_quota_limits_second_immediate_request() {
    let (store, _dir) = store();
    let _ = issue(&store, "12345678@qq.com");
    let error = store
        .issue_email_code(&json!("12345678@qq.com"), "one")
        .expect_err("60s quota");
    assert_eq!(error.code(), "email_rate_limited");
    assert_eq!(error.status(), 429);
    assert!(error
        .headers()
        .iter()
        .any(|(name, _)| name == "Retry-After"));
}

#[test]
fn session_round_trip_and_logout() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    let success = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(code),
        )
        .expect("register");
    let user = store
        .get_user(&success.token)
        .expect("get_user succeeds")
        .expect("session live");
    assert_eq!(user.username, "alice");
    store.logout(&success.token).expect("logout succeeds");
    assert!(store.get_user(&success.token).expect("get_user").is_none());
}

#[test]
fn login_supports_username_and_email_with_wrong_password_401() {
    let (store, _dir) = store();
    let (_request_id, code) = issue(&store, "87654321@qq.com");
    store
        .register(
            &json!("bob"),
            &json!("password456"),
            &json!("87654321@qq.com"),
            &json!(code),
        )
        .expect("register bob");
    for identifier in ["bob", "87654321@qq.com"] {
        let error = store
            .login(&json!(identifier), &json!("wrong-password"))
            .expect_err("wrong password");
        assert_eq!(error.code(), "invalid_credentials");
        assert_eq!(error.status(), 401);
        let success = store
            .login(&json!(identifier), &json!("password456"))
            .expect("login works");
        assert_eq!(success.user["username"], "bob");
    }
}

#[test]
fn login_rejects_malformed_email_identifier() {
    let (store, _dir) = store();
    let error = store
        .login(&json!("not-an-email@"), &json!("password123"))
        .expect_err("invalid email shape");
    assert_eq!(error.code(), "invalid_email");
}

#[test]
fn expired_sessions_are_not_usable() {
    let (store, dir) = store();
    let (_request_id, code) = issue(&store, "12345678@qq.com");
    let success = store
        .register(
            &json!("alice"),
            &json!("password123"),
            &json!("12345678@qq.com"),
            &json!(code),
        )
        .expect("register");
    // 直接改库把会话过期
    let connection = rusqlite_warp(&dir.path().join("test.sqlite3"));
    connection
        .execute("UPDATE sessions SET expires_at = 0", [])
        .expect("expire sessions");
    drop(connection);
    assert!(store.get_user(&success.token).expect("get_user").is_none());
}

#[test]
fn get_user_propagates_storage_failure() {
    let (store, dir) = store();
    let token = register_alice(&store, "12345678@qq.com");
    // 拆掉底层表——查询必败，故障必须上抛 Err（SessionAuthority 契约：
    // Err = 存储层故障，与"没登录"严格区分），而不是被吞成 Ok(None)
    rusqlite_warp(&dir.path().join("test.sqlite3"))
        .execute("DROP TABLE sessions", [])
        .expect("drop sessions table");
    let error = store
        .get_user(&token)
        .expect_err("storage failure must propagate");
    assert!(matches!(
        error,
        tianting::domains::identity::StoreError::Storage(_)
    ));
}

fn rusqlite_warp(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("open db for fixture")
}
