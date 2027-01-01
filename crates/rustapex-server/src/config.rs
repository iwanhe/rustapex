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
    /// How often the escalation of overdue workflow tasks is scheduled as a job (E09-009,
    /// E11-004). Zero schedules none from this replica; every replica may schedule, each slot
    /// becomes one job.
    pub workflow_sweep_interval: std::time::Duration,
    /// Background job workers on this replica (E11-004). Zero runs no jobs and schedules none
    /// here (a web-only replica).
    pub job_workers: usize,
    /// How long succeeded jobs and their trail are kept before the daily prune deletes them.
    /// Dead jobs are kept.
    pub jobs_retention: std::time::Duration,
    /// How long finished webhook deliveries are kept before the daily clean-up deletes them
    /// (E11-008, ADR-0050).
    pub webhook_retention: std::time::Duration,
    /// Requests per minute a webhook receives when it sets no limit of its own (1–600).
    pub webhook_rate_limit_per_minute: i32,
    /// SMTP settings for email notifications (E11-005); `None` sends no email.
    pub mail: Option<rustapex_mail::MailConfig>,
    /// The web app's public address (`https://apps.example.com`), for links in emails.
    pub public_url: Option<String>,
    /// Where outbound requests such as webhooks may go (E11-003): allowlist, private hosts,
    /// timeout.
    pub outbound: rustapex_outbound::OutboundPolicy,
    /// The environment this server serves and whether deployments need approval (E10-007).
    pub environment: crate::environment::EnvironmentConfig,
    /// Where `GET /metrics` is served (E02-007): an internal address such as `0.0.0.0:9464`,
    /// never the public listener. `None` serves no metrics.
    pub metrics_bind: Option<SocketAddr>,
    /// File storage of file items (E06-015): backend, virus scanner, upload limit and the
    /// download link secret. `None`: a temporary directory (development only).
    pub files: Option<crate::files::FileStore>,
    /// The AI provider of draft generation (E13-001, ADR-0042). `None`: AI is off.
    pub ai: Option<std::sync::Arc<dyn rustapex_ai::Provider>>,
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
