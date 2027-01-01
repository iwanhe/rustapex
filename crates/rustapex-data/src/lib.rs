//! RustAPEX data engine.
//!
//! Turns metadata (a region's table `source` and its items) plus the datasource catalogue into
//! safe SQL:
//!
//! - [`FormAccess`] — fetch / create / update / delete one record by primary key (E05-006).
//! - [`ReportAccess`] — paged, sorted, filtered rows for report regions over a table or a query
//!   source (E05-007, E06-009, #123).
//! - [`LovAccess`] — bounded, searchable table and query lists of values, cascading by parent
//!   items (E06-012, #122, #124).
//! - [`render_query`] / [`bind_values`] — query sources (schema 1.1) as dialect SQL with bound,
//!   typed parameters (E03-011, ADR-0022).
//! - [`RowRule`] — the rows a viewer may access; every plan above takes them (E07-012, ADR-0029).
//!
//! Safety rules (ADR-0008): identifiers come only from metadata that was verified against the
//! catalogue and are emitted through [`rustapex_db::Dialect::quote_ident`]; every value is a
//! bound parameter. Only allowlisted columns can be written, sorted or filtered.
//!
//! Every data change is audited **before** it is committed (ADR-0010): if the audit record
//! cannot be written, the change is rolled back.

mod coerce;
mod crud;
mod lov;
mod query;
mod report;
mod rows;
pub mod validate;

use async_trait::async_trait;
use rustapex_db::DatabaseError;
use serde::Serialize;

pub use coerce::{canonical_type, coerce_json, coerce_str, supported_type};
pub use crud::{
    Expected, FormAccess, GridChanges, GridDelete, GridError, GridRow, GridSaved, GridUpdate,
    Record,
};
pub use lov::{
    DEFAULT_LOV_ROWS, LovAccess, LovEntry, LovPage, LovScope, MAX_LOV_ROWS, MAX_LOV_SEARCH,
};
pub use query::{
    AppValue, ParamSource, RenderedQuery, bind_values, render_query, render_query_with,
};
pub use report::{
    Filter, FilterOp, MAX_SEARCH_LEN, ReportAccess, ReportPage, ReportRequest, SortSpec,
};
pub use rows::{RecordAccess, RowCondition, RowOperator, RowRule, RowScope, record_access};

/// Largest page a report may return.
pub const MAX_PAGE_SIZE: u32 = 1000;
/// Page size when metadata does not set one.
pub const DEFAULT_PAGE_SIZE: u32 = 25;

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    /// The request names a column or item that is not allowed for this operation.
    #[error("`{0}` is not allowed here")]
    NotAllowed(String),
    #[error("invalid value for `{column}`: {message}")]
    InvalidValue { column: String, message: String },
    #[error("record not found")]
    NotFound,
    /// The record changed since the caller read it (optimistic locking, FR-DATA-012); nothing
    /// was written. Names the changed items.
    #[error("the record was changed by someone else since it was read ({})", .0.join(", "))]
    Conflict(Vec<String>),
    /// The record is, or as written would be, outside the rows the viewer may change
    /// (E07-012, E07-015); nothing was saved and the attempt was audited.
    #[error(
        "you may not change this record, or it would be outside the rows you may access; nothing was saved"
    )]
    RowDenied,
    /// The metadata cannot be served against this table (no primary key, unknown column …).
    #[error("{0}")]
    Unsupported(String),
    #[error("audit record could not be written; the change was rolled back")]
    AuditFailed(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error(transparent)]
    Database(#[from] DatabaseError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DataOperation {
    Create,
    Update,
    Delete,
    /// The audited change could not be committed; it did not happen.
    CommitFailed,
    /// An update or delete was refused because the record changed since it was read; it did
    /// not happen. `old` is the record as it is now, `new` what the caller tried to write.
    Conflict,
    /// A write was refused because the record is, or would be, outside the rows the viewer may
    /// change (E07-015); it did not happen. `old` is the record as the viewer could read it,
    /// `new` what they tried to write.
    RowDenied,
}

/// One audited data change. `old`/`new` are plain JSON objects (column → value).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DataChange {
    pub operation: DataOperation,
    /// `schema.table`
    pub table: String,
    /// Primary key value as text.
    pub record_id: String,
    pub old: Option<serde_json::Value>,
    pub new: Option<serde_json::Value>,
}

/// Where data-change audit records go. The server writes them to the platform `audit_logs`.
#[async_trait]
pub trait AuditSink: Send + Sync {
    async fn record(
        &self,
        change: &DataChange,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;
}
