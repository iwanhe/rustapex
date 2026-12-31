//! Lists of values for select and LOV items (E06-012, #122, #124).
//!
//! - **Table lists** `lov: {datasource, table, value_column, label_column}` read
//!   `value_column` and `label_column` of `table`; both are verified against the catalogue.
//!   A cascading list (`parents: [{item, column}]`) only holds rows whose `column` equals the
//!   parent item's current value; while a parent has no value the list is empty.
//! - **Query lists** `lov: {datasource, query}` read a query source (schema 1.1): its first
//!   column is the label, its second the value. The statement is wrapped as
//!   `(<query>) as q(label, value)`, so the database's own column names never reach the SQL.
//!
//! Labels are read as text. Lists are bounded ([`MAX_LOV_ROWS`]) and ordered by label, then
//! value; a search matches the label case-insensitively. [`LovAccess::lookup`] checks one value,
//! which is how a submitted value is verified to be in the list. Every value — query
//! parameters, parent values, search text, the looked-up value — is a bound parameter.

use rustapex_db::{DatabaseAdapter, DescribedColumn, Dialect, QueryRequest, TableMetadata, Value};
use serde::Serialize;

use crate::DataError;
use crate::report::escape_like;
use crate::rows::{RowFilter, RowRule};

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

/// Where a list's rows are filtered from: the values of its query's parameters and of its
/// parents, in the order the metadata declares them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LovScope {
    /// Typed values for a query list's parameters ([`crate::bind_values`]).
    pub query_params: Vec<Value>,
    /// Current values of a cascading table list's parent items (JSON, coerced here).
    pub parents: Vec<serde_json::Value>,
}

/// Query plan for one table or query list.
#[derive(Debug, Clone)]
pub struct LovAccess {
    dialect: Dialect,
    from_sql: String,
    query_params: usize,
    value: Col,
    label: Col,
    parents: Vec<Col>,
    /// Rows the viewer may access (E07-012). A query list is limited when it is rendered.
    rows: RowFilter,
}

impl LovAccess {
    /// Plans a table list over `table`, refusing columns the catalogue does not know.
    pub fn new(
        dialect: Dialect,
        table: &TableMetadata,
        value_column: &str,
        label_column: &str,
    ) -> Result<Self, DataError> {
        Self::table(dialect, table, value_column, label_column, &[], &[])
    }

    /// Plans a (cascading) table list: `parent_columns` are the columns that must equal the
    /// parents' values, in order. Only rows `rules` admit are listed.
    pub fn table(
        dialect: Dialect,
        table: &TableMetadata,
        value_column: &str,
        label_column: &str,
        parent_columns: &[String],
        rules: &[RowRule],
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
            from_sql: dialect.quote_qualified(Some(&table.schema), &table.name)?,
            query_params: 0,
            value: column(value_column)?,
            label: column(label_column)?,
            parents: parent_columns
                .iter()
                .map(|c| column(c))
                .collect::<Result<_, _>>()?,
            rows: RowFilter::new(rules, table)?,
        })
    }

    /// Plans a query list. `rendered_sql` is the query rendered for this dialect
    /// ([`crate::render_query`]) with `param_count` parameters; `columns` are its output
    /// columns as the database describes them: exactly two, the label and then the value.
    pub fn for_query(
        dialect: Dialect,
        rendered_sql: &str,
        param_count: usize,
        columns: &[DescribedColumn],
    ) -> Result<Self, DataError> {
        let [label, value] = columns else {
            return Err(DataError::Unsupported(format!(
                "a list of values query must select exactly two columns (the label, then the value); it selects {}",
                columns.len()
            )));
        };
        let col = |name: &str, described: &DescribedColumn| -> Result<Col, DataError> {
            Ok(Col {
                name: described.name.clone(),
                data_type: described.data_type.clone(),
                quoted: format!("q.{}", dialect.quote_ident(name)?),
            })
        };
        let from_sql = match dialect {
            Dialect::Postgres => format!(
                "({rendered_sql}) as q({}, {})",
                dialect.quote_ident("label")?,
                dialect.quote_ident("value")?
            ),
            // Oracle has no column alias list: rename the two columns in a wrapping query.
            Dialect::Oracle => format!(
                "(select q0.{} {}, q0.{} {} from ({rendered_sql}) q0) q",
                dialect.quote_ident(&label.name)?,
                dialect.quote_ident("label")?,
                dialect.quote_ident(&value.name)?,
                dialect.quote_ident("value")?
            ),
        };
        Ok(Self {
            dialect,
            from_sql,
            query_params: param_count,
            value: col("value", value)?,
            label: col("label", label)?,
            parents: Vec::new(),
            rows: RowFilter::default(),
        })
    }

    /// The database type of the list's values.
    #[must_use]
    pub fn value_type(&self) -> &str {
        &self.value.data_type
    }

    /// Bound parameters and conditions for `scope`; `None` when the scope admits no rows
    /// (a parent without a value, or with a value that cannot be in the column).
    fn scope_sql(
        &self,
        scope: &LovScope,
        params: &mut Vec<Value>,
    ) -> Result<Option<String>, DataError> {
        if scope.query_params.len() != self.query_params
            || scope.parents.len() != self.parents.len()
        {
            return Err(DataError::Unsupported(format!(
                "the list needs {} query and {} parent values, {} and {} were given",
                self.query_params,
                self.parents.len(),
                scope.query_params.len(),
                scope.parents.len()
            )));
        }
        params.extend(scope.query_params.iter().cloned());
        let mut sql = format!("{} is not null", self.value.quoted);
        for (col, value) in self.parents.iter().zip(&scope.parents) {
            let typed = match crate::coerce_json(&col.name, &col.data_type, value) {
                Ok(Value::Null) | Err(DataError::InvalidValue { .. }) => return Ok(None),
                Ok(v) => v,
                Err(other) => return Err(other),
            };
            params.push(typed);
            sql.push_str(&format!(
                " and {} = {}",
                col.quoted,
                self.dialect.placeholder(params.len())
            ));
        }
        sql.push_str(&self.rows.and(self.dialect, params)?);
        Ok(Some(sql))
    }

    /// Up to `limit` entries (capped at [`MAX_LOV_ROWS`]) whose label contains `search`.
    /// Rows with a null value are never listed.
    pub async fn fetch(
        &self,
        db: &dyn DatabaseAdapter,
        scope: &LovScope,
        search: Option<&str>,
        limit: u32,
    ) -> Result<LovPage, DataError> {
        let limit = limit.clamp(1, MAX_LOV_ROWS);
        let search = search.map(str::trim).filter(|s| !s.is_empty());
        if search.is_some_and(|s| s.chars().count() > MAX_LOV_SEARCH) {
            return Err(DataError::InvalidValue {
                column: self.label.name.clone(),
                message: format!("search text is longer than {MAX_LOV_SEARCH} characters"),
            });
        }
        let mut params = Vec::new();
        let Some(mut filter) = self.scope_sql(scope, &mut params)? else {
            return Ok(LovPage {
                entries: Vec::new(),
                has_more: false,
            });
        };
        if let Some(search) = search {
            params.push(Value::Text(format!("%{}%", escape_like(search))));
            filter.push_str(" and ");
            filter.push_str(
                &self
                    .dialect
                    .like_text(&self.label.quoted, &self.dialect.placeholder(params.len())),
            );
        }
        params.push(Value::Int(i64::from(limit) + 1));
        let sql = format!(
            "select {v}, {lt} from {t} where {filter} order by {l} asc, {v} asc {limit}",
            v = self.value.quoted,
            l = self.label.quoted,
            lt = self.dialect.as_text(&self.label.quoted),
            t = self.from_sql,
            limit = self.dialect.limit(&self.dialect.placeholder(params.len())),
        );
        let result = db.query(QueryRequest::new(sql, params)).await?;
        let mut entries: Vec<LovEntry> = result.rows.into_iter().map(entry).collect();
        let has_more = entries.len() > limit as usize;
        entries.truncate(limit as usize);
        Ok(LovPage { entries, has_more })
    }

    /// The entry whose value equals `value`, if the list (within `scope`) has one. A value
    /// that does not fit the value column's type, and `null`, are not in the list.
    pub async fn lookup(
        &self,
        db: &dyn DatabaseAdapter,
        scope: &LovScope,
        value: &serde_json::Value,
    ) -> Result<Option<LovEntry>, DataError> {
        let typed = match crate::coerce_json(&self.value.name, &self.value.data_type, value) {
            Ok(Value::Null) | Err(DataError::InvalidValue { .. }) => return Ok(None),
            Ok(v) => v,
            Err(other) => return Err(other),
        };
        let mut params = Vec::new();
        let Some(filter) = self.scope_sql(scope, &mut params)? else {
            return Ok(None);
        };
        params.push(typed);
        let sql = format!(
            "select {v}, {lt} from {t} where {filter} and {v} = {p} order by {l} asc {limit}",
            v = self.value.quoted,
            l = self.label.quoted,
            lt = self.dialect.as_text(&self.label.quoted),
            t = self.from_sql,
            p = self.dialect.placeholder(params.len()),
            limit = self.dialect.limit("1"),
        );
        let result = db
            .query(QueryRequest::new(sql, params).with_max_rows(1))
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
