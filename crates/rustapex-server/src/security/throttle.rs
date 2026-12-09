//! Rate limiting and brute-force protection (E07-008).
//!
//! Both limiters keep their state **in the memory of one server instance**. With several
//! replicas each enforces its own limits, so an attacker spread across replicas gets up to
//! `replicas ×` the budget. Account-level protection that must hold across replicas belongs
//! in a shared store (see SECURITY.md); the per-instance limits here bound the damage and
//! keep Argon2 work under control.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Entries are dropped after this long without activity.
const IDLE_EXPIRY: Duration = Duration::from_secs(60 * 60);
/// Above this many tracked keys, stale entries are pruned.
const PRUNE_ABOVE: usize = 10_000;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sign-in throttling settings.
#[derive(Debug, Clone, Copy)]
pub struct LoginThrottleConfig {
    /// Failed sign-ins for one username before it is throttled.
    pub user_threshold: u32,
    /// Failed sign-ins from one client IP before it is throttled.
    pub ip_threshold: u32,
    /// First lock-out; doubles with every further failure.
    pub base_delay: Duration,
    /// Longest lock-out.
    pub max_delay: Duration,
}

impl Default for LoginThrottleConfig {
    fn default() -> Self {
        Self {
            user_threshold: 5,
            ip_threshold: 20,
            base_delay: Duration::from_secs(30),
            max_delay: Duration::from_secs(15 * 60),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Failures {
    count: u32,
    blocked_until: Option<Instant>,
    last: Instant,
}

/// Per-username and per-IP failed sign-in counter with exponential back-off.
///
/// Unknown usernames are counted exactly like real ones, so throttling reveals nothing
/// about which accounts exist.
#[derive(Debug)]
pub struct LoginThrottle {
    config: LoginThrottleConfig,
    entries: Mutex<HashMap<String, Failures>>,
}

impl LoginThrottle {
    #[must_use]
    pub fn new(config: LoginThrottleConfig) -> Self {
        Self {
            config,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn user_key(username: &str) -> String {
        format!("u:{}", username.trim().to_lowercase())
    }

    fn ip_key(ip: &str) -> String {
        format!("i:{ip}")
    }

    /// How long the caller must wait before trying again, if throttled.
    #[must_use]
    pub fn check(&self, ip: &str, username: &str) -> Option<Duration> {
        let now = Instant::now();
        let entries = lock(&self.entries);
        [Self::ip_key(ip), Self::user_key(username)]
            .iter()
            .filter_map(|k| entries.get(k))
            .filter_map(|f| f.blocked_until)
            .filter(|until| *until > now)
            .map(|until| until - now)
            .max()
    }

    /// Records a failed sign-in for both the client IP and the username.
    pub fn failure(&self, ip: &str, username: &str) {
        let now = Instant::now();
        let mut entries = lock(&self.entries);
        if entries.len() > PRUNE_ABOVE {
            entries.retain(|_, f| now.duration_since(f.last) < IDLE_EXPIRY);
        }
        for (key, threshold) in [
            (Self::ip_key(ip), self.config.ip_threshold),
            (Self::user_key(username), self.config.user_threshold),
        ] {
            let entry = entries.entry(key).or_insert(Failures {
                count: 0,
                blocked_until: None,
                last: now,
            });
            if now.duration_since(entry.last) >= IDLE_EXPIRY {
                entry.count = 0;
            }
            entry.count = entry.count.saturating_add(1);
            entry.last = now;
            if entry.count >= threshold {
                let doublings = (entry.count - threshold).min(16);
                let delay = self
                    .config
                    .base_delay
                    .saturating_mul(1 << doublings)
                    .min(self.config.max_delay);
                entry.blocked_until = Some(now + delay);
            }
        }
    }

    /// A successful sign-in clears the username's counter (the IP counter keeps decaying).
    pub fn success(&self, username: &str) {
        lock(&self.entries).remove(&Self::user_key(username));
    }
}

/// Global request rate limit per client IP.
#[derive(Debug, Clone, Copy)]
pub struct RateLimitConfig {
    /// Sustained requests per second per client; `0` disables the limit.
    pub per_second: u32,
    /// Short bursts above the sustained rate.
    pub burst: u32,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            per_second: 50,
            burst: 100,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    last: Instant,
}

/// Token bucket per client key.
#[derive(Debug)]
pub struct RateLimiter {
    config: RateLimitConfig,
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    #[must_use]
    pub fn new(config: RateLimitConfig) -> Self {
        Self {
            config,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.config.per_second > 0
    }

    /// Takes one token. `Err(wait)` when the client must slow down.
    pub fn acquire(&self, key: &str) -> Result<(), Duration> {
        if !self.enabled() {
            return Ok(());
        }
        let rate = f64::from(self.config.per_second);
        let capacity = f64::from(self.config.burst.max(self.config.per_second));
        let now = Instant::now();
        let mut buckets = lock(&self.buckets);
        if buckets.len() > PRUNE_ABOVE {
            // A bucket idle long enough to be full again carries no information.
            let refill = Duration::from_secs_f64(capacity / rate);
            buckets.retain(|_, b| now.duration_since(b.last) < refill);
        }
        let bucket = buckets.entry(key.to_owned()).or_insert(Bucket {
            tokens: capacity,
            last: now,
        });
        let elapsed = now.duration_since(bucket.last).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * rate).min(capacity);
        bucket.last = now;
        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            Err(Duration::from_secs_f64((1.0 - bucket.tokens) / rate))
        }
    }
}

/// Middleware: global per-client rate limit. Probes (`/health`, `/ready`) are exempt.
pub async fn rate_limit(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let path = request.uri().path();
    if path != "/health" && path != "/ready" {
        let key = request
            .extensions()
            .get::<super::RequestContext>()
            .map_or_else(|| "unknown".to_owned(), super::RequestContext::client_key);
        if let Err(wait) = state.rate_limiter().acquire(&key) {
            tracing::debug!(client = %key, "request rate limit exceeded");
            return crate::error::ApiError::TooManyRequests {
                retry_after: super::retry_after_secs(wait),
            }
            .into_response();
        }
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn throttle() -> LoginThrottle {
        LoginThrottle::new(LoginThrottleConfig {
            user_threshold: 3,
            ip_threshold: 5,
            base_delay: Duration::from_secs(10),
            max_delay: Duration::from_secs(25),
        })
    }

    #[test]
    fn username_is_throttled_after_threshold_with_backoff() {
        let t = throttle();
        for _ in 0..2 {
            t.failure("1.1.1.1", "Agus");
            assert!(t.check("1.1.1.1", "agus").is_none());
        }
        t.failure("1.1.1.1", "agus");
        let first = t.check("2.2.2.2", " AGUS ").unwrap();
        assert!(first > Duration::from_secs(9) && first <= Duration::from_secs(10));
        t.failure("1.1.1.1", "agus");
        assert!(t.check("2.2.2.2", "agus").unwrap() > Duration::from_secs(19));
        t.failure("1.1.1.1", "agus");
        // Capped at max_delay.
        assert!(t.check("2.2.2.2", "agus").unwrap() <= Duration::from_secs(25));
        // Other accounts from another IP are unaffected.
        assert!(t.check("2.2.2.2", "budi").is_none());
        t.success("agus");
        assert!(t.check("2.2.2.2", "agus").is_none());
    }

    #[test]
    fn ip_is_throttled_across_usernames() {
        let t = throttle();
        for i in 0..5 {
            t.failure("3.3.3.3", &format!("user{i}"));
        }
        assert!(t.check("3.3.3.3", "someone-new").is_some());
        assert!(t.check("4.4.4.4", "someone-new").is_none());
    }

    #[test]
    fn token_bucket_limits_bursts() {
        let r = RateLimiter::new(RateLimitConfig {
            per_second: 1,
            burst: 3,
        });
        for _ in 0..3 {
            assert!(r.acquire("a").is_ok());
        }
        let wait = r.acquire("a").unwrap_err();
        assert!(wait <= Duration::from_secs(1));
        assert!(r.acquire("b").is_ok());
        let off = RateLimiter::new(RateLimitConfig {
            per_second: 0,
            burst: 0,
        });
        assert!((0..1000).all(|_| off.acquire("a").is_ok()));
    }
}
