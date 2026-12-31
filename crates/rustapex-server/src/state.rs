use std::sync::Arc;

use rustapex_auth::{
    ApiTokenStore, AttributeStore, RoleStore, SessionConfig, SessionStore, UserStore,
};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_jobs::JobQueue;
use rustapex_outbound::{OutboundClient, OutboundPolicy};
use rustapex_plugins::PluginStore;
use rustapex_webhooks::WebhookStore;
use rustapex_workflow::WorkflowEngine;
use sqlx::PgPool;

use crate::datasources::{DatasourceRegistry, EnvSecrets, SecretResolver};
use crate::environment::EnvironmentConfig;
use crate::metadata_cache::{self, MetadataCache};
use crate::security::{LoginThrottle, RateLimiter, SecurityConfig};
use crate::workflows::RegistrySubjects;

/// Shared, cheaply clonable application state.
#[derive(Debug, Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    db: PostgresAdapter,
    datasources: Arc<DatasourceRegistry>,
    metadata: Arc<MetadataCache>,
    users: UserStore,
    roles: RoleStore,
    attributes: AttributeStore,
    tokens: ApiTokenStore,
    sessions: SessionStore,
    security: SecurityConfig,
    login_throttle: LoginThrottle,
    rate_limiter: RateLimiter,
    workflows: WorkflowEngine,
    jobs: JobQueue,
    webhooks: WebhookStore,
    outbound: OutboundClient,
    plugins: PluginStore,
    plugin_client: OutboundClient,
    environment: EnvironmentConfig,
    metrics: crate::telemetry::metrics::Metrics,
    files: crate::files::FileStore,
    ai: Option<crate::ai::Ai>,
}

/// Builds an [`AppState`]; every setting has a production default.
#[derive(Debug)]
pub struct AppStateBuilder {
    pool: PgPool,
    secrets: Arc<dyn SecretResolver>,
    session_config: SessionConfig,
    security: SecurityConfig,
    metadata_cache_ttl: std::time::Duration,
    outbound: OutboundPolicy,
    environment: EnvironmentConfig,
    files: Option<crate::files::FileStore>,
    ai: Option<Arc<dyn rustapex_ai::Provider>>,
}

impl AppStateBuilder {
    /// The AI provider of draft generation (E13-001); without one AI is off.
    #[must_use]
    pub fn ai(mut self, provider: Arc<dyn rustapex_ai::Provider>) -> Self {
        self.ai = Some(provider);
        self
    }

    /// Where uploaded files go and how uploads are checked (E06-015; default: a temporary
    /// directory, no scanner, a per-process link secret).
    #[must_use]
    pub fn files(mut self, files: crate::files::FileStore) -> Self {
        self.files = Some(files);
        self
    }

    /// Where outbound requests (webhooks) may go (E11-003; default: public HTTPS hosts).
    #[must_use]
    pub fn outbound(mut self, policy: OutboundPolicy) -> Self {
        self.outbound = policy;
        self
    }

    /// The environment this server serves and whether deployments need approval (E10-007).
    #[must_use]
    pub fn environment(mut self, environment: EnvironmentConfig) -> Self {
        self.environment = environment;
        self
    }

    /// How long a cached published definition is trusted without checking the database
    /// (E04-010; default 5 s, `Duration::ZERO` disables the cache).
    #[must_use]
    pub fn metadata_cache_ttl(mut self, ttl: std::time::Duration) -> Self {
        self.metadata_cache_ttl = ttl;
        self
    }

    /// Trusted proxies, allowed origins, rate limits and sign-in throttling.
    #[must_use]
    pub fn security(mut self, config: SecurityConfig) -> Self {
        self.security = config;
        self
    }

    /// Where application datasource secrets come from (default: environment variables).
    #[must_use]
    pub fn secrets(mut self, secrets: Arc<dyn SecretResolver>) -> Self {
        self.secrets = secrets;
        self
    }

    #[must_use]
    pub fn session_config(mut self, config: SessionConfig) -> Self {
        self.session_config = config;
        self
    }

    #[must_use]
    pub fn build(self) -> AppState {
        let datasources = Arc::new(DatasourceRegistry::new(self.secrets));
        AppState {
            inner: Arc::new(Inner {
                db: PostgresAdapter::new(self.pool.clone()),
                jobs: JobQueue::new(self.pool.clone()),
                webhooks: WebhookStore::new(self.pool.clone(), self.outbound.clone()),
                plugins: PluginStore::new(
                    self.pool.clone(),
                    self.outbound.clone(),
                    server_version(),
                ),
                plugin_client: OutboundClient::new(
                    self.outbound.clone(),
                    concat!("RustAPEX-Plugins/", env!("CARGO_PKG_VERSION")),
                ),
                outbound: OutboundClient::new(
                    self.outbound,
                    concat!("RustAPEX-Webhooks/", env!("CARGO_PKG_VERSION")),
                ),
                workflows: WorkflowEngine::new(
                    self.pool.clone(),
                    Arc::new(RegistrySubjects(Arc::clone(&datasources))),
                ),
                datasources,
                metadata: Arc::new(MetadataCache::new(self.metadata_cache_ttl)),
                users: UserStore::new(self.pool.clone()),
                roles: RoleStore::new(self.pool.clone()),
                attributes: AttributeStore::new(self.pool.clone()),
                tokens: ApiTokenStore::new(self.pool.clone()),
                sessions: SessionStore::new(self.pool, self.session_config),
                login_throttle: LoginThrottle::new(self.security.login_throttle),
                rate_limiter: RateLimiter::new(self.security.rate_limit),
                security: self.security,
                environment: self.environment,
                metrics: crate::telemetry::metrics::Metrics::default(),
                files: self
                    .files
                    .unwrap_or_else(crate::files::FileStore::temporary),
                ai: self.ai.map(crate::ai::Ai::new),
            }),
        }
    }
}

/// This server's version, which plugin manifests are checked against (E12-001).
#[must_use]
pub fn server_version() -> semver::Version {
    semver::Version::parse(env!("CARGO_PKG_VERSION"))
        .unwrap_or_else(|_| semver::Version::new(0, 0, 0))
}

impl AppState {
    #[must_use]
    pub fn builder(pool: PgPool) -> AppStateBuilder {
        AppStateBuilder {
            pool,
            secrets: Arc::new(EnvSecrets),
            session_config: SessionConfig::default(),
            security: SecurityConfig::default(),
            metadata_cache_ttl: metadata_cache::DEFAULT_TTL,
            outbound: OutboundPolicy::default(),
            environment: EnvironmentConfig::default(),
            files: None,
            ai: None,
        }
    }

    /// State whose application datasource secrets come from environment variables.
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self::builder(pool).build()
    }

    /// State with a custom secret resolver (tests, embedding, external secret stores).
    #[must_use]
    pub fn with_secrets(pool: PgPool, secrets: Arc<dyn SecretResolver>) -> Self {
        Self::builder(pool).secrets(secrets).build()
    }

    /// The AI provider and its concurrency limit, when AI is on (E13-001).
    pub(crate) fn ai(&self) -> Option<&crate::ai::Ai> {
        self.inner.ai.as_ref()
    }

    /// File storage of file items (E06-015).
    #[must_use]
    pub fn files(&self) -> &crate::files::FileStore {
        &self.inner.files
    }

    pub(crate) fn datasources(&self) -> &DatasourceRegistry {
        &self.inner.datasources
    }

    /// The runtime metadata cache (E04-010).
    #[must_use]
    pub fn metadata_cache(&self) -> &MetadataCache {
        &self.inner.metadata
    }

    /// Starts listening for metadata changes made by other replicas (`pg_notify`), so their
    /// publishes reach this replica's cache at once. [`crate::serve`] does this; embedders
    /// that run several replicas should too. The task ends when the pool closes.
    pub fn spawn_metadata_listener(&self) -> tokio::task::JoinHandle<()> {
        metadata_cache::spawn_listener(self.pool().clone(), self.inner.metadata.clone())
    }

    /// The background job queue (E11-004).
    #[must_use]
    pub fn jobs(&self) -> &JobQueue {
        &self.inner.jobs
    }

    /// The workflow engine (E09-002); the inbox and actions (E09-003, E09-004) call it.
    #[must_use]
    pub fn workflows(&self) -> &WorkflowEngine {
        &self.inner.workflows
    }

    /// Webhook registrations and deliveries (E11-003).
    #[must_use]
    pub fn webhooks(&self) -> &WebhookStore {
        &self.inner.webhooks
    }

    /// The guarded client for outbound requests (E11-003).
    #[must_use]
    pub fn outbound(&self) -> &OutboundClient {
        &self.inner.outbound
    }

    /// Installed action plugins and their invocations (E12-001).
    #[must_use]
    pub fn plugins(&self) -> &PluginStore {
        &self.inner.plugins
    }

    /// The guarded client that calls plugin endpoints (E12-001), with its own user agent.
    #[must_use]
    pub fn plugin_client(&self) -> &OutboundClient {
        &self.inner.plugin_client
    }

    /// Request and pool metrics of this server (E02-007).
    #[must_use]
    pub fn metrics(&self) -> &crate::telemetry::metrics::Metrics {
        &self.inner.metrics
    }

    /// The environment this server serves (E10-007).
    #[must_use]
    pub fn environment_config(&self) -> &EnvironmentConfig {
        &self.inner.environment
    }

    pub(crate) fn pool(&self) -> &PgPool {
        self.inner.db.pool()
    }

    pub(crate) fn db(&self) -> &PostgresAdapter {
        &self.inner.db
    }

    pub(crate) fn roles(&self) -> &RoleStore {
        &self.inner.roles
    }

    pub(crate) fn attributes(&self) -> &AttributeStore {
        &self.inner.attributes
    }

    pub(crate) fn tokens(&self) -> &ApiTokenStore {
        &self.inner.tokens
    }

    pub(crate) fn sessions(&self) -> &SessionStore {
        &self.inner.sessions
    }

    pub(crate) fn users(&self) -> &UserStore {
        &self.inner.users
    }

    pub(crate) fn security(&self) -> &SecurityConfig {
        &self.inner.security
    }

    pub(crate) fn login_throttle(&self) -> &LoginThrottle {
        &self.inner.login_throttle
    }

    pub(crate) fn rate_limiter(&self) -> &RateLimiter {
        &self.inner.rate_limiter
    }
}
