use std::sync::Arc;

use rustapex_auth::{SessionConfig, SessionStore, UserStore};
use rustapex_db_postgres::PostgresAdapter;
use sqlx::PgPool;

use crate::config::AdminToken;
use crate::datasources::{DatasourceRegistry, EnvSecrets, SecretResolver};
use crate::security::{LoginThrottle, RateLimiter, SecurityConfig};

/// Shared, cheaply clonable application state.
#[derive(Debug, Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    db: PostgresAdapter,
    admin_token: Option<AdminToken>,
    datasources: DatasourceRegistry,
    users: UserStore,
    sessions: SessionStore,
    security: SecurityConfig,
    login_throttle: LoginThrottle,
    rate_limiter: RateLimiter,
}

/// Builds an [`AppState`]; every setting has a production default.
#[derive(Debug)]
pub struct AppStateBuilder {
    pool: PgPool,
    admin_token: Option<AdminToken>,
    secrets: Arc<dyn SecretResolver>,
    session_config: SessionConfig,
    security: SecurityConfig,
}

impl AppStateBuilder {
    /// Trusted proxies, allowed origins, rate limits and sign-in throttling.
    #[must_use]
    pub fn security(mut self, config: SecurityConfig) -> Self {
        self.security = config;
        self
    }

    #[must_use]
    pub fn admin_token(mut self, token: Option<AdminToken>) -> Self {
        self.admin_token = token;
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
        AppState {
            inner: Arc::new(Inner {
                db: PostgresAdapter::new(self.pool.clone()),
                admin_token: self.admin_token,
                datasources: DatasourceRegistry::new(self.secrets),
                users: UserStore::new(self.pool.clone()),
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
            admin_token: None,
            secrets: Arc::new(EnvSecrets),
            session_config: SessionConfig::default(),
            security: SecurityConfig::default(),
        }
    }

    /// State whose application datasource secrets come from environment variables.
    #[must_use]
    pub fn new(pool: PgPool, admin_token: Option<AdminToken>) -> Self {
        Self::builder(pool).admin_token(admin_token).build()
    }

    /// State with a custom secret resolver (tests, embedding, external secret stores).
    #[must_use]
    pub fn with_secrets(
        pool: PgPool,
        admin_token: Option<AdminToken>,
        secrets: Arc<dyn SecretResolver>,
    ) -> Self {
        Self::builder(pool)
            .admin_token(admin_token)
            .secrets(secrets)
            .build()
    }

    pub(crate) fn datasources(&self) -> &DatasourceRegistry {
        &self.inner.datasources
    }

    pub(crate) fn pool(&self) -> &PgPool {
        self.inner.db.pool()
    }

    pub(crate) fn db(&self) -> &PostgresAdapter {
        &self.inner.db
    }

    pub(crate) fn admin_token(&self) -> Option<&AdminToken> {
        self.inner.admin_token.as_ref()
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
