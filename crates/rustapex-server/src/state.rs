use std::sync::Arc;

use rustapex_db_postgres::PostgresAdapter;
use sqlx::PgPool;

use crate::config::AdminToken;

/// Shared, cheaply clonable application state.
#[derive(Debug, Clone)]
pub struct AppState {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    db: PostgresAdapter,
    admin_token: Option<AdminToken>,
}

impl AppState {
    #[must_use]
    pub fn new(pool: PgPool, admin_token: Option<AdminToken>) -> Self {
        Self {
            inner: Arc::new(Inner {
                db: PostgresAdapter::new(pool),
                admin_token,
            }),
        }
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
