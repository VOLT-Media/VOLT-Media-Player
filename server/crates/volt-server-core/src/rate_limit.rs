//! In-memory fixed-window counters for endpoints that anyone on the network can
//! reach, so a single caller cannot flood the database through them.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::sign_in_guard::{GrowingWait, SignInGuard};

/// The server's limits for unauthenticated or cheap-to-repeat requests.
#[derive(Debug)]
pub struct AbuseLimits {
    /// Wrong passwords at sign-in, per account and place.
    pub sign_in: SignInGuard,
    /// Wrong passwords typed by somebody already signed in, per account.
    pub password_confirmations: GrowingWait,
    /// Failed sign-ins written to the event and audit logs per minute.
    pub recorded_sign_in_failures: RateLimiter,
    /// Trips to the single sign-on provider per device per minute.
    pub single_sign_on_starts: RateLimiter,
    /// New client pairing requests per network address per minute.
    pub pairing_requests: RateLimiter,
    /// When each playback session last wrote a progress event.
    pub progress_events: Coalescer,
}

/// Lets a repeating report through when what it says changed, or once per interval.
#[derive(Debug)]
pub struct Coalescer {
    interval: Duration,
    last: Mutex<HashMap<String, (Instant, String)>>,
}

impl Coalescer {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: Mutex::new(HashMap::new()),
        }
    }

    /// True when `signature` differs from the last one recorded for `key`, or the
    /// interval has passed; the report is then remembered as the latest.
    pub fn should_record(&self, key: &str, signature: &str) -> bool {
        let now = Instant::now();
        let mut last = self.last.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((at, previous)) = last.get(key)
            && previous == signature
            && now.duration_since(*at) < self.interval
        {
            return false;
        }
        if last.len() >= MAX_TRACKED_KEYS {
            last.retain(|_, (at, _)| now.duration_since(*at) < self.interval);
        }
        last.insert(key.to_string(), (now, signature.to_string()));
        true
    }
}

impl Default for AbuseLimits {
    fn default() -> Self {
        Self {
            sign_in: SignInGuard::default(),
            password_confirmations: GrowingWait::default(),
            recorded_sign_in_failures: RateLimiter::new(120, Duration::from_secs(60)),
            single_sign_on_starts: RateLimiter::new(20, Duration::from_secs(60)),
            pairing_requests: RateLimiter::new(20, Duration::from_secs(60)),
            progress_events: Coalescer::new(Duration::from_secs(10)),
        }
    }
}

/// Allows `limit` hits per key in each `window`.
#[derive(Debug)]
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    entries: Mutex<HashMap<String, (Instant, u32)>>,
}

const MAX_TRACKED_KEYS: usize = 10_000;

impl RateLimiter {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one hit for `key`; false once the key is over its limit.
    pub fn allow(&self, key: &str) -> bool {
        let now = Instant::now();
        let mut entries = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if entries.len() >= MAX_TRACKED_KEYS {
            entries.retain(|_, (started, _)| now.duration_since(*started) < self.window);
            if entries.len() >= MAX_TRACKED_KEYS && !entries.contains_key(key) {
                // Too many distinct callers in one window: refuse new ones rather
                // than grow without bound.
                return false;
            }
        }
        Self::bump(&mut entries, key, now, self.window, self.limit)
    }

    /// Takes back one hit counted for `key`.
    pub fn give_back(&self, key: &str) {
        let mut entries = self.entries.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((_, count)) = entries.get_mut(key) {
            *count = count.saturating_sub(1);
        }
    }

    /// Forgets the hits counted for `key`.
    pub fn clear(&self, key: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }

    fn bump(
        entries: &mut HashMap<String, (Instant, u32)>,
        key: &str,
        now: Instant,
        window: Duration,
        limit: u32,
    ) -> bool {
        let entry = entries.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_each_key_separately() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        assert!(limiter.allow("a"));
        assert!(limiter.allow("a"));
        assert!(!limiter.allow("a"));
        assert!(limiter.allow("b"));
    }

    #[test]
    fn resets_after_the_window() {
        let limiter = RateLimiter::new(1, Duration::from_millis(1));
        assert!(limiter.allow("a"));
        std::thread::sleep(Duration::from_millis(5));
        assert!(limiter.allow("a"));
    }
}
