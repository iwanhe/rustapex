//! Table-based lists of values for select and LOV items (E06-012).
//!
//! `lov: {datasource, table, value_column, label_column}` reads `value_column` and
//! `label_column` of `table`. Both columns are verified against the catalogue; the label is
//! read as text. Lists are bounded ([`MAX_LOV_ROWS`]) and ordered by label, then value; a
//! search matches the label case-insensitively. [`LovAccess::lookup`] checks one value, which
//! is how a submitted value is verified to be in the list.

use rustapex_db::{DatabaseAdapter, Dialect, QueryRequest, TableMetadata, Value};
use serde::Serialize;

use crate::DataError;
use crate::report::escape_like;

/// Largest number of entries one LOV request returns.
pub const MAX_LOV_ROWS: u32 = 500;
/// Entries returned when the caller does not ask for a number.
pub const DEFAULT_LOV_ROWS: u32 = 100;
/// Longest search text accepted (characters).
pub const MAX_LOV_SEARCH: usize = 200;

/// One entry: the stored value and its display label.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LovEntry {
    pub value: serde_json::Value,
    pub label: String,
}

/// A bounded slice of a list of values.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LovPage {
    pub entries: Vec<LovEntry>,
    /// More entries match than were returned (narrow the search).
    pub has_more: bool,
}

#[derive(Debug, Clone)]
struct Col {
    name: String,
    data_type: String,
    quoted: String,
}

/// Query plan for one table LOV.
#[derive(Debug, Clone)]
pub struct LovAccess {
    dialect: Dialect,
    table_sql: String,
    value: Col,
    label: Col,
}

impl LovAccess {
    /// Plans a LOV over `table`, refusing columns the catalogue does not know.
    pub fn new(
        dialect: Dialect,
        table: &TableMetadata,
        value_column: &str,
        label_column: &str,
    ) -> Result<Self, DataError> {
        let column = |name: &str| -> Result<Col, DataError> {
            let meta = table
                .columns
                .iter()
                .find(|c| c.name == name)
                .ok_or_else(|| {
                    DataError::Unsupported(format!(
                        "column `{name}` does not exist in `{}.{}`",
                        table.schema, table.name
                    ))
                })?;
            Ok(Col {
                name: meta.name.clone(),
                data_type: meta.data_type.clone(),
                quoted: dialect.quote_ident(&meta.name)?,
            })
        };
        Ok(Self {
            dialect,
            table_sql: dialect.quote_qualified(Some(&table.schema), &table.name)?,
            value: column(value_column)?,
            label: column(label_column)?,
        })
    }

    /// Up to `limit` entries (capped at [`MAX_LOV_ROWS`]) whose label contains `search`.
    /// Rows with a null value are never listed.
    pub async fn fetch(
        &self,
        db: &dyn DatabaseAdapter,
        search: Option<&str>,
        limit: u32,
    ) -> Result<LovPage, DataError> {
        let limit = limit.clamp(1, MAX_LOV_ROWS);
        let mut params = Vec::new();
        let mut filter = String::new();
        if let Some(search) = search.map(str::trim).filter(|s| !s.is_empty()) {
            if search.chars().count() > MAX_LOV_SEARCH {
                return Err(DataError::InvalidValue {
                    column: self.label.name.clone(),
                    message: format!("search text is longer than {MAX_LOV_SEARCH} characters"),
                });
            }
            params.push(Value::Text(format!("%{}%", escape_like(search))));
            filter = format!(
                " and {}::text ilike {} escape '\\'",
                self.label.quoted,
                self.dialect.placeholder(params.len())
            );
        }
        params.push(Value::Int(i64::from(limit) + 1));
        let sql = format!(
            "select {v}, {l}::text from {t} where {v} is not null{filter} order by {l} asc, {v} asc limit {n}",
            v = self.value.quoted,
            l = self.label.quoted,
            t = self.table_sql,
            n = self.dialect.placeholder(params.len()),
        );
        let result = db.query(QueryRequest::new(sql, params)).await?;
        let mut entries: Vec<LovEntry> = result.rows.into_iter().map(entry).collect();
        let has_more = entries.len() > limit as usize;
        entries.truncate(limit as usize);
        Ok(LovPage { entries, has_more })
    }

    /// The entry whose value equals `value`, if the list has one. A value that does not fit
    /// the value column's type, and `null`, are not in the list.
    pub async fn lookup(
        &self,
        db: &dyn DatabaseAdapter,
        value: &serde_json::Value,
    ) -> Result<Option<LovEntry>, DataError> {
        let typed = match crate::coerce_json(&self.value.name, &self.value.data_type, value) {
            Ok(Value::Null) | Err(DataError::InvalidValue { .. }) => return Ok(None),
            Ok(v) => v,
            Err(other) => return Err(other),
        };
        let sql = format!(
            "select {v}, {l}::text from {t} where {v} = {p}",
            v = self.value.quoted,
            l = self.label.quoted,
            t = self.table_sql,
            p = self.dialect.placeholder(1),
        );
        let result = db
            .query(QueryRequest::new(sql, vec![typed]).with_max_rows(1))
            .await?;
        Ok(result.rows.into_iter().next().map(entry))
    }
}

fn entry(row: Vec<Value>) -> LovEntry {
    let mut it = row.into_iter();
    let value = it.next().map_or(serde_json::Value::Null, |v| v.to_json());
    let label = match it.next() {
        Some(Value::Text(s)) => s,
        _ => match &value {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        },
    };
    LovEntry { value, label }
}
