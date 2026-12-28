use std::sync::Arc;

/// Most overdue tasks one sweep handles; the next sweep continues.
const SWEEP_BATCH: usize = 500;

use rustapex_auth::{ApiTokenStore, RoleStore, SessionConfig, SessionStore, UserStore};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_workflow::WorkflowEngine;
use sqlx::PgPool;

use crate::datasources::{DatasourceRegistry, EnvSecrets, SecretResolver};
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
    tokens: ApiTokenStore,
    sessions: SessionStore,
    security: SecurityConfig,
    login_throttle: LoginThrottle,
    rate_limiter: RateLimiter,
    workflows: WorkflowEngine,
}

/// Builds an [`AppState`]; every setting has a production default.
#[derive(Debug)]
pub struct AppStateBuilder {
    pool: PgPool,
    secrets: Arc<dyn SecretResolver>,
    session_config: SessionConfig,
    security: SecurityConfig,
    metadata_cache_ttl: std::time::Duration,
}

impl AppStateBuilder {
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
                workflows: WorkflowEngine::new(
                    self.pool.clone(),
                    Arc::new(RegistrySubjects(Arc::clone(&datasources))),
                ),
                datasources,
                metadata: Arc::new(MetadataCache::new(self.metadata_cache_ttl)),
                users: UserStore::new(self.pool.clone()),
                roles: RoleStore::new(self.pool.clone()),
                tokens: ApiTokenStore::new(self.pool.clone()),
                sessions: SessionStore::new(self.pool, self.session_config),
                login_throttle: LoginThrottle::new(self.security.login_throttle),
                rate_limiter: RateLimiter::new(self.security.rate_limit),
                security: self.security,
            }),
        }
    }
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

    /// Escalates overdue workflow tasks every `interval` (E09-009): marks them and, where the
    /// step says so, reassigns them. Safe on every replica at once (`skip locked`). [`crate::serve`]
    /// starts it unless the interval is zero.
    pub fn spawn_workflow_sweep(
        &self,
        interval: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        let engine = self.inner.workflows.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                match engine
                    .escalate_overdue(time::OffsetDateTime::now_utc(), SWEEP_BATCH)
                    .await
                {
                    Ok(done) if !done.is_empty() => {
                        tracing::info!(escalated = done.len(), "escalated overdue workflow tasks");
                    }
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "workflow escalation sweep failed"),
                }
            }
        })
    }

    /// The workflow engine (E09-002); the inbox and actions (E09-003, E09-004) call it.
    #[must_use]
    pub fn workflows(&self) -> &WorkflowEngine {
        &self.inner.workflows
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
