//! Query sources (schema 1.1) rendered to dialect SQL with positional parameters (E03-011).
//!
//! Both kinds of query become one parameterised statement ([`RenderedQuery`]):
//!
//! - **SQL** sources are validated again (single read-only SELECT, see
//!   [`rustapex_metadata::sql`]), normalised from the parsed statement (comments dropped) and
//!   their `:P10_ITEM` bind variables rewritten to positional placeholders.
//! - **Query builder** sources are rendered per adapter dialect: identifiers only through
//!   [`Dialect::quote_ident`], every operand — page item or constant — as a bound parameter.
//!
//! Nothing here executes SQL; the parameters say where each value comes from so the runtime
//! can bind them (ADR-0008, ADR-0015).

use rustapex_db::{Dialect, NamedQuery, Value};
use rustapex_metadata::model::{
    FilterOperator, Page, Query, QueryBuilder, QueryFilter, SqlDialect, SqlQuery,
};
use serde::Serialize;

use crate::DataError;

/// Where the value of one positional parameter comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamSource {
    /// The current value of a page item (item name, e.g. `department`).
    Item(String),
    /// A constant from the metadata.
    Constant(Value),
}

/// One statement with positional placeholders; `params[i]` feeds placeholder `i + 1`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RenderedQuery {
    pub sql: String,
    pub params: Vec<ParamSource>,
}

/// Renders a query source of a region on `page` for an adapter speaking `dialect`.
pub fn render_query(
    dialect: Dialect,
    page: &Page,
    query: &Query,
) -> Result<RenderedQuery, DataError> {
    match query {
        Query::Sql(sql) => render_sql(dialect, page, sql),
        Query::QueryBuilder(builder) => render_builder(dialect, page, builder),
    }
}

fn render_sql(dialect: Dialect, page: &Page, query: &SqlQuery) -> Result<RenderedQuery, DataError> {
    let compatible = match (query.dialect, dialect) {
        (SqlDialect::Postgres, Dialect::Postgres) => true,
    };
    if !compatible {
        return Err(DataError::Unsupported(format!(
            "a `{:?}` statement cannot run on a `{dialect:?}` datasource",
            query.dialect
        )));
    }
    let checked = rustapex_metadata::sql::check(query.dialect, &query.statement)
        .map_err(DataError::Unsupported)?;
    let named = NamedQuery::parse(&checked.normalized)?;
    let params = named
        .occurrences()
        .map(|bind| item_param(page, bind))
        .collect::<Result<_, _>>()?;
    Ok(RenderedQuery {
        sql: named.render(dialect),
        params,
    })
}

fn render_builder(
    dialect: Dialect,
    page: &Page,
    builder: &QueryBuilder,
) -> Result<RenderedQuery, DataError> {
    let select = builder
        .select
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    let from = dialect.quote_qualified(builder.source.schema.as_deref(), &builder.source.table)?;
    let mut sql = format!("select {select} from {from}");
    let mut params = Vec::new();
    for (i, filter) in builder.filters.iter().enumerate() {
        sql.push_str(if i == 0 { " where " } else { " and " });
        sql.push_str(&condition(dialect, page, filter, &mut params)?);
    }
    Ok(RenderedQuery { sql, params })
}

fn condition(
    dialect: Dialect,
    page: &Page,
    filter: &QueryFilter,
    params: &mut Vec<ParamSource>,
) -> Result<String, DataError> {
    let column = dialect.quote_ident(&filter.column)?;
    let mut operand = || -> Result<String, DataError> {
        let param = match (&filter.bind, &filter.value) {
            (Some(bind), None) => item_param(page, bind)?,
            (None, Some(value)) => ParamSource::Constant(constant(&filter.column, value)?),
            _ => {
                return Err(DataError::Unsupported(format!(
                    "filter on `{}` needs exactly one of `bind` or `value`",
                    filter.column
                )));
            }
        };
        params.push(param);
        Ok(dialect.placeholder(params.len()))
    };
    let comparison = |op: &str, p: String| format!("{column} {op} {p}");
    Ok(match filter.operator {
        FilterOperator::Equals => comparison("=", operand()?),
        FilterOperator::NotEquals => comparison("<>", operand()?),
        FilterOperator::GreaterThan => comparison(">", operand()?),
        FilterOperator::GreaterThanOrEqual => comparison(">=", operand()?),
        FilterOperator::LessThan => comparison("<", operand()?),
        FilterOperator::LessThanOrEqual => comparison("<=", operand()?),
        // Literal substring match: no LIKE wildcards to escape in the operand.
        FilterOperator::Contains => match dialect {
            Dialect::Postgres => format!(
                "strpos(lower({column}::text), lower({}::text)) > 0",
                operand()?
            ),
        },
        FilterOperator::IsNull if filter.bind.is_none() && filter.value.is_none() => {
            format!("{column} is null")
        }
        FilterOperator::IsNotNull if filter.bind.is_none() && filter.value.is_none() => {
            format!("{column} is not null")
        }
        FilterOperator::IsNull | FilterOperator::IsNotNull => {
            return Err(DataError::Unsupported(format!(
                "filter on `{}` takes no operand",
                filter.column
            )));
        }
    })
}

fn item_param(page: &Page, bind: &str) -> Result<ParamSource, DataError> {
    page.item_for_bind(bind)
        .map(|item| ParamSource::Item(item.name.clone()))
        .ok_or_else(|| {
            DataError::Unsupported(format!(
                "bind variable `:{}` does not name an item on page {}",
                bind.trim_start_matches(':').to_ascii_uppercase(),
                page.page_number
            ))
        })
}

/// A metadata constant as a typed value: whole numbers → integer, other numbers → exact
/// decimal, booleans and text as they are.
fn constant(column: &str, value: &serde_json::Value) -> Result<Value, DataError> {
    use serde_json::Value as J;
    Ok(match value {
        J::Bool(b) => Value::Bool(*b),
        J::String(s) => Value::Text(s.clone()),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Decimal(
                rust_decimal::Decimal::from_scientific(&n.to_string())
                    .or_else(|_| n.to_string().parse())
                    .map_err(|_| DataError::InvalidValue {
                        column: column.to_owned(),
                        message: format!("`{n}` is not a supported number"),
                    })?,
            ),
        },
        _ => {
            return Err(DataError::InvalidValue {
                column: column.to_owned(),
                message: "a constant must be text, a number or a boolean".to_owned(),
            });
        }
    })
}
