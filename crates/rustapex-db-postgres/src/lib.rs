//! PostgreSQL implementation of the RustAPEX database adapter, plus the embedded
//! platform-database migrations.
//!
//! All SQL in this crate is static text with `$n` bind parameters (see ADR-0008).

use std::time::Duration;

mod codec;

use async_trait::async_trait;
use futures_util::TryStreamExt as _;
use rustapex_db::{
    ColumnMetadata, DatabaseAdapter, DatabaseError, Dialect, ExecuteResult, HealthStatus,
    QueryRequest, QueryResult, TableMetadata, TableRef,
};
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{AssertSqlSafe, Executor as _, Row as _, SqlSafeStr as _, Statement as _};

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
        let QueryRequest {
            sql,
            params,
            max_rows,
        } = request;
        // ADR-0008: `sql` carries placeholders only; every value is bound by `bind_all`.
        let sql = AssertSqlSafe(sql).into_sql_str();
        let query = codec::bind_all(sqlx::query(sql.clone()), params);
        let mut stream = query.fetch(&self.pool);

        let mut columns = None;
        let mut rows = Vec::new();
        let mut truncated = false;
        while let Some(row) = stream.try_next().await.map_err(codec::map_error)? {
            if max_rows.is_some_and(|max| rows.len() >= max) {
                truncated = true;
                break;
            }
            let cols = columns.get_or_insert_with(|| {
                row.columns()
                    .iter()
                    .map(codec::result_column)
                    .collect::<Vec<_>>()
            });
            rows.push(codec::decode_row(&row, cols)?);
        }
        drop(stream);

        let columns = match columns {
            Some(c) => c,
            // No rows: describe the statement so callers still get the column list.
            None => self
                .pool
                .prepare(sql)
                .await
                .map_err(codec::map_error)?
                .columns()
                .iter()
                .map(codec::result_column)
                .collect(),
        };
        Ok(QueryResult {
            columns,
            rows,
            truncated,
        })
    }

    async fn execute(&self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError> {
        let sql = AssertSqlSafe(request.sql).into_sql_str();
        let done = codec::bind_all(sqlx::query(sql), request.params)
            .execute(&self.pool)
            .await
            .map_err(codec::map_error)?;
        Ok(ExecuteResult {
            rows_affected: done.rows_affected(),
        })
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
