//! Row-level access (E07-012, ADR-0029): which rows of a table a viewer may read or write.
//!
//! The server turns an application's row policies and the viewer's values into [`RowRule`]s
//! and hands them to every plan of this crate. The plans take the rules as a required
//! argument, so no path to the data can forget them. A condition compares a column, as text,
//! with the viewer's values, bound as one JSON array parameter; without values nothing
//! matches.

use rustapex_db::{DatabaseAdapter, Dialect, QueryRequest, TableMetadata, Value};
use rustapex_metadata::sql::ROW_SOURCE;

pub use rustapex_metadata::model::RowOperator;

use crate::DataError;

/// The rows of one table a viewer may access: those where every condition holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowRule {
    /// `None`: every table of this name.
    pub schema: Option<String>,
    pub table: String,
    /// What the rule limits (E07-015).
    pub scope: RowScope,
    pub conditions: Vec<RowCondition>,
}

/// What a [`RowRule`] limits (E07-015, ADR-0047).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RowScope {
    /// Which rows can be read, and so changed.
    #[default]
    All,
    /// Which rows can be read; a viewer may change every row they can read.
    Read,
    /// Which of the rows a viewer can read they may create, change, delete or submit.
    Write,
}

impl RowScope {
    #[must_use]
    pub const fn reads(self) -> bool {
        matches!(self, Self::All | Self::Read)
    }

    #[must_use]
    pub const fn writes(self) -> bool {
        matches!(self, Self::All | Self::Write)
    }
}

/// A test on `column`: with [`RowOperator::In`], it equals one of `values` (compared as
/// text); with `NotIn`, it is not null and equals none of them. No values: no rows. The null
/// tests take no values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowCondition {
    pub column: String,
    pub operator: RowOperator,
    pub values: Vec<String>,
}

impl RowCondition {
    /// `column` equals one of `values`.
    #[must_use]
    pub fn equals(column: impl Into<String>, values: Vec<String>) -> Self {
        Self {
            column: column.into(),
            operator: RowOperator::In,
            values,
        }
    }

    /// SQL for the condition. `bind` receives the values as one JSON array parameter and
    /// returns its placeholder or bind variable; the null tests do not call it. The text does
    /// not depend on the values, so every limited viewer runs the same statement (ADR-0008).
    pub(crate) fn sql(
        &self,
        dialect: Dialect,
        qualifier: Option<&str>,
        mut bind: impl FnMut(Value) -> String,
    ) -> Result<String, DataError> {
        let column = dialect.quote_ident(&self.column)?;
        let column = qualifier.map_or(column.clone(), |q| format!("{q}.{column}"));
        let param = || Value::Text(serde_json::Value::from(self.values.clone()).to_string());
        Ok(match self.operator {
            RowOperator::In => dialect.in_json_text_array(&column, &bind(param())),
            RowOperator::NotIn => dialect.not_in_json_text_array(&column, &bind(param())),
            RowOperator::IsNull => format!("{column} is null"),
            RowOperator::IsNotNull => format!("{column} is not null"),
        })
    }
}

impl RowRule {
    /// Whether the rule limits `table` of `schema`; an unknown schema counts as a match.
    pub(crate) fn limits(&self, schema: Option<&str>, table: &str) -> bool {
        self.table == table
            && match (self.schema.as_deref(), schema) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }
    }

    pub(crate) fn restriction(
        &self,
        dialect: Dialect,
        mut bind: impl FnMut(Value) -> String,
    ) -> Result<rustapex_metadata::sql::Restriction, DataError> {
        Ok(rustapex_metadata::sql::Restriction {
            schema: self.schema.clone(),
            table: self.table.clone(),
            predicates: self
                .conditions
                .iter()
                .map(|c| c.sql(dialect, Some(ROW_SOURCE), &mut bind))
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The conditions that apply to one described table.
#[derive(Debug, Clone, Default)]
pub(crate) struct RowFilter {
    conditions: Vec<RowCondition>,
}

impl RowFilter {
    /// The rules that limit reading `table`. A rule over a column the table does not have is
    /// an error, never an open door.
    pub(crate) fn new(rules: &[RowRule], table: &TableMetadata) -> Result<Self, DataError> {
        Self::scoped(rules, table, |s| s.reads())
    }

    /// The rules that limit only writing `table`: what a write checks on top of [`new`].
    ///
    /// [`new`]: Self::new
    pub(crate) fn writes_only(rules: &[RowRule], table: &TableMetadata) -> Result<Self, DataError> {
        Self::scoped(rules, table, |s| s == RowScope::Write)
    }

    fn scoped(
        rules: &[RowRule],
        table: &TableMetadata,
        wanted: impl Fn(RowScope) -> bool,
    ) -> Result<Self, DataError> {
        let conditions: Vec<RowCondition> = rules
            .iter()
            .filter(|r| wanted(r.scope) && r.limits(Some(&table.schema), &table.name))
            .flat_map(|r| r.conditions.iter().cloned())
            .collect();
        for c in &conditions {
            if !table.columns.iter().any(|t| t.name == c.column) {
                return Err(DataError::Unsupported(format!(
                    "the row policy on `{}.{}` names column `{}`, which does not exist",
                    table.schema, table.name, c.column
                )));
            }
        }
        Ok(Self { conditions })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.conditions.is_empty()
    }

    /// The conditions as SQL, their parameters appended to `params`.
    pub(crate) fn parts(
        &self,
        dialect: Dialect,
        params: &mut Vec<Value>,
    ) -> Result<Vec<String>, DataError> {
        self.conditions
            .iter()
            .map(|c| {
                c.sql(dialect, None, |value| {
                    params.push(value);
                    dialect.placeholder(params.len())
                })
            })
            .collect()
    }

    /// ` and <conditions>`, or nothing when the table is not limited.
    pub(crate) fn and(
        &self,
        dialect: Dialect,
        params: &mut Vec<Value>,
    ) -> Result<String, DataError> {
        Ok(self
            .parts(dialect, params)?
            .iter()
            .map(|p| format!(" and {p}"))
            .collect())
    }
}

/// What a viewer may do with one record (E07-015).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordAccess {
    /// Outside their rows, or missing: *not found*.
    Hidden,
    /// They may read it but not change it: a change is refused with 403.
    ReadOnly,
    Writable,
}

/// What `rules` let the viewer do with the row of `table` whose `primary_key` is `key` (as
/// text): a row that does not exist is [`RecordAccess::Hidden`] too, unless nothing limits the
/// table: then the answer is `Writable` without a query.
pub async fn record_access(
    db: &dyn DatabaseAdapter,
    table: &TableMetadata,
    primary_key: &str,
    key: &str,
    rules: &[RowRule],
) -> Result<RecordAccess, DataError> {
    let reads = RowFilter::new(rules, table)?;
    let writes = RowFilter::writes_only(rules, table)?;
    if reads.is_empty() && writes.is_empty() {
        return Ok(RecordAccess::Writable);
    }
    let dialect = db.dialect();
    let pk = table
        .columns
        .iter()
        .find(|c| c.name == primary_key)
        .ok_or_else(|| {
            DataError::Unsupported(format!("primary key `{primary_key}` does not exist"))
        })?;
    // Parameters in the order their placeholders appear.
    let mut params = Vec::new();
    let writable = writes.parts(dialect, &mut params)?;
    let writable = if writable.is_empty() {
        "'w'".to_owned()
    } else {
        format!("case when {} then 'w' else 'r' end", writable.join(" and "))
    };
    params.push(crate::coerce_str(&pk.name, &pk.data_type, key)?);
    let sql = format!(
        "select {writable} from {} where {} = {}{}",
        dialect.quote_qualified(Some(&table.schema), &table.name)?,
        dialect.quote_ident(&pk.name)?,
        dialect.placeholder(params.len()),
        reads.and(dialect, &mut params)?
    );
    let found = db
        .query(QueryRequest::new(sql, params).with_max_rows(1))
        .await?;
    Ok(match found.rows.first().and_then(|r| r.first()) {
        None => RecordAccess::Hidden,
        Some(Value::Text(t)) if t == "w" => RecordAccess::Writable,
        Some(_) => RecordAccess::ReadOnly,
    })
}
