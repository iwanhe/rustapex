//! Database adapter contract.
//!
//! The runtime never talks to a concrete database driver directly; it goes through
//! [`DatabaseAdapter`]. PostgreSQL is the first implementation (`rustapex-db-postgres`);
//! Oracle and others follow as separate crates so their driver dependencies stay optional.
//!
//! Data access is **always parameterised** (ADR-0008): SQL text and values travel separately
//! in a [`QueryRequest`]; values are typed [`Value`]s bound by the driver. Metadata SQL uses
//! APEX-style named bind variables (`:P10_AMOUNT`), translated by [`NamedQuery`].
//! Transactions arrive with E05-008.

mod named;
mod value;

use async_trait::async_trait;
use serde::Serialize;

pub use named::NamedQuery;
pub use value::{Value, ValueType};

/// Errors surfaced by adapters. Messages must never contain credentials or bound values.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("database is unavailable: {0}")]
    Unavailable(String),
    #[error("object not found: {0}")]
    NotFound(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// A constraint rejected the change (unique, foreign key, not null, check).
    #[error("{kind} constraint violated{}", constraint.as_deref().map(|c| format!(" ({c})")).unwrap_or_default())]
    Constraint {
        kind: ConstraintKind,
        constraint: Option<String>,
    },
    /// The statement was rejected by the database (syntax, types, permissions …).
    #[error("query failed: {0}")]
    Query(String),
    #[error("database error: {0}")]
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintKind {
    Unique,
    ForeignKey,
    NotNull,
    Check,
}

impl std::fmt::Display for ConstraintKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unique => "unique",
            Self::ForeignKey => "foreign key",
            Self::NotNull => "not null",
            Self::Check => "check",
        })
    }
}

/// SQL dialect of an adapter: decides placeholder syntax and, later, query-builder output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    Postgres,
}

impl Dialect {
    /// Positional placeholder for the 1-based parameter `index`.
    #[must_use]
    pub fn placeholder(self, index: usize) -> String {
        match self {
            Self::Postgres => format!("${index}"),
        }
    }
}

/// A parameterised statement: SQL text with positional placeholders plus typed values.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryRequest {
    pub sql: String,
    pub params: Vec<Value>,
    /// Upper bound on returned rows; extra rows are not fetched and `truncated` is set.
    pub max_rows: Option<usize>,
}

impl QueryRequest {
    #[must_use]
    pub fn new(sql: impl Into<String>, params: Vec<Value>) -> Self {
        Self {
            sql: sql.into(),
            params,
            max_rows: None,
        }
    }

    #[must_use]
    pub fn with_max_rows(mut self, max_rows: usize) -> Self {
        self.max_rows = Some(max_rows);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResultColumn {
    pub name: String,
    /// Logical type, or `None` when the database type has no RustAPEX mapping yet.
    pub value_type: Option<ValueType>,
    /// Database-native type name, e.g. `NUMERIC`, `TIMESTAMPTZ`.
    pub db_type: String,
}

/// Rows returned by a query. Cells are in column order.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueryResult {
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<Value>>,
    /// `true` when more rows existed than `max_rows` allowed.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExecuteResult {
    pub rows_affected: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthStatus {
    /// Adapter kind, e.g. `postgres`.
    pub adapter: &'static str,
    /// Server version string reported by the database.
    pub server_version: String,
    /// Name of the connected database.
    pub database: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColumnMetadata {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableMetadata {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnMetadata>,
}

/// A qualified table reference. Names are passed as bind values, never interpolated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRef<'a> {
    pub schema: Option<&'a str>,
    pub name: &'a str,
}

#[async_trait]
pub trait DatabaseAdapter: Send + Sync + std::fmt::Debug {
    /// SQL dialect spoken by this adapter.
    fn dialect(&self) -> Dialect;

    /// Verifies connectivity with a cheap round trip.
    async fn health_check(&self) -> Result<HealthStatus, DatabaseError>;

    /// Describes a table's columns (FR-DATA-003 table/column discovery).
    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError>;

    /// Runs a row-returning statement with bound parameters.
    async fn query(&self, request: QueryRequest) -> Result<QueryResult, DatabaseError>;

    /// Runs a statement that changes data, with bound parameters.
    async fn execute(&self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError>;
}
