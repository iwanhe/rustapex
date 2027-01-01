//! Database adapter contract.
//!
//! The runtime never talks to a concrete database driver directly; it goes through
//! [`DatabaseAdapter`]. PostgreSQL is the first implementation (`rustapex-db-postgres`);
//! Oracle (`rustapex-db-oracle`, read-only, ADR-0041) and others are separate crates so their
//! driver dependencies stay optional.
//!
//! Data access is **always parameterised** (ADR-0008): SQL text and values travel separately
//! in a [`QueryRequest`]; values are typed [`Value`]s bound by the driver. Metadata SQL uses
//! APEX-style named bind variables (`:P10_AMOUNT`), translated by [`NamedQuery`].
//! Identifiers (tables, columns) are only ever emitted through [`Dialect::quote_ident`].
//! Multi-statement work runs in a [`DatabaseTransaction`] (rolled back unless committed).

mod named;
mod value;

use std::time::Duration;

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
    /// The statement exceeded its time limit and was cancelled.
    #[error("statement timed out")]
    Timeout,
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
    /// Oracle Database 19c and later (ADR-0041).
    Oracle,
}

impl Dialect {
    /// Positional placeholder for the 1-based parameter `index`.
    #[must_use]
    pub fn placeholder(self, index: usize) -> String {
        match self {
            Self::Postgres => format!("${index}"),
            Self::Oracle => format!(":{index}"),
        }
    }

    /// Maximum identifier length in bytes.
    #[must_use]
    pub fn max_identifier_len(self) -> usize {
        match self {
            Self::Postgres => 63,
            // Oracle 12.2 and later (long identifiers); older releases are not supported.
            Self::Oracle => 128,
        }
    }

    /// Quotes an identifier (table, column, schema) for safe inclusion in SQL text.
    ///
    /// This is the **only** function allowed to put a name into generated SQL (ADR-0008).
    /// Quoting makes the name exact: reserved words and mixed case are taken literally, and
    /// embedded quotes are doubled so they cannot terminate the identifier. Names must also be
    /// verified against the datasource catalogue before use (E05-009).
    pub fn quote_ident(self, ident: &str) -> Result<String, DatabaseError> {
        if ident.is_empty() {
            return Err(DatabaseError::InvalidRequest(
                "identifier must not be empty".to_owned(),
            ));
        }
        if ident.contains('\0') {
            return Err(DatabaseError::InvalidRequest(
                "identifier must not contain NUL".to_owned(),
            ));
        }
        if ident.len() > self.max_identifier_len() {
            return Err(DatabaseError::InvalidRequest(format!(
                "identifier is longer than {} bytes",
                self.max_identifier_len()
            )));
        }
        match self {
            Self::Postgres => Ok(format!("\"{}\"", ident.replace('"', "\"\""))),
            // Oracle cannot escape a double quote inside a quoted identifier at all.
            Self::Oracle if ident.contains('"') => Err(DatabaseError::InvalidRequest(
                "identifier must not contain a double quote".to_owned(),
            )),
            Self::Oracle => Ok(format!("\"{}\"", oracle_name(ident))),
        }
    }

    /// Case-insensitive `LIKE` of `expr` read as text against the pattern in `param`, with `\`
    /// as the escape character (the pattern is built by the caller with wildcards escaped).
    #[must_use]
    pub fn like_text(self, expr: &str, param: &str) -> String {
        match self {
            Self::Postgres => format!("{expr}::text ilike {param} escape '\\'"),
            // Oracle converts numbers, dates and CLOBs to text for `lower`.
            Self::Oracle => format!("lower({expr}) like lower({param}) escape '\\'"),
        }
    }

    /// Literal, case-insensitive substring test of `expr` read as text (no wildcards).
    #[must_use]
    pub fn contains_text(self, expr: &str, param: &str) -> String {
        match self {
            Self::Postgres => format!("strpos(lower({expr}::text), lower({param}::text)) > 0"),
            Self::Oracle => format!("instr(lower({expr}), lower({param})) > 0"),
        }
    }

    /// `expr` as text, for a label shown to the user.
    #[must_use]
    pub fn as_text(self, expr: &str) -> String {
        match self {
            Self::Postgres => format!("{expr}::text"),
            Self::Oracle => format!("to_char({expr})"),
        }
    }

    /// Whether `expr`, compared as text, is one of the strings of the JSON array bound to
    /// `param` (row policies, ADR-0029).
    #[must_use]
    pub fn in_json_text_array(self, expr: &str, param: &str) -> String {
        match self {
            Self::Postgres => format!(
                "{expr}::text = any (array(select jsonb_array_elements_text({param}::text::jsonb)))"
            ),
            Self::Oracle => format!(
                "to_char({expr}) in (select jt.v from json_table({param}, '$[*]' columns (v varchar2(4000) path '$')) jt)"
            ),
        }
    }

    /// Whether `expr` is not null and, compared as text, is none of the strings of the JSON
    /// array bound to `param`; an empty array admits nothing (row policies, ADR-0047). `param`
    /// appears once, so positional binds need one value.
    #[must_use]
    pub fn not_in_json_text_array(self, expr: &str, param: &str) -> String {
        match self {
            Self::Postgres => format!(
                "({expr} is not null and (select count(*) > 0 and coalesce(sum(case when row_values.v = {expr}::text then 1 else 0 end), 0) = 0 from jsonb_array_elements_text({param}::text::jsonb) as row_values(v)))"
            ),
            Self::Oracle => format!(
                "({expr} is not null and (select case when count(*) > 0 and sum(case when jt.v = to_char({expr}) then 1 else 0 end) = 0 then 1 else 0 end from json_table({param}, '$[*]' columns (v varchar2(4000) path '$')) jt) = 1)"
            ),
        }
    }

    /// Clause that keeps the first rows of an ordered query; `param` holds the row count.
    #[must_use]
    pub fn limit(self, param: &str) -> String {
        match self {
            Self::Postgres => format!("limit {param}"),
            Self::Oracle => format!("fetch first {param} rows only"),
        }
    }

    /// Whether a placeholder may appear more than once with one value. Oracle binds
    /// positional placeholders per occurrence, so each needs a value of its own.
    #[must_use]
    pub fn reuses_placeholders(self) -> bool {
        match self {
            Self::Postgres => true,
            Self::Oracle => false,
        }
    }

    /// Quotes `schema.name`, or just `name` when no schema is given.
    pub fn quote_qualified(
        self,
        schema: Option<&str>,
        name: &str,
    ) -> Result<String, DatabaseError> {
        let name = self.quote_ident(name)?;
        Ok(match schema {
            Some(s) => format!("{}.{name}", self.quote_ident(s)?),
            None => name,
        })
    }
}

/// The name Oracle stores for a RustAPEX name. Metadata names are lower case, like Oracle's
/// unquoted names, which Oracle stores in upper case; a name with an upper-case letter is taken
/// as written (ADR-0041).
#[must_use]
pub fn oracle_name(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_uppercase()) {
        name.to_owned()
    } else {
        name.to_ascii_uppercase()
    }
}

/// The RustAPEX name of a name Oracle stores: upper-case names (Oracle's unquoted names) in
/// lower case, a name with a lower-case letter as it is. The inverse of [`oracle_name`].
#[must_use]
pub fn from_oracle_name(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_lowercase()) {
        name.to_owned()
    } else {
        name.to_ascii_lowercase()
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

/// What a statement returns and expects, read from the database without running it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueryDescription {
    /// Output columns in order; `data_type` uses the catalogue's spelling (as in
    /// [`ColumnMetadata::data_type`], e.g. `bigint`, `character varying`).
    pub columns: Vec<DescribedColumn>,
    /// Type of each positional parameter (`$1` first), in the same spelling.
    pub params: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DescribedColumn {
    pub name: String,
    pub data_type: String,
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
    /// The database fills the column when an insert leaves it out (a default or an identity).
    pub has_default: bool,
    /// Computed by the database (`generated always as …`); it cannot be written.
    pub generated: bool,
    /// The column a single-column foreign key points to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub references: Option<ColumnReference>,
}

/// The target of a single-column foreign key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ColumnReference {
    pub schema: String,
    pub table: String,
    pub column: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableMetadata {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnMetadata>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    Table,
    View,
}

/// A table or view visible to the datasource user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableSummary {
    pub schema: String,
    pub name: String,
    pub kind: TableKind,
}

/// Options for [`DatabaseAdapter::begin`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TransactionOptions {
    /// Per-statement time limit inside the transaction; `None` keeps the server default.
    pub statement_timeout: Option<Duration>,
}

/// A unit of work. Dropping it without [`commit`](Self::commit) rolls everything back.
#[async_trait]
pub trait DatabaseTransaction: Send + std::fmt::Debug {
    async fn query(&mut self, request: QueryRequest) -> Result<QueryResult, DatabaseError>;
    async fn execute(&mut self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError>;
    /// Runs an SQL script of one or more statements verbatim (simple query protocol, no bind
    /// parameters). Only for the data-model migrations and seed scripts of a deployment package
    /// (E10-006, ADR-0033), which an `apps:deploy` holder authored as a whole; platform code
    /// never builds the text it passes here.
    async fn run_script(&mut self, script: &str) -> Result<(), DatabaseError>;
    async fn commit(self: Box<Self>) -> Result<(), DatabaseError>;
    async fn rollback(self: Box<Self>) -> Result<(), DatabaseError>;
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

    /// Lists tables and views; `schema = None` lists every non-system schema.
    async fn list_tables(&self, schema: Option<&str>) -> Result<Vec<TableSummary>, DatabaseError>;

    /// Describes a table's or view's columns (FR-DATA-003 table/column discovery).
    async fn describe_table(&self, table: TableRef<'_>) -> Result<TableMetadata, DatabaseError>;

    /// Starts a transaction (FR-DATA-007).
    async fn begin(
        &self,
        options: TransactionOptions,
    ) -> Result<Box<dyn DatabaseTransaction>, DatabaseError>;

    /// Runs a row-returning statement with bound parameters.
    async fn query(&self, request: QueryRequest) -> Result<QueryResult, DatabaseError>;

    /// Prepares `sql` without running it and returns its output columns and parameter types
    /// (`PREPARE` / describe). Fails like a query would when the statement refers to tables or
    /// columns that do not exist.
    async fn describe_query(&self, sql: &str) -> Result<QueryDescription, DatabaseError>;

    /// Runs a statement that changes data, with bound parameters.
    async fn execute(&self, request: QueryRequest) -> Result<ExecuteResult, DatabaseError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_ident_is_exact_and_escapes_quotes() {
        let pg = Dialect::Postgres;
        let cases = [
            ("amount", r#""amount""#),
            ("select", r#""select""#), // reserved word taken literally
            ("MixedCase", r#""MixedCase""#), // case preserved
            ("jumlah_ü_✓", r#""jumlah_ü_✓""#),
            (r#"a"b"#, r#""a""b""#), // embedded quote doubled
            (r#"x"; drop table t; --"#, r#""x""; drop table t; --""#),
        ];
        for (input, expected) in cases {
            assert_eq!(pg.quote_ident(input).unwrap(), expected, "{input}");
        }
        assert_eq!(
            pg.quote_qualified(Some("sales"), "orders").unwrap(),
            r#""sales"."orders""#
        );
        assert_eq!(pg.quote_qualified(None, "orders").unwrap(), r#""orders""#);
    }

    #[test]
    fn quote_ident_rejects_empty_nul_and_overlong() {
        let pg = Dialect::Postgres;
        assert!(pg.quote_ident("").is_err());
        assert!(pg.quote_ident("a\0b").is_err());
        assert!(pg.quote_ident(&"x".repeat(64)).is_err());
        assert!(pg.quote_ident(&"x".repeat(63)).is_ok());
    }

    #[test]
    fn oracle_placeholders_and_identifiers() {
        let ora = Dialect::Oracle;
        assert_eq!(ora.placeholder(1), ":1");
        assert_eq!(ora.placeholder(12), ":12");
        // Lower-case metadata names are Oracle's unquoted (upper-case) names.
        assert_eq!(ora.quote_ident("orders").unwrap(), r#""ORDERS""#);
        assert_eq!(ora.quote_ident("ORDERS").unwrap(), r#""ORDERS""#);
        assert_eq!(ora.quote_ident("select").unwrap(), r#""SELECT""#);
        assert_eq!(ora.quote_ident("MixedCase").unwrap(), r#""MixedCase""#);
        assert_eq!(
            ora.quote_qualified(Some("hr"), "employees").unwrap(),
            r#""HR"."EMPLOYEES""#
        );
        assert!(ora.quote_ident(&"x".repeat(128)).is_ok());
        assert!(ora.quote_ident(&"x".repeat(129)).is_err());
        for name in ["orders", "ap_invoices_all", "v1", "MixedCase", "a$b#c"] {
            assert_eq!(from_oracle_name(&oracle_name(name)), name);
        }
        assert_eq!(from_oracle_name("AP_SUPPLIERS"), "ap_suppliers");
        assert_eq!(from_oracle_name("lower"), "lower");
    }

    #[test]
    fn oracle_refuses_quotes_and_nul_in_identifiers() {
        let ora = Dialect::Oracle;
        for input in [r#"a"b"#, r#"x" or 1=1 --"#, r#"""#, "", "a\0b"] {
            assert!(ora.quote_ident(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn quoted_identifier_always_has_balanced_quotes() {
        for input in [r#"""#, r#""""#, r#"a""b"#, r#"" or 1=1 --"#] {
            let q = Dialect::Postgres.quote_ident(input).unwrap();
            let inner = &q[1..q.len() - 1];
            // Inside the outer quotes every quote is part of a doubled pair.
            assert!(
                inner.replace("\"\"", "").find('"').is_none(),
                "{input} -> {q}"
            );
        }
    }
}
