//! 签到域规则：每日运势、奖励随机、连签奖金、黄历事件、市场利率。
//! 全部为纯函数，算法逐条移植自原身 Cloudatlas（Koishi）的
//! signin/fortune.js、signin/signin.js、bank/market.ts——数值语义以它为准。
//! JS 与 Rust 同为 f64 语义，同构建内结果确定；不追求与旧 bot 逐位一致，
//! 只要求"同一天同一用户恒定、同算法同手感"。

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};

/// 签到基础奖励区间（Cloudatlas config 默认值）。
pub const SIGN_EXP_RANGE: (i64, i64) = (50, 150);
pub const SIGN_COIN_RANGE: (i64, i64) = (100, 500);
/// 等级倍率底数（Cloudatlas signin.js：1.15^level / 1.12^level）。
pub const EXP_LEVEL_FACTOR: f64 = 1.15;
pub const COIN_LEVEL_FACTOR: f64 = 1.12;
/// 黄历好恶分界（Cloudatlas renderer.js：luck > 40 取 good）。
pub const EVENT_GOOD_LUCK: i64 = 40;
/// 运势上限（getFortune 的 maxRange 默认 100）。
pub const LUCK_MAX_RANGE: f64 = 100.0;
/// 北京时间（UTC+8）——签到日、零点种子、计息时点全用它。
pub fn beijing_now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).expect("+08:00 is a valid offset"))
}

/// 北京日历日 "YYYY-MM-DD"。
pub fn beijing_today() -> String {
    beijing_now().format("%Y-%m-%d").to_string()
}

/// 北京日历日的零点 unix 毫秒（Cloudatlas getCnDate().setHours(0,0,0,0) 的语义，
/// 运势种子的时间分量）。
pub fn beijing_midnight_ms(day: &str) -> Option<i64> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let days = (date - NaiveDate::from_ymd_opt(1970, 1, 1).expect("epoch")).num_days();
    Some(days * 86_400_000 - 8 * 3_600_000)
}

/// day 的前一天（北京日历日）。
pub fn previous_day(day: &str) -> Option<String> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    Some((date.pred_opt()?).format("%Y-%m-%d").to_string())
}

/// 距下一个北京零点的时长（每日结算任务的睡眠目标）。
pub fn duration_until_next_beijing_midnight() -> std::time::Duration {
    let now = beijing_now();
    let tomorrow = (now.date_naive().succ_opt().unwrap_or(now.date_naive()))
        .and_hms_opt(0, 0, 0)
        .expect("midnight is valid");
    let next = tomorrow
        .and_local_timezone(*now.offset())
        .single()
        .unwrap_or_else(|| now);
    let until = (next - now)
        .to_std()
        .unwrap_or(std::time::Duration::from_secs(60));
    until.max(std::time::Duration::from_secs(60))
}

/// sin 种子伪随机（Cloudatlas fortune.js seededRandom 原样）。
pub fn seeded_random(seed: f64) -> f64 {
    let x = seed.sin() * 1e4;
    x - x.floor()
}

/// 用户身份的数值投影：uuid 十六进制前 16 位作 u64。
/// Cloudatlas 用 Koishi 数字 uid 进种子；本站主键是 uuid，取稳定数值投影等价。
pub fn user_seed_number(user_id: &str) -> u64 {
    let hex: String = user_id
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .take(16)
        .collect();
    u64::from_str_radix(&hex, 16).unwrap_or_else(|_| {
        // uuid 已由注册层保证形状，此处只是兜底：取字节和凑一个稳定值
        user_id.bytes().map(|b| b as u64).sum::<u64>() | 1
    })
}

/// 每日运势（Cloudatlas fortune.js getFortune 原样）：
/// seed = (uid × 当日北京零点毫秒) % 1000000001，luck = floor(seeded_random(seed) × max_range)。
/// 同一天同一用户恒定，无需存储也能复算；签到时仍落库留档。
pub fn daily_luck(user_id: &str, midnight_ms: i64) -> i64 {
    let seed = (user_seed_number(user_id) as f64 * midnight_ms as f64) % 1_000_000_001.0;
    (seeded_random(seed) * LUCK_MAX_RANGE).floor() as i64
}

/// Box-Muller 高斯奖励随机（Cloudatlas fortune.js random 原样）：
/// mean = luck/100、σ = 0.12，越界折返后夹取，缩放到 [min, max] 后四舍五入。
/// 运势越高结果越偏向区间上沿。
pub fn gauss_biased(min: i64, max: i64, luck: i64) -> i64 {
    let (low, high) = if max < min { (max, min) } else { (min, max) };
    let mean = luck as f64 / 100.0;
    let std = 0.12f64;
    let (a, b) = loop {
        let a = rand::random::<f64>();
        let b = rand::random::<f64>();
        if a != 0.0 && b != 0.0 {
            break (a, b);
        }
    };
    let mut value = (2.0 * std::f64::consts::PI * a).cos() * (-2.0 * b.ln()).sqrt();
    value = value * std + mean;
    if value > 1.0 {
        value = 2.0 - value;
    } else if value < 0.0 {
        value = -value;
    }
    value = value.clamp(0.0, 1.0);
    (value * (high - low) as f64 + low as f64).round() as i64
}

/// 连签奖金（Cloudatlas signin.js 原样）：streak ≥ 3 时
/// floor(基础金币下限 × streak^1.2 × 0.1)，基数取金币区间下限。
pub fn streak_bonus(streak: i64) -> i64 {
    if streak >= 3 {
        (SIGN_COIN_RANGE.0 as f64 * (streak as f64).powf(1.2) * 0.1).floor() as i64
    } else {
        0
    }
}

/// 等级表（settings.json 的 defaultLevelInfo：level / levelExp），
/// 查等级与算倍率共用。
pub struct LevelTable {
    entries: Vec<(i64, f64)>, // 升序 levelExp
}

impl LevelTable {
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        let items = value.get("defaultLevelInfo")?.as_array()?;
        let mut entries: Vec<(i64, f64)> = items
            .iter()
            .filter_map(|item| {
                let level = item.get("level")?.as_i64()?;
                let level_exp = item.get("levelExp")?.as_f64()?;
                Some((level, level_exp))
            })
            .collect();
        entries.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        if entries.is_empty() {
            return None;
        }
        Some(Self { entries })
    }

    /// 当前经验所处的等级（Cloudatlas signin.js getLevelInfo 语义）。
    pub fn level_of(&self, total_exp: f64) -> i64 {
        let mut level = self.entries[0].0;
        for &(entry_level, entry_exp) in &self.entries {
            if total_exp >= entry_exp {
                level = entry_level;
            } else {
                break;
            }
        }
        level
    }

    pub fn exp_multiplier(&self, level: i64) -> f64 {
        EXP_LEVEL_FACTOR.powi(level as i32)
    }

    pub fn coin_multiplier(&self, level: i64) -> f64 {
        COIN_LEVEL_FACTOR.powi(level as i32)
    }
}

/// 签到奖励结算（Cloudatlas signin.js 步骤 2/3 原样）：
/// 基础区间 × 等级倍率 → 高斯随机（受运势偏置）。
pub fn roll_rewards(level: i64, luck: i64) -> (i64, i64) {
    let exp_min = (SIGN_EXP_RANGE.0 as f64 * EXP_LEVEL_FACTOR.powi(level as i32)).round() as i64;
    let exp_max = (SIGN_EXP_RANGE.1 as f64 * EXP_LEVEL_FACTOR.powi(level as i32)).round() as i64;
    let coin_min = (SIGN_COIN_RANGE.0 as f64 * COIN_LEVEL_FACTOR.powi(level as i32)).round() as i64;
    let coin_max = (SIGN_COIN_RANGE.1 as f64 * COIN_LEVEL_FACTOR.powi(level as i32)).round() as i64;
    (
        gauss_biased(exp_min, exp_max, luck),
        gauss_biased(coin_min, coin_max, luck),
    )
}

/// 黄历事件抽取：随机一条，luck > 40 取好结局、否则坏结局
/// （Cloudatlas renderer.js 语义）。事件库为空时兜底"无事发生"。
pub fn draw_event(events: &[(String, String, String)], luck: i64) -> (String, String) {
    if events.is_empty() {
        return ("无事发生".to_string(), String::new());
    }
    let index = rand::random::<usize>() % events.len();
    let (name, good, bad) = &events[index];
    let desc = if luck > EVENT_GOOD_LUCK { good } else { bad };
    (name.clone(), desc.clone())
}

/// 市场一步日更新（Cloudatlas bank/market.ts dailyUpdate 原样）：
/// 带惯性的随机游走——趋势按转移概率翻转，利率 = 基础波动 ± 趋势偏置，
/// 夹在 0.5% ~ 20%。
pub struct MarketStep {
    pub trend: &'static str,
    pub base_rate: f64,
    pub volatility: f64,
}

pub fn market_daily_step(old_trend: &str, old_rate: f64) -> MarketStep {
    let roll: f64 = rand::random();
    let new_trend: &'static str = match old_trend {
        "bull" => {
            if roll < 0.05 {
                "bear"
            } else if roll < 0.15 {
                "flat"
            } else {
                "bull"
            }
        }
        "bear" => {
            if roll < 0.05 {
                "bull"
            } else if roll < 0.15 {
                "flat"
            } else {
                "bear"
            }
        }
        _ => {
            if roll < 0.15 {
                "bull"
            } else if roll < 0.30 {
                "bear"
            } else {
                "flat"
            }
        }
    };
    let mut delta = (rand::random::<f64>() - 0.5) * 0.005;
    let volatility = match new_trend {
        "bull" => {
            delta += rand::random::<f64>() * 0.008;
            0.03 + rand::random::<f64>() * 0.03
        }
        "bear" => {
            delta -= rand::random::<f64>() * 0.008;
            0.08 + rand::random::<f64>() * 0.05
        }
        _ => 0.04 + rand::random::<f64>() * 0.04,
    };
    let new_rate = (old_rate + delta).clamp(0.005, 0.20);
    MarketStep {
        trend: new_trend,
        base_rate: new_rate,
        volatility,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_luck_is_stable_within_day_and_bounded() {
        let a = daily_luck("6f1e2c3a-4b5d-4e6f-8a9b-0c1d2e3f4a5b", 1_700_000_000_000);
        let b = daily_luck("6f1e2c3a-4b5d-4e6f-8a9b-0c1d2e3f4a5b", 1_700_000_000_000);
        let c = daily_luck("6f1e2c3a-4b5d-4e6f-8a9b-0c1d2e3f4a5b", 1_700_086_400_000);
        assert_eq!(a, b);
        assert!((0..100).contains(&a));
        assert_ne!(a, c); // 换一天几乎必然换值；sin 种子碰撞概率可忽略
    }

    #[test]
    fn gauss_biased_stays_in_range_and_honors_luck_direction() {
        for luck in [0, 50, 100] {
            for _ in 0..500 {
                let value = gauss_biased(100, 500, luck);
                assert!((100..=500).contains(&value), "luck={luck} value={value}");
            }
        }
        let low_mean: f64 = (0..500)
            .map(|_| gauss_biased(0, 1000, 5) as f64)
            .sum::<f64>()
            / 500.0;
        let high_mean: f64 = (0..500)
            .map(|_| gauss_biased(0, 1000, 95) as f64)
            .sum::<f64>()
            / 500.0;
        assert!(low_mean < 350.0, "低运势均值应偏下沿: {low_mean}");
        assert!(high_mean > 650.0, "高运势均值应偏上沿: {high_mean}");
    }

    #[test]
    fn streak_bonus_matches_original_formula() {
        assert_eq!(streak_bonus(1), 0);
        assert_eq!(streak_bonus(2), 0);
        assert_eq!(
            streak_bonus(3),
            (100.0 * 3.0f64.powf(1.2) * 0.1).floor() as i64
        );
        assert_eq!(
            streak_bonus(10),
            (100.0 * 10.0f64.powf(1.2) * 0.1).floor() as i64
        );
    }

    #[test]
    fn level_table_and_multipliers() {
        let table = LevelTable::from_json(&serde_json::json!({
            "defaultLevelInfo": [
                { "level": 0, "levelExp": 0, "levelName": "a" },
                { "level": 1, "levelExp": 200, "levelName": "b" },
                { "level": 2, "levelExp": 500, "levelName": "c" }
            ]
        }))
        .expect("table");
        assert_eq!(table.level_of(0.0), 0);
        assert_eq!(table.level_of(199.9), 0);
        assert_eq!(table.level_of(200.0), 1);
        assert_eq!(table.level_of(9_999.0), 2);
        assert!((table.exp_multiplier(2) - 1.15f64.powi(2)).abs() < 1e-9);
    }

    #[test]
    fn beijing_day_helpers() {
        let day = beijing_today();
        assert_eq!(day.len(), 10);
        let midnight = beijing_midnight_ms(&day).expect("midnight");
        let yesterday = previous_day(&day).expect("previous");
        assert!(midnight > 0);
        assert_ne!(day, yesterday);
    }

    #[test]
    fn event_draw_respects_luck_boundary() {
        let events = vec![("测试".to_string(), "好".to_string(), "坏".to_string())];
        let (name, desc) = draw_event(&events, 41);
        assert_eq!(name, "测试");
        assert_eq!(desc, "好");
        let (_, bad_desc) = draw_event(&events, 40);
        assert_eq!(bad_desc, "坏");
    }

    #[test]
    fn market_step_keeps_rate_in_bounds() {
        let step = market_daily_step("flat", 0.03);
        assert!((0.005..=0.20).contains(&step.base_rate));
        assert!(matches!(step.trend, "bull" | "bear" | "flat"));
    }
}
