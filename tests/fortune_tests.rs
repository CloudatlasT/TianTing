//! 签到域集成测试：一域一库（v1 自建表）→ 签到幂等 → 快照一致性 →
//! 每日计息 → 启动补偿。存储层全链路；HTTP 契约由 http_tests 锁身份域。
//! 拆库后签到表无外键（跨库引不了 users），用户播种不再需要。

use std::path::{Path, PathBuf};
use tianting::domains::checkin::CheckinStore;

fn harness() -> (tempfile::TempDir, PathBuf, CheckinStore) {
    let directory = tempfile::tempdir().expect("temp dir");
    let db_path = directory.path().join("checkin.sqlite3");
    let public = Path::new(env!("CARGO_MANIFEST_DIR")).join("public");
    let store = CheckinStore::new(&db_path, &public).expect("checkin store");
    (directory, db_path, store)
}

#[test]
fn sign_is_idempotent_per_day_and_snapshot_matches_ledger() {
    let (_directory, db_path, store) = harness();
    let (first, already) = store
        .sign(
            "user-1",
            "迁安",
            "2026-10-03",
            "2026-10-03T09:00:00Z",
            "2026-10-03T09:00:00+08:00",
            77,
        )
        .expect("first sign");
    assert!(!already);
    assert_eq!(first["signedIn"], serde_json::json!(true));
    assert_eq!(first["name"], serde_json::json!("迁安"));
    assert_eq!(first["signTime"], serde_json::json!("2026-10-03T09:00:00Z"));
    assert_eq!(first["luck"], serde_json::json!(77));
    assert_eq!(first["businessDay"], serde_json::json!("2026-10-03"));
    let exp = first["gainedExp"].as_i64().expect("gainedExp");
    assert!(exp > 0, "签到应入账经验: {first}");
    assert_eq!(first["totalExp"], serde_json::json!(exp));
    assert!(first["walletBalance"].as_i64().expect("wallet") > 0);
    assert_eq!(first["bankBalance"], serde_json::json!(0));
    assert!(first["eventName"].as_str().expect("event").len() > 0);

    // 同日重复：幂等返回已签，账目不新增
    let (second, already) = store
        .sign(
            "user-1",
            "迁安",
            "2026-10-03",
            "2026-10-03T18:00:00Z",
            "2026-10-03T18:00:00+08:00",
            77,
        )
        .expect("second sign");
    assert!(already);
    assert_eq!(second["totalExp"], first["totalExp"]);
    assert_eq!(second["walletBalance"], first["walletBalance"]);
    assert_eq!(second["gainedExp"], first["gainedExp"]);

    // 快照端点读同一份账本
    let snapshot = store
        .snapshot("user-1", "迁安", "2026-10-03")
        .expect("snapshot");
    assert_eq!(snapshot, first);
}

#[test]
fn unsigned_snapshot_is_empty_standby() {
    let (_directory, _db_path, store) = harness();
    let snapshot = store
        .snapshot("nobody", "陌路人", "2026-10-03")
        .expect("snapshot");
    assert_eq!(snapshot["signedIn"], serde_json::json!(false));
    assert_eq!(snapshot["name"], serde_json::json!("陌路人"));
    assert_eq!(snapshot["luck"], serde_json::Value::Null);
    assert_eq!(snapshot["walletBalance"], serde_json::json!(0));
    assert_eq!(snapshot["businessDay"], serde_json::json!("2026-10-03"));
}

#[test]
fn daily_settlement_is_idempotent_within_day() {
    let (_directory, db_path, store) = harness();
    {
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection
            .execute(
                "INSERT INTO profiles (user_id, bank_demand, bank_fixed, bank_fixed_rate, updated_at)
                 VALUES ('saver', 100000, 50000, 0.10, '2026-10-02T00:00:00+08:00')",
                [],
            )
            .expect("seed profile");
    }
    let first = store
        .daily_settlement("2026-10-03T00:00:10+08:00")
        .expect("first settlement");
    assert_eq!(first, 1);
    let (demand_after_first, unseen_after_first): (i64, i64) = {
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection
            .query_row(
                "SELECT bank_demand, interest_unseen_demand FROM profiles WHERE user_id = 'saver'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("profile after first")
    };
    let second = store
        .daily_settlement("2026-10-03T12:00:00+08:00")
        .expect("second settlement");
    assert_eq!(second, 0, "同一天第二次结算必须跳过");
    let (demand_after_second, unseen_after_second): (i64, i64) = {
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection
            .query_row(
                "SELECT bank_demand, interest_unseen_demand FROM profiles WHERE user_id = 'saver'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("profile after second")
    };
    assert_eq!(demand_after_second, demand_after_first);
    assert_eq!(unseen_after_second, unseen_after_first);
    let last_day: String = {
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection
            .query_row(
                "SELECT last_settled_day FROM market WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .expect("last settled day")
    };
    assert_eq!(last_day, "2026-10-03");
}

#[test]
fn daily_settlement_accrues_interest_into_demand_balance() {
    let (_directory, db_path, store) = harness();
    // 造档案：活期 100000，定期 50000（固定利率 10%）
    {
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection
            .execute(
                "INSERT INTO profiles (user_id, bank_demand, bank_fixed, bank_fixed_rate, updated_at)
                 VALUES ('saver', 100000, 50000, 0.10, '2026-10-02T00:00:00+08:00')",
                [],
            )
            .expect("seed profile");
    }
    let settled = store
        .daily_settlement("2026-10-03T00:00:10+08:00")
        .expect("settlement");
    assert_eq!(settled, 1, "只有 saver 一个有余额账户");
    let snapshot = store
        .snapshot("saver", "saver", "2026-10-03")
        .expect("snapshot");
    // 首步利率自 0.03 随机游走（单步 ±0.8% 内），demand 利息 = floor(100000 × rate)，
    // fixed 利息 = floor(50000 × 0.10) = 5000；利息全进活期。快照的 bankBalance
    // 是活期+定期合计（原身 callSignin 的 deposit + fixedDeposit 口径）
    let bank = snapshot["bankBalance"].as_i64().expect("bank");
    assert!(
        bank >= 100000 + 1500 + 5000 + 50000,
        "本息应入账: {snapshot}"
    );
    assert!(
        bank <= 100000 + 5000 + 5000 + 50000,
        "首步利率应仍在 5% 内: {snapshot}"
    );
    // 市场单行已推进且历史留痕
    let connection = rusqlite::Connection::open(&db_path).expect("open");
    let (rate, history): (f64, String) = connection
        .query_row(
            "SELECT base_rate, history FROM market WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("market row");
    assert!((0.005..=0.20).contains(&rate));
    assert!(history.len() > 4, "history 应有记录: {history}");
}

#[test]
fn catch_up_runs_once_when_server_was_off_overnight() {
    let (_directory, db_path, store) = harness();
    {
        // 把市场行拨回两天前：模拟服务跨天没开
        let connection = rusqlite::Connection::open(&db_path).expect("open");
        connection.execute("INSERT OR IGNORE INTO market (id, last_update) VALUES (1, '2026-10-01T00:00:00+08:00')", []).expect("seed market");
        connection
            .execute(
                "UPDATE market SET last_update = '2026-10-01T00:00:00+08:00' WHERE id = 1",
                [],
            )
            .expect("backdate market");
    }
    let ran = store
        .catch_up_if_needed("2026-10-03", "2026-10-03T08:00:00+08:00")
        .expect("catch up");
    assert!(ran, "last_update 早于今天，应补跑");
    let ran_again = store
        .catch_up_if_needed("2026-10-03", "2026-10-03T09:00:00+08:00")
        .expect("catch up again");
    assert!(!ran_again, "同日不重复结算");
}
