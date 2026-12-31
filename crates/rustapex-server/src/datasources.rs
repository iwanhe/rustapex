//! Application datasources (E05-011).
//!
//! Metadata names a datasource's secret (`connection_secret: RUSTAPEX_DB_PRIMARY`); the value
//! comes from the environment and never from metadata. Pools are created lazily — a datasource
//! that is down never blocks start-up — and shared per secret, so two applications using the
//! same secret share one pool.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rustapex_db::{
    DatabaseAdapter, DatabaseError, HealthStatus, QueryDescription, TableMetadata, TableRef,
};
use rustapex_db_oracle::{OracleAdapter, OracleSettings};
use rustapex_db_postgres::{PoolSettings, PostgresAdapter};
use rustapex_metadata::DATASOURCE_SECRET_PREFIX;
use rustapex_metadata::model::{Datasource, DatasourceType};

/// Looks up secret values by name. The default reads environment variables.
pub trait SecretResolver: Send + Sync + fmt::Debug {
    fn resolve(&self, name: &str) -> Option<String>;
}

/// Reads secrets from process environment variables.
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvSecrets;

impl SecretResolver for EnvSecrets {
    fn resolve(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }
}

/// Fixed secrets, for tests and embedding. Values are redacted in `Debug`.
#[derive(Clone, Default)]
pub struct StaticSecrets(HashMap<String, String>);

impl StaticSecrets {
    #[must_use]
    pub fn new<K: Into<String>, V: Into<String>>(pairs: impl IntoIterator<Item = (K, V)>) -> Self {
        Self(
            pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }
}

impl fmt::Debug for StaticSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}

impl SecretResolver for StaticSecrets {
    fn resolve(&self, name: &str) -> Option<String> {
        self.0.get(name).cloned()
    }
}

/// Why a datasource could not be provided. Messages never contain secret values.
#[derive(Debug, thiserror::Error)]
pub enum DatasourceError {
    #[error(
        "connection secret `{0}` is not allowed; application secrets must start with `{DATASOURCE_SECRET_PREFIX}`"
    )]
    SecretNotAllowed(String),
    #[error("connection secret `{0}` is not configured on this server")]
    SecretMissing(String),
    #[error("connection secret `{secret}` is invalid: {reason}")]
    InvalidSecret { secret: String, reason: String },
}

/// Cache key for table metadata: (secret, schema, table).
type TableKey = (String, String, String);
/// Cache key for described statements: (secret, rendered SQL).
type QueryKey = (String, String);

/// Pools for application datasources, keyed by secret name, plus a catalogue cache
/// (table → columns) used to verify metadata against the real database (E05-009).
#[derive(Debug)]
pub struct DatasourceRegistry {
    secrets: Arc<dyn SecretResolver>,
    settings: PoolSettings,
    pools: RwLock<HashMap<String, Arc<dyn DatabaseAdapter>>>,
    tables: RwLock<HashMap<TableKey, Arc<TableMetadata>>>,
    queries: RwLock<HashMap<QueryKey, Arc<QueryDescription>>>,
}

/// Default PostgreSQL schema when metadata does not name one.
pub const DEFAULT_SCHEMA: &str = "public";

/// The schema a table without one is looked up in: `public` on PostgreSQL; on Oracle the
/// datasource user's own schema, written as the empty string (ADR-0041).
#[must_use]
pub fn default_schema(kind: DatasourceType) -> &'static str {
    match kind {
        DatasourceType::Postgres => DEFAULT_SCHEMA,
        DatasourceType::Oracle => "",
    }
}

/// Time budget for a datasource health check, so `/ready` stays fast when one is down.
pub const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

impl DatasourceRegistry {
    #[must_use]
    pub fn new(secrets: Arc<dyn SecretResolver>) -> Self {
        Self {
            secrets,
            settings: PoolSettings::default(),
            pools: RwLock::new(HashMap::new()),
            tables: RwLock::new(HashMap::new()),
            queries: RwLock::new(HashMap::new()),
        }
    }

    /// Table metadata from the cache, loading it from the datasource on a miss.
    pub async fn describe(
        &self,
        ds: &Datasource,
        schema: Option<&str>,
        table: &str,
    ) -> Result<Arc<TableMetadata>, CatalogError> {
        let schema = schema.unwrap_or(default_schema(ds.kind));
        let key = (
            ds.connection_secret.clone(),
            schema.to_owned(),
            table.to_owned(),
        );
        if let Some(hit) = self
            .tables
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return Ok(Arc::clone(hit));
        }
        let adapter = self.adapter(ds)?;
        let meta = Arc::new(
            adapter
                .describe_table(TableRef {
                    schema: (!schema.is_empty()).then_some(schema),
                    name: table,
                })
                .await?,
        );
        self.tables
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, Arc::clone(&meta));
        Ok(meta)
    }

    /// The output columns and parameter types of a rendered statement (query sources and
    /// query lists of values, ADR-0022), from the cache or by asking the datasource to prepare
    /// it. Nothing is executed.
    pub async fn describe_query(
        &self,
        ds: &Datasource,
        sql: &str,
    ) -> Result<Arc<QueryDescription>, CatalogError> {
        let key = (ds.connection_secret.clone(), sql.to_owned());
        if let Some(hit) = self
            .queries
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
        {
            return Ok(Arc::clone(hit));
        }
        let adapter = self.adapter(ds)?;
        let described = Arc::new(adapter.describe_query(sql).await?);
        self.queries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, Arc::clone(&described));
        Ok(described)
    }

    /// Forgets cached table metadata and described statements for a secret, e.g. before
    /// verifying a publish.
    pub fn invalidate(&self, secret: &str) {
        self.tables
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(s, _, _), _| s != secret);
        self.queries
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|(s, _), _| s != secret);
    }

    /// Returns the adapter for a datasource, creating its pool on first use.
    /// A secret change in the environment takes effect after a restart.
    pub fn adapter(&self, ds: &Datasource) -> Result<Arc<dyn DatabaseAdapter>, DatasourceError> {
        let secret = ds.connection_secret.as_str();
        // Defence in depth: metadata validation enforces the prefix too.
        if !secret.starts_with(DATASOURCE_SECRET_PREFIX) {
            return Err(DatasourceError::SecretNotAllowed(secret.to_owned()));
        }
        let dialect = match ds.kind {
            DatasourceType::Postgres => rustapex_db::Dialect::Postgres,
            DatasourceType::Oracle => rustapex_db::Dialect::Oracle,
        };
        if let Some(adapter) = self.read().get(secret) {
            // One secret, one database: a datasource of another type cannot share its pool.
            if adapter.dialect() != dialect {
                return Err(DatasourceError::InvalidSecret {
                    secret: secret.to_owned(),
                    reason: "it is already used by a datasource of another type".to_owned(),
                });
            }
            return Ok(Arc::clone(adapter));
        }
        let url = self
            .secrets
            .resolve(secret)
            .ok_or_else(|| DatasourceError::SecretMissing(secret.to_owned()))?;
        let adapter: Arc<dyn DatabaseAdapter> = match ds.kind {
            DatasourceType::Postgres => {
                let pool =
                    rustapex_db_postgres::connect_lazy(&url, &self.settings).map_err(|e| {
                        DatasourceError::InvalidSecret {
                            secret: secret.to_owned(),
                            reason: e.to_string(),
                        }
                    })?;
                Arc::new(PostgresAdapter::new(pool))
            }
            // `oracle://user:password@host:port/service`; read-only (ADR-0041).
            DatasourceType::Oracle => {
                let invalid = |e: DatabaseError| DatasourceError::InvalidSecret {
                    secret: secret.to_owned(),
                    reason: e.to_string(),
                };
                let settings = OracleSettings::from_url(&url).map_err(invalid)?;
                Arc::new(OracleAdapter::new(settings).map_err(invalid)?)
            }
        };
        let mut pools = self
            .pools
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Another request may have created it meanwhile: keep the first one.
        let kept = Arc::clone(pools.entry(secret.to_owned()).or_insert(adapter));
        if kept.dialect() != dialect {
            return Err(DatasourceError::InvalidSecret {
                secret: secret.to_owned(),
                reason: "it is already used by a datasource of another type".to_owned(),
            });
        }
        Ok(kept)
    }

    /// Health of every pool created so far, keyed by secret name.
    pub async fn health(&self) -> Vec<(String, Result<HealthStatus, DatabaseError>)> {
        let pools: Vec<(String, Arc<dyn DatabaseAdapter>)> = self
            .read()
            .iter()
            .map(|(k, v)| (k.clone(), Arc::clone(v)))
            .collect();
        let mut out = Vec::with_capacity(pools.len());
        for (name, adapter) in pools {
            out.push((name, check(adapter.as_ref()).await));
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, HashMap<String, Arc<dyn DatabaseAdapter>>> {
        self.pools
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Failure to read the catalogue of a datasource.
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error(transparent)]
    Datasource(#[from] DatasourceError),
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

/// Health check bounded by [`HEALTH_TIMEOUT`].
pub async fn check(adapter: &dyn DatabaseAdapter) -> Result<HealthStatus, DatabaseError> {
    tokio::time::timeout(HEALTH_TIMEOUT, adapter.health_check())
        .await
        .unwrap_or_else(|_| {
            Err(DatabaseError::Unavailable(
                "health check timed out".to_owned(),
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ds(secret: &str) -> Datasource {
        Datasource {
            kind: DatasourceType::Postgres,
            connection_secret: secret.to_owned(),
            description: None,
        }
    }

    #[test]
    fn refuses_platform_secrets_even_if_configured() {
        let secrets = StaticSecrets::new([("DATABASE_URL", "postgres://u:p@h/platform")]);
        let registry = DatasourceRegistry::new(Arc::new(secrets));
        let err = registry.adapter(&ds("DATABASE_URL")).unwrap_err();
        assert!(matches!(err, DatasourceError::SecretNotAllowed(_)));
        assert!(!err.to_string().contains("u:p"));
    }

    #[test]
    fn missing_and_invalid_secrets_do_not_leak_values() {
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_BAD", "not a url with password hunter2")]);
        let registry = DatasourceRegistry::new(Arc::new(secrets));
        assert!(matches!(
            registry.adapter(&ds("RUSTAPEX_DB_NONE")),
            Err(DatasourceError::SecretMissing(_))
        ));
        let err = registry.adapter(&ds("RUSTAPEX_DB_BAD")).unwrap_err();
        assert!(matches!(err, DatasourceError::InvalidSecret { .. }));
        assert!(!err.to_string().contains("hunter2"), "{err}");
    }

    #[tokio::test]
    async fn pools_are_lazy_and_shared_per_secret() {
        // Nothing listens on port 1: creating the pool must still succeed (lazy).
        let secrets = StaticSecrets::new([("RUSTAPEX_DB_DOWN", "postgres://x@127.0.0.1:1/db")]);
        let registry = DatasourceRegistry::new(Arc::new(secrets));
        let a = registry.adapter(&ds("RUSTAPEX_DB_DOWN")).unwrap();
        let b = registry.adapter(&ds("RUSTAPEX_DB_DOWN")).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(format!("{:?}", StaticSecrets::new([("K", "secret-value")])).contains('K'));
        assert!(
            !format!("{:?}", StaticSecrets::new([("K", "secret-value")])).contains("secret-value")
        );
    }
}
