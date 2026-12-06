//! Database adapter contract.
//!
//! The runtime never talks to a concrete database driver directly; it goes through
//! [`DatabaseAdapter`]. PostgreSQL is the first implementation (`rustapex-db-postgres`);
//! Oracle and others follow as separate crates so their driver dependencies stay optional.
//!
//! WP-00 defines the connectivity and introspection part of the contract. Query execution,
//! CRUD and transactions (`query`, `execute`, `begin_transaction`) are added in epic E05
//! together with typed bind parameters and SQL validation — never string concatenation.

use async_trait::async_trait;
use serde::Serialize;

/// Errors surfaced by adapters. Messages must never contain credentials.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("database is unavailable: {0}")]
    Unavailable(String),
    #[error("object not found: {0}")]
    NotFound(String),
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("database error: {0}")]
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthStatus {
    /// Adapter kind, e.g. `postgres`.
    pub adapter: &'static str,
    /// Server version string reported by the database.
    pub server_version: String,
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
    /// Verifies connectivity with a cheap round trip.
    async fn health_check(&self) -> Result<HealthStatus, DatabaseError>;

    /// Describes a table's columns (FR-DATA-003 table/column discovery).
    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError>;
}
