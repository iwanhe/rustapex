use std::sync::Arc;

use rustapex_db_postgres::PostgresAdapter;
use sqlx::PgPool;

use crate::config::AdminToken;
use crate::datasources::{DatasourceRegistry, EnvSecrets, SecretResolver};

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
}

impl AppState {
    /// State whose application datasource secrets come from environment variables.
    #[must_use]
    pub fn new(pool: PgPool, admin_token: Option<AdminToken>) -> Self {
        Self::with_secrets(pool, admin_token, Arc::new(EnvSecrets))
    }

    /// State with a custom secret resolver (tests, embedding, external secret stores).
    #[must_use]
    pub fn with_secrets(
        pool: PgPool,
        admin_token: Option<AdminToken>,
        secrets: Arc<dyn SecretResolver>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                db: PostgresAdapter::new(pool),
                admin_token,
                datasources: DatasourceRegistry::new(secrets),
            }),
        }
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
}
