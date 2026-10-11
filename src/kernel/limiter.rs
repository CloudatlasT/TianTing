use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const GLOBAL_LIMIT: usize = 120;
const MAX_TRACKED_CLIENTS: usize = 4096;

pub struct RateLimitError {
    pub retry_after: u64,
}

struct Inner {
    clients: HashMap<String, VecDeque<Instant>>,
    order: VecDeque<String>,
    global: VecDeque<Instant>,
}

// AuthRateLimiter 的逐行移植：每 IP 滑动窗口 + 全站窗口，Key 空间上限 4096。
pub struct AuthRateLimiter {
    limit: usize,
    window: f64,
    inner: Mutex<Inner>,
}

impl AuthRateLimiter {
    pub fn new(limit: usize, window: f64) -> Self {
        Self {
            limit,
            window,
            inner: Mutex::new(Inner {
                clients: HashMap::new(),
                order: VecDeque::new(),
                global: VecDeque::new(),
            }),
        }
    }

    pub fn check(&self, key: &str) -> Result<(), RateLimitError> {
        let now = Instant::now();
        let window = Duration::from_secs_f64(self.window);
        let mut inner = self.inner.lock().expect("rate limiter lock");
        while inner
            .global
            .front()
            .is_some_and(|earliest| *earliest <= now.checked_sub(window).unwrap_or(now))
        {
            inner.global.pop_front();
        }
        let mut global_retry: f64 = 0.0;
        if inner.global.len() >= GLOBAL_LIMIT {
            if let Some(earliest) = inner.global.front() {
                global_retry = (earliest.checked_add(window).unwrap_or(now) - now)
                    .as_secs_f64()
                    .ceil();
            }
        }
        // move_to_end 的等价物：先移除旧位置再压到队尾。
        if let Some(position) = inner.order.iter().position(|existing| existing == key) {
            inner.order.remove(position);
        }
        inner.order.push_back(key.to_string());
        while inner.order.len() > MAX_TRACKED_CLIENTS {
            if let Some(oldest) = inner.order.pop_front() {
                inner.clients.remove(&oldest);
            }
        }
        let attempts = inner.clients.entry(key.to_string()).or_default();
        while attempts
            .front()
            .is_some_and(|earliest| *earliest <= now.checked_sub(window).unwrap_or(now))
        {
            attempts.pop_front();
        }
        let mut retry: f64 = 0.0;
        if attempts.len() >= self.limit {
            if let Some(earliest) = attempts.front() {
                retry = (earliest.checked_add(window).unwrap_or(now) - now)
                    .as_secs_f64()
                    .ceil();
            }
        }
        if global_retry > retry {
            retry = global_retry;
        }
        if retry > 0.0 {
            return Err(RateLimitError {
                retry_after: retry.max(1.0) as u64,
            });
        }
        attempts.push_back(now);
        inner.global.push_back(now);
        Ok(())
    }
}
