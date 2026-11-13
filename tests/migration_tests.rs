//! 签到历史搬迁回归：失败可重试、完成标记与复制同事务、旧备份文件不再阻塞。

use std::path::{Path, PathBuf};
use tianting::domains::checkin::CheckinStore;

fn legacy_fixture(path: &Path, bad_ledger_kind: bool) {
    let connection = rusqlite::Connection::open(path).expect("legacy db");
    connection
        .execute_batch(
            "CREATE TABLE profiles (
                user_id TEXT PRIMARY KEY,
                wallet INTEGER NOT NULL DEFAULT 0,
                bank_demand INTEGER NOT NULL DEFAULT 0,
                bank_fixed INTEGER NOT NULL DEFAULT 0,
                bank_fixed_rate REAL NOT NULL DEFAULT 0,
                interest_unseen_demand INTEGER NOT NULL DEFAULT 0,
                interest_unseen_fixed INTEGER NOT NULL DEFAULT 0,
                total_exp INTEGER NOT NULL DEFAULT 0,
                sign_count INTEGER NOT NULL DEFAULT 0,
                streak INTEGER NOT NULL DEFAULT 0,
                last_sign_day TEXT,
                title TEXT,
                updated_at TEXT NOT NULL
             );
             CREATE TABLE checkins (
                user_id TEXT NOT NULL,
                day TEXT NOT NULL,
                signed_at TEXT NOT NULL,
                luck INTEGER NOT NULL,
                exp_gained INTEGER NOT NULL,
                coin_gained INTEGER NOT NULL,
                streak INTEGER NOT NULL,
                streak_bonus INTEGER NOT NULL DEFAULT 0,
                event_name TEXT NOT NULL,
                event_desc TEXT NOT NULL,
                PRIMARY KEY (user_id, day)
             );
             CREATE TABLE ledger (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                amount INTEGER NOT NULL,
                balance_after INTEGER NOT NULL,
                source TEXT NOT NULL,
                day TEXT NOT NULL,
                created_at TEXT NOT NULL
             );
             CREATE TABLE market (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                trend TEXT NOT NULL DEFAULT 'flat',
                base_rate REAL NOT NULL DEFAULT 0.03,
                volatility REAL NOT NULL DEFAULT 0.05,
                last_update TEXT NOT NULL,
                history TEXT NOT NULL DEFAULT '[]'
             );
             INSERT INTO profiles
                (user_id, wallet, bank_demand, bank_fixed, total_exp, sign_count, streak,
                 last_sign_day, title, updated_at)
                VALUES ('legacy-user', 12345, 500, 700, 999, 42, 7,
                        '2026-11-11', '老用户', '2026-11-11T00:00:00+08:00');
             INSERT INTO checkins
                VALUES ('legacy-user', '2026-11-11', '2026-11-11T09:00:00+08:00',
                        88, 10, 20, 7, 5, '吉', '测试');
             INSERT INTO market
                (id, trend, base_rate, volatility, last_update, history)
                VALUES (1, 'flat', 0.03, 0.05, '2026-11-11T00:00:00+08:00', '[]');",
        )
        .expect("legacy schema");
    let kind = if bad_ledger_kind { "bad" } else { "exp" };
    connection
        .execute(
            "INSERT INTO ledger
                (user_id, kind, amount, balance_after, source, day, created_at)
             VALUES ('legacy-user', ?1, 10, 999, 'signin', '2026-11-11',
                     '2026-11-11T09:00:00+08:00')",
            rusqlite::params![kind],
        )
        .expect("legacy ledger");
}

fn public_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("public")
}

#[test]
fn legacy_copy_failure_is_retryable_and_marked_only_after_success() {
    let directory = tempfile::tempdir().expect("temp dir");
    let legacy_path = directory.path().join("avum.sqlite3");
    let checkin_path = directory.path().join("checkin.db");
    legacy_fixture(&legacy_path, true);
    // 旧版本遗留的固定名备份：新逻辑用时间戳文件名，不能因此失败。
    std::fs::write(
        directory.path().join("avum.sqlite3.bak-pre-split"),
        b"old backup",
    )
    .expect("old backup");

    let first = CheckinStore::new(&checkin_path, &public_dir());
    assert!(first.is_err(), "bad ledger kind should fail the copy");

    let connection = rusqlite::Connection::open(&checkin_path).expect("checkin db");
    let marked: Option<String> = connection
        .query_row(
            "SELECT value FROM checkin_meta WHERE key = 'legacy_copy_done'",
            [],
            |row| row.get(0),
        )
        .ok();
    assert!(marked.is_none(), "failed copy must not be marked done");
    let new_profiles: i64 = connection
        .query_row("SELECT COUNT(*) FROM profiles", [], |row| row.get(0))
        .expect("new profiles");
    assert_eq!(new_profiles, 0, "failed copy must roll back completely");
    drop(connection);
    let legacy = rusqlite::Connection::open(&legacy_path).expect("legacy db");
    let legacy_profiles: i64 = legacy
        .query_row("SELECT COUNT(*) FROM profiles", [], |row| row.get(0))
        .expect("legacy profiles");
    assert_eq!(legacy_profiles, 1, "old rows must stay in place on failure");
    drop(legacy);

    // 修复导致复制失败的数据，重启重试。
    let repair = rusqlite::Connection::open(&legacy_path).expect("legacy db");
    repair
        .execute("UPDATE ledger SET kind = 'exp' WHERE kind = 'bad'", [])
        .expect("repair ledger");
    drop(repair);

    CheckinStore::new(&checkin_path, &public_dir()).expect("retry copy succeeds");
    let connection = rusqlite::Connection::open(&checkin_path).expect("checkin db");
    let marked: String = connection
        .query_row(
            "SELECT value FROM checkin_meta WHERE key = 'legacy_copy_done'",
            [],
            |row| row.get(0),
        )
        .expect("copy marked done");
    assert_eq!(marked, "1");
    for (table, expected) in [
        ("profiles", 1),
        ("checkins", 1),
        ("ledger", 1),
        ("market", 1),
    ] {
        let count: i64 = connection
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .expect("copied count");
        assert_eq!(count, expected, "{table} count");
    }
    drop(connection);

    // 第三次启动不再重复复制 ledger。
    CheckinStore::new(&checkin_path, &public_dir()).expect("third startup");
    let connection = rusqlite::Connection::open(&checkin_path).expect("checkin db");
    let ledger_count: i64 = connection
        .query_row("SELECT COUNT(*) FROM ledger", [], |row| row.get(0))
        .expect("ledger count");
    assert_eq!(ledger_count, 1, "copy must be idempotent");
    let backups = std::fs::read_dir(directory.path())
        .expect("read temp dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("avum.sqlite3.bak-pre-split-")
        })
        .count();
    assert!(
        backups >= 1,
        "successful copy should leave a timestamped backup"
    );
}
