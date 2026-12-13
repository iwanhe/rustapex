use std::net::SocketAddr;

/// Runtime configuration for [`crate::serve`].
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    /// Platform database URL. Never logged.
    pub database_url: String,
    /// Apply pending migrations at startup.
    pub migrate: bool,
    pub log_format: LogFormat,
    /// Initial user created on first start when no users exist yet (one-time).
    pub bootstrap_admin: Option<BootstrapAdmin>,
    /// Bootstrap username (`RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME`). At every start this user is
    /// made ADMIN when no active administrator exists, so an upgrade from before RBAC or a lost
    /// administrator needs no database access. Needs no password.
    pub bootstrap_username: Option<String>,
    /// Personal API token registered for the bootstrap user (automation such as the compose
    /// seed). Registered once; revoking it keeps it revoked.
    pub bootstrap_api_token: Option<rustapex_auth::ApiToken>,
    /// Trusted proxies, allowed origins, rate limits, sign-in throttling.
    pub security: crate::security::SecurityConfig,
    /// How long a replica trusts a cached published definition without checking (E04-010):
    /// the bound on serving a superseded revision when a change notification is lost.
    /// Zero disables the cache.
    pub metadata_cache_ttl: std::time::Duration,
    /// How often this replica looks for overdue workflow tasks to escalate (E09-009). Zero
    /// disables the sweep on this replica; replicas can all sweep, each task is handled once.
    pub workflow_sweep_interval: std::time::Duration,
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
