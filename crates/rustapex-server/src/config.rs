use std::fmt;
use std::net::SocketAddr;

/// Runtime configuration for [`crate::serve`].
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    /// Platform database URL. Never logged.
    pub database_url: String,
    /// Apply pending migrations at startup.
    pub migrate: bool,
    /// Bearer token for the platform API. `None` disables the platform API.
    pub admin_token: Option<AdminToken>,
    pub log_format: LogFormat,
    /// Initial user created on first start when no users exist yet (one-time).
    pub bootstrap_admin: Option<BootstrapAdmin>,
    /// Trusted proxies, allowed origins, rate limits, sign-in throttling.
    pub security: crate::security::SecurityConfig,
}

/// Credentials for the one-time initial user. The password is redacted in `Debug`.
#[derive(Debug, Clone)]
pub struct BootstrapAdmin {
    pub username: String,
    pub password: rustapex_auth::Password,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogFormat {
    #[default]
    Pretty,
    Json,
}

/// Interim admin credential for the platform API (ADR-0009). Redacted in `Debug`.
#[derive(Clone)]
pub struct AdminToken(String);

/// Minimum token length; short tokens are rejected at startup.
pub const MIN_ADMIN_TOKEN_LEN: usize = 32;

impl AdminToken {
    /// Wraps a token, rejecting values that are too short to be safe.
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        if value.len() < MIN_ADMIN_TOKEN_LEN {
            return Err(format!(
                "admin token must be at least {MIN_ADMIN_TOKEN_LEN} characters (generate one with `openssl rand -hex 32`)"
            ));
        }
        Ok(Self(value))
    }

    pub(crate) fn expose(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl fmt::Debug for AdminToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AdminToken(***)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_tokens_and_redacts_debug() {
        assert!(AdminToken::new("short").is_err());
        let token = AdminToken::new("x".repeat(40)).unwrap();
        assert_eq!(format!("{token:?}"), "AdminToken(***)");
    }
}
