//! PostgreSQL implementation of the RustAPEX database adapter, plus the embedded
//! platform-database migrations.
//!
//! All SQL in this crate is static text with `$n` bind parameters (see ADR-0008).

use std::time::Duration;

use async_trait::async_trait;
use rustapex_db::{
    ColumnMetadata, DatabaseAdapter, DatabaseError, HealthStatus, TableMetadata, TableRef,
};
use sqlx::postgres::{PgPool, PgPoolOptions};

pub use sqlx::migrate::Migrator;

/// Platform database migrations, embedded at compile time from `/migrations`.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// Connection pool settings.
#[derive(Debug, Clone)]
pub struct PoolSettings {
    pub max_connections: u32,
    pub acquire_timeout: Duration,
}

impl Default for PoolSettings {
    fn default() -> Self {
        Self {
            max_connections: 10,
            acquire_timeout: Duration::from_secs(5),
        }
    }
}

/// Creates a connection pool. The URL is never logged.
pub async fn connect(url: &str, settings: &PoolSettings) -> Result<PgPool, DatabaseError> {
    PgPoolOptions::new()
        .max_connections(settings.max_connections)
        .acquire_timeout(settings.acquire_timeout)
        .connect(url)
        .await
        .map_err(|e| DatabaseError::Unavailable(redact(&e)))
}

/// Applies pending platform migrations.
pub async fn migrate(pool: &PgPool) -> Result<(), DatabaseError> {
    MIGRATOR
        .run(pool)
        .await
        .map_err(|e| DatabaseError::Other(format!("migration failed: {e}")))
}

/// Returns `true` when every embedded migration has been applied successfully.
pub async fn migrations_applied(pool: &PgPool) -> Result<bool, DatabaseError> {
    let applied: Vec<i64> =
        sqlx::query_scalar("select version from _sqlx_migrations where success order by version")
            .fetch_all(pool)
            .await
            .map_err(|e| DatabaseError::Other(e.to_string()))?;
    let expected: Vec<i64> = MIGRATOR.iter().map(|m| m.version).collect();
    Ok(expected.iter().all(|v| applied.contains(v)))
}

fn redact(error: &sqlx::Error) -> String {
    // sqlx connection errors do not include passwords, but keep the message coarse anyway.
    match error {
        sqlx::Error::PoolTimedOut => "timed out acquiring a connection".to_owned(),
        sqlx::Error::Io(e) => format!("i/o error: {}", e.kind()),
        sqlx::Error::Tls(_) => "tls error".to_owned(),
        sqlx::Error::Database(e) => format!("database error: {}", e.message()),
        other => other.to_string(),
    }
}

/// PostgreSQL datasource adapter.
#[derive(Debug, Clone)]
pub struct PostgresAdapter {
    pool: PgPool,
}

impl PostgresAdapter {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

#[async_trait]
impl DatabaseAdapter for PostgresAdapter {
    async fn health_check(&self) -> Result<HealthStatus, DatabaseError> {
        let server_version: String = sqlx::query_scalar("select current_setting('server_version')")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| DatabaseError::Unavailable(redact(&e)))?;
        Ok(HealthStatus {
            adapter: "postgres",
            server_version,
        })
    }

    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError> {
        let schema = table.schema.unwrap_or("public");
        let rows: Vec<(String, String, bool, bool)> = sqlx::query_as(
            "select c.column_name::text,
                    c.data_type::text,
                    c.is_nullable = 'YES',
                    exists (
                       select 1
                         from information_schema.table_constraints tc
                         join information_schema.key_column_usage kcu
                           on kcu.constraint_name = tc.constraint_name
                          and kcu.table_schema    = tc.table_schema
                        where tc.constraint_type = 'PRIMARY KEY'
                          and tc.table_schema    = c.table_schema
                          and tc.table_name      = c.table_name
                          and kcu.column_name    = c.column_name
                    )
               from information_schema.columns c
              where c.table_schema = $1
                and c.table_name   = $2
              order by c.ordinal_position",
        )
        .bind(schema)
        .bind(table.name)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::Other(redact(&e)))?;

        if rows.is_empty() {
            return Err(DatabaseError::NotFound(format!("{schema}.{}", table.name)));
        }
        Ok(TableMetadata {
            schema: schema.to_owned(),
            name: table.name.to_owned(),
            columns: rows
                .into_iter()
                .map(|(name, data_type, nullable, primary_key)| ColumnMetadata {
                    name,
                    data_type,
                    nullable,
                    primary_key,
                })
                .collect(),
        })
    }
}
