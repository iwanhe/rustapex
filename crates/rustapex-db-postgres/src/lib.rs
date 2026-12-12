//! PostgreSQL implementation of the RustAPEX database adapter, plus the embedded
//! platform-database migrations.
//!
//! All SQL in this crate is static text with `$n` bind parameters (see ADR-0008).

use std::time::Duration;

mod codec;
mod exec;

use async_trait::async_trait;
use rustapex_db::{
    ColumnMetadata, ColumnReference, DatabaseAdapter, DatabaseError, DatabaseTransaction, Dialect,
    ExecuteResult, HealthStatus, QueryDescription, QueryRequest, QueryResult, TableKind,
    TableMetadata, TableRef, TableSummary, TransactionOptions,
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

/// Creates a pool without connecting; connections are opened on first use. Used for
/// application datasources so a down datasource never blocks server start-up.
pub fn connect_lazy(url: &str, settings: &PoolSettings) -> Result<PgPool, DatabaseError> {
    PgPoolOptions::new()
        .max_connections(settings.max_connections)
        .acquire_timeout(settings.acquire_timeout)
        .connect_lazy(url)
        // The parse error may echo parts of the URL: keep it generic.
        .map_err(|_| {
            DatabaseError::InvalidRequest("invalid PostgreSQL connection string".to_owned())
        })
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
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }

    async fn query(&self, request: QueryRequest) -> Result<QueryResult, DatabaseError> {
        let mut conn = self.pool.acquire().await.map_err(codec::map_error)?;
        exec::query_on(&mut conn, request).await
    }

    async fn execute(&self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError> {
        let mut conn = self.pool.acquire().await.map_err(codec::map_error)?;
        exec::execute_on(&mut conn, request).await
    }

    async fn describe_query(&self, sql: &str) -> Result<QueryDescription, DatabaseError> {
        let mut conn = self.pool.acquire().await.map_err(codec::map_error)?;
        exec::describe_on(&mut conn, sql).await
    }

    async fn begin(
        &self,
        options: TransactionOptions,
    ) -> Result<Box<dyn DatabaseTransaction>, DatabaseError> {
        let mut tx = self.pool.begin().await.map_err(codec::map_error)?;
        if let Some(timeout) = options.statement_timeout {
            // `set_config(..., true)` is transaction-local and, unlike SET, accepts a bind value.
            sqlx::query("select set_config('statement_timeout', $1, true)")
                .bind(format!("{}ms", timeout.as_millis().max(1)))
                .execute(&mut *tx)
                .await
                .map_err(codec::map_error)?;
        }
        Ok(Box::new(exec::PgTransaction { tx }))
    }

    async fn list_tables(&self, schema: Option<&str>) -> Result<Vec<TableSummary>, DatabaseError> {
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "select table_schema::text, table_name::text, table_type::text
               from information_schema.tables
              where table_type in ('BASE TABLE', 'VIEW')
                and table_schema not in ('pg_catalog', 'information_schema')
                and table_schema not like 'pg\\_%'
                and ($1::text is null or table_schema = $1)
              order by table_schema, table_name",
        )
        .bind(schema)
        .fetch_all(&self.pool)
        .await
        .map_err(codec::map_error)?;
        Ok(rows
            .into_iter()
            .map(|(schema, name, kind)| TableSummary {
                schema,
                name,
                kind: if kind == "VIEW" {
                    TableKind::View
                } else {
                    TableKind::Table
                },
            })
            .collect())
    }

    async fn health_check(&self) -> Result<HealthStatus, DatabaseError> {
        let (server_version, database): (String, String) =
            sqlx::query_as("select current_setting('server_version'), current_database()::text")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| DatabaseError::Unavailable(redact(&e)))?;
        Ok(HealthStatus {
            adapter: "postgres",
            server_version,
            database,
        })
    }

    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError> {
        let schema = table.schema.unwrap_or("public");
        let rows: Vec<(String, String, bool, bool, bool, bool)> = sqlx::query_as(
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
                    ),
                    c.column_default is not null or c.is_identity = 'YES',
                    c.is_generated = 'ALWAYS'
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

        // Single-column foreign keys, from the catalogue every user can read (the
        // information_schema views hide tables the user does not own).
        let keys: Vec<(String, String, String, String)> = sqlx::query_as(
            "select a.attname::text, fn.nspname::text, ft.relname::text, fa.attname::text
               from pg_catalog.pg_constraint con
               join pg_catalog.pg_class t      on t.oid = con.conrelid
               join pg_catalog.pg_namespace n  on n.oid = t.relnamespace
               join pg_catalog.pg_class ft     on ft.oid = con.confrelid
               join pg_catalog.pg_namespace fn on fn.oid = ft.relnamespace
               join pg_catalog.pg_attribute a  on a.attrelid = con.conrelid and a.attnum = con.conkey[1]
               join pg_catalog.pg_attribute fa on fa.attrelid = con.confrelid and fa.attnum = con.confkey[1]
              where con.contype = 'f'
                and cardinality(con.conkey) = 1
                and n.nspname = $1
                and t.relname = $2
              order by con.conname",
        )
        .bind(schema)
        .bind(table.name)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| DatabaseError::Other(redact(&e)))?;

        Ok(TableMetadata {
            schema: schema.to_owned(),
            name: table.name.to_owned(),
            columns: rows
                .into_iter()
                .map(
                    |(name, data_type, nullable, primary_key, has_default, generated)| {
                        let references = keys.iter().find(|(column, ..)| *column == name).map(
                            |(_, schema, table, column)| ColumnReference {
                                schema: schema.clone(),
                                table: table.clone(),
                                column: column.clone(),
                            },
                        );
                        ColumnMetadata {
                            name,
                            data_type,
                            nullable,
                            primary_key,
                            has_default,
                            generated,
                            references,
                        }
                    },
                )
                .collect(),
        })
    }
}
