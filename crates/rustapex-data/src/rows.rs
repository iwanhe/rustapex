//! Row-level access (E07-012, ADR-0029): which rows of a table a viewer may read or write.
//!
//! The server turns an application's row policies and the viewer's values into [`RowRule`]s
//! and hands them to every plan of this crate. The plans take the rules as a required
//! argument, so no path to the data can forget them. A condition compares a column, as text,
//! with the viewer's values, bound as one JSON array parameter; without values nothing
//! matches.

use rustapex_db::{DatabaseAdapter, Dialect, QueryRequest, TableMetadata, Value};
use rustapex_metadata::sql::ROW_SOURCE;

use crate::DataError;

/// The rows of one table a viewer may access: those where every condition holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowRule {
    /// `None`: every table of this name.
    pub schema: Option<String>,
    pub table: String,
    pub conditions: Vec<RowCondition>,
}

/// `column` equals one of `values` (compared as text). No values: no rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowCondition {
    pub column: String,
    pub values: Vec<String>,
}

impl RowCondition {
    /// The bound parameter: the values as a JSON array.
    pub(crate) fn param(&self) -> Value {
        Value::Text(serde_json::Value::from(self.values.clone()).to_string())
    }

    /// SQL for the condition; `param` is its placeholder or bind variable.
    pub(crate) fn sql(
        &self,
        dialect: Dialect,
        qualifier: Option<&str>,
        param: &str,
    ) -> Result<String, DataError> {
        let column = dialect.quote_ident(&self.column)?;
        let column = qualifier.map_or(column.clone(), |q| format!("{q}.{column}"));
        Ok(match dialect {
            Dialect::Postgres => format!(
                "{column}::text = any (array(select jsonb_array_elements_text({param}::text::jsonb)))"
            ),
            Dialect::Oracle => return Err(crate::query::oracle_not_yet()),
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
        mut bind: impl FnMut(&RowCondition) -> String,
    ) -> Result<rustapex_metadata::sql::Restriction, DataError> {
        Ok(rustapex_metadata::sql::Restriction {
            schema: self.schema.clone(),
            table: self.table.clone(),
            predicates: self
                .conditions
                .iter()
                .map(|c| {
                    let bind = bind(c);
                    c.sql(dialect, Some(ROW_SOURCE), &bind)
                })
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
    /// The rules that limit `table`. A rule over a column the table does not have is an
    /// error, never an open door.
    pub(crate) fn new(rules: &[RowRule], table: &TableMetadata) -> Result<Self, DataError> {
        let conditions: Vec<RowCondition> = rules
            .iter()
            .filter(|r| r.limits(Some(&table.schema), &table.name))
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
                params.push(c.param());
                c.sql(dialect, None, &dialect.placeholder(params.len()))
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

/// Whether `rules` let the viewer access the row of `table` whose `primary_key` is `key`
/// (as text). A row that does not exist is not accessible either, unless nothing limits the
/// table: then the answer is `true` without a query.
pub async fn row_accessible(
    db: &dyn DatabaseAdapter,
    table: &TableMetadata,
    primary_key: &str,
    key: &str,
    rules: &[RowRule],
) -> Result<bool, DataError> {
    let filter = RowFilter::new(rules, table)?;
    if filter.is_empty() {
        return Ok(true);
    }
    let dialect = db.dialect();
    let pk = table
        .columns
        .iter()
        .find(|c| c.name == primary_key)
        .ok_or_else(|| {
            DataError::Unsupported(format!("primary key `{primary_key}` does not exist"))
        })?;
    let mut params = vec![crate::coerce_str(&pk.name, &pk.data_type, key)?];
    let sql = format!(
        "select 1 from {} where {} = {}{}",
        dialect.quote_qualified(Some(&table.schema), &table.name)?,
        dialect.quote_ident(&pk.name)?,
        dialect.placeholder(1),
        filter.and(dialect, &mut params)?
    );
    let found = db
        .query(QueryRequest::new(sql, params).with_max_rows(1))
        .await?;
    Ok(!found.rows.is_empty())
}
