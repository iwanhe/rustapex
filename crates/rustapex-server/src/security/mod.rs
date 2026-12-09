//! Request-level security (epic E07): client context, CSRF, rate limiting and the
//! security audit trail.
//!
//! Middleware order (outermost first, inside the request-id and trace layers):
//!
//! ```text
//! context  → resolves client IP (trusted proxies), user agent, request id
//! rate     → per-client-IP token bucket, 429 + Retry-After (E07-008)
//! audit    → records 401/403 answers as `access_denied` (E07-011)
//! csrf     → Origin check + session-bound token for state-changing requests (E07-007)
//! ```

pub mod audit;
pub mod client;
pub mod csrf;
pub mod throttle;

use std::time::Duration;

pub use client::{RequestContext, TrustedProxies};
pub use throttle::{LoginThrottle, LoginThrottleConfig, RateLimitConfig, RateLimiter};

/// Security settings with production defaults.
#[derive(Debug, Clone, Default)]
pub struct SecurityConfig {
    /// Proxies whose `X-Forwarded-For` is believed (e.g. the web app). Empty = trust none.
    pub trusted_proxies: TrustedProxies,
    /// Extra origins allowed to send state-changing requests (same-host is always allowed).
    pub allowed_origins: Vec<String>,
    /// Global per-client request rate limit.
    pub rate_limit: RateLimitConfig,
    /// Sign-in throttling.
    pub login_throttle: LoginThrottleConfig,
}

/// Seconds for a `Retry-After` header (at least 1).
#[must_use]
pub fn retry_after_secs(wait: Duration) -> u64 {
    (wait.as_secs() + u64::from(wait.subsec_nanos() > 0)).max(1)
}
