//! Oracle Database adapter for RustAPEX: a **read-only** proof of concept (E05-010, ADR-0041).
//!
//! The adapter speaks to Oracle Database 19c and later through `oracledb`, Oracle's own
//! pure-Rust driver, so no Oracle Client libraries are needed. The driver is blocking; every call
//! runs on Tokio's blocking pool and holds one connection from a small pool of this crate.
//!
//! **Read-only.** The adapter runs queries only: a statement the driver does not parse as a
//! query is refused before it reaches the database, [`DatabaseAdapter::execute`] and
//! [`DatabaseTransaction::run_script`] are refused, and every call ends with a rollback. A
//! transaction runs as `set transaction read only`, so the database itself refuses changes and
//! row locks in it (ORA-01456) and all its queries see one snapshot. The datasource user should
//! hold `READ` grants only, which also rule out `select … for update`. Data in an ERP such as
//! Oracle E-Business Suite is written through the ERP's own APIs, never into its tables.
//!
//! All SQL in this crate is static text with `:n` bind parameters (ADR-0008).

mod catalog;
mod codec;
mod exec;
mod pool;

use std::time::Duration;

use async_trait::async_trait;
use rustapex_db::{
    DatabaseAdapter, DatabaseError, DatabaseTransaction, Dialect, ExecuteResult, HealthStatus,
    QueryDescription, QueryRequest, QueryResult, TableMetadata, TableRef, TableSummary,
    TransactionOptions,
};

use crate::pool::Pool;

/// Connection settings of an Oracle datasource.
#[derive(Clone)]
pub struct OracleSettings {
    /// Easy Connect string (`host:port/service_name`) or a connect descriptor.
    pub connect_string: String,
    pub user: String,
    pub password: String,
    /// Upper bound on open connections.
    pub max_connections: usize,
    /// How long a call waits for a free connection.
    pub acquire_timeout: Duration,
    /// How long opening a connection may take.
    pub connect_timeout: Duration,
    /// Time limit of each database round trip, unless a transaction sets its own.
    pub statement_timeout: Duration,
}

impl OracleSettings {
    /// Settings with the default pool size and timeouts.
    #[must_use]
    pub fn new(
        connect_string: impl Into<String>,
        user: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            connect_string: connect_string.into(),
            user: user.into(),
            password: password.into(),
            max_connections: 5,
            acquire_timeout: Duration::from_secs(5),
            connect_timeout: Duration::from_secs(10),
            statement_timeout: Duration::from_secs(30),
        }
    }

    /// Parses `oracle://user:password@host:port/service_name`. User and password may be
    /// percent-encoded. Errors never echo the URL, which holds the password.
    pub fn from_url(url: &str) -> Result<Self, DatabaseError> {
        let invalid = || {
            DatabaseError::InvalidRequest(
                "invalid Oracle connection URL; expected oracle://user:password@host:port/service"
                    .to_owned(),
            )
        };
        let rest = url.strip_prefix("oracle://").ok_or_else(invalid)?;
        let (credentials, address) = rest.rsplit_once('@').ok_or_else(invalid)?;
        let (user, password) = credentials.split_once(':').ok_or_else(invalid)?;
        let (host_port, service) = address.split_once('/').ok_or_else(invalid)?;
        let user = percent_decode(user).ok_or_else(invalid)?;
        let password = percent_decode(password).ok_or_else(invalid)?;
        let valid_host = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        };
        let valid_service = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '$' | '#'))
        };
        if user.is_empty() || !valid_host(host_port) || !valid_service(service) {
            return Err(invalid());
        }
        Ok(Self::new(format!("{host_port}/{service}"), user, password))
    }
}

impl std::fmt::Debug for OracleSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OracleSettings")
            .field("connect_string", &self.connect_string)
            .field("user", &self.user)
            .field("password", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .field("acquire_timeout", &self.acquire_timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("statement_timeout", &self.statement_timeout)
            .finish()
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = input.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Read-only Oracle datasource adapter. Cloning shares the pool.
#[derive(Debug, Clone)]
pub struct OracleAdapter {
    pool: Pool,
}

impl OracleAdapter {
    /// Creates the adapter without connecting; connections are opened on first use, so a down
    /// datasource never blocks server start-up.
    pub fn new(settings: OracleSettings) -> Result<Self, DatabaseError> {
        Ok(Self {
            pool: Pool::new(settings)?,
        })
    }
}

fn read_only() -> DatabaseError {
    DatabaseError::InvalidRequest("Oracle datasources are read-only".to_owned())
}

#[async_trait]
impl DatabaseAdapter for OracleAdapter {
    fn dialect(&self) -> Dialect {
        Dialect::Oracle
    }

    async fn health_check(&self) -> Result<HealthStatus, DatabaseError> {
        self.pool.run(None, exec::health).await
    }

    async fn list_tables(&self, schema: Option<&str>) -> Result<Vec<TableSummary>, DatabaseError> {
        let schema = schema.map(str::to_owned);
        self.pool
            .run(None, move |conn| {
                catalog::list_tables(conn, schema.as_deref())
            })
            .await
    }

    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError> {
        let schema = table.schema.map(str::to_owned);
        let name = table.name.to_owned();
        self.pool
            .run(None, move |conn| {
                catalog::describe_table(conn, schema.as_deref(), &name)
            })
            .await
    }

    async fn begin(
        &self,
        options: TransactionOptions,
    ) -> Result<Box<dyn DatabaseTransaction>, DatabaseError> {
        let lease = self.pool.lease(options.statement_timeout, true).await?;
        Ok(Box::new(OracleTransaction { lease: Some(lease) }))
    }

    async fn query(&self, request: QueryRequest) -> Result<QueryResult, DatabaseError> {
        self.pool
            .run(None, move |conn| exec::query(conn, &request))
            .await
    }

    async fn describe_query(&self, sql: &str) -> Result<QueryDescription, DatabaseError> {
        let sql = sql.to_owned();
        self.pool
            .run(None, move |conn| exec::describe(conn, &sql))
            .await
    }

    async fn execute(&self, _request: QueryRequest) -> Result<ExecuteResult, DatabaseError> {
        Err(read_only())
    }
}

/// A read-only transaction on one connection: every query sees the same snapshot of the data.
/// Oracle refuses (ORA-01466) a read-only transaction's query on a table whose definition
/// changed after the transaction began, or a few seconds before.
/// Dropping it without commit rolls back, which for a read-only transaction only ends it.
#[derive(Debug)]
struct OracleTransaction {
    lease: Option<pool::Lease>,
}

impl OracleTransaction {
    async fn run<T, F>(&mut self, f: F) -> Result<T, DatabaseError>
    where
        T: Send + 'static,
        F: FnOnce(&oracledb::Connection) -> Result<T, DatabaseError> + Send + 'static,
    {
        let lease = self
            .lease
            .take()
            .ok_or_else(|| DatabaseError::Other("transaction already ended".to_owned()))?;
        let (lease, result) = lease.run(f).await?;
        self.lease = Some(lease);
        result
    }
}

#[async_trait]
impl DatabaseTransaction for OracleTransaction {
    async fn query(&mut self, request: QueryRequest) -> Result<QueryResult, DatabaseError> {
        self.run(move |conn| exec::query(conn, &request)).await
    }

    async fn execute(&mut self, _request: QueryRequest) -> Result<ExecuteResult, DatabaseError> {
        Err(read_only())
    }

    async fn run_script(&mut self, _script: &str) -> Result<(), DatabaseError> {
        Err(read_only())
    }

    async fn commit(mut self: Box<Self>) -> Result<(), DatabaseError> {
        // Nothing to commit in a read-only transaction; ending it is a rollback.
        match self.lease.take() {
            Some(lease) => lease.finish().await,
            None => Err(DatabaseError::Other("transaction already ended".to_owned())),
        }
    }

    async fn rollback(mut self: Box<Self>) -> Result<(), DatabaseError> {
        match self.lease.take() {
            Some(lease) => lease.finish().await,
            None => Err(DatabaseError::Other("transaction already ended".to_owned())),
        }
    }
}

impl Drop for OracleTransaction {
    fn drop(&mut self) {
        if let Some(lease) = self.lease.take() {
            lease.finish_in_background();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_is_parsed_and_decoded() {
        let s = OracleSettings::from_url("oracle://apps:p%40ss%3Aw0rd@db.example.com:1521/EBSPROD")
            .unwrap();
        assert_eq!(s.connect_string, "db.example.com:1521/EBSPROD");
        assert_eq!(s.user, "apps");
        assert_eq!(s.password, "p@ss:w0rd");
    }

    #[test]
    fn bad_urls_are_refused_without_echoing_them() {
        for url in [
            "postgres://u:p@h:1/db",
            "oracle://u@h:1521/svc",
            "oracle://u:secret@h:1521",
            "oracle://:secret@h:1521/svc",
            "oracle://u:secret@h:1521/svc?x=1",
            "oracle://u:secret@h;drop:1521/svc",
            "oracle://u:%zz@h:1521/svc",
        ] {
            let err = OracleSettings::from_url(url).unwrap_err().to_string();
            assert!(!err.contains("secret"), "{url}: {err}");
        }
    }

    #[test]
    fn debug_hides_the_password() {
        let s = OracleSettings::new("h:1521/svc", "apps", "topsecret");
        assert!(!format!("{s:?}").contains("topsecret"));
    }
}
