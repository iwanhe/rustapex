//! Query sources (schema 1.1) rendered to dialect SQL with positional parameters (E03-011).
//!
//! Both kinds of query become one parameterised statement ([`RenderedQuery`]):
//!
//! - **SQL** sources are validated again (single read-only SELECT, see
//!   [`rustapex_metadata::sql`]), normalised from the parsed statement (comments dropped) and
//!   their `:P10_ITEM` bind variables rewritten to positional placeholders — one per distinct
//!   name, shared by its occurrences, as APEX binds by name (ADR-0022).
//! - **Query builder** sources are rendered per adapter dialect: identifiers only through
//!   [`Dialect::quote_ident`], every operand — page item or constant — as a bound parameter.
//!
//! Nothing here executes SQL; the parameters say where each value comes from so the runtime
//! can bind them (ADR-0008, ADR-0015).

use rustapex_db::{Dialect, NamedQuery, Value};
use rustapex_metadata::model::{
    AggregateFunction, FilterOperator, Page, Query, QueryBuilder, QueryFilter, SqlDialect, SqlQuery,
};
use serde::Serialize;

use crate::DataError;
use crate::rows::RowRule;

/// Bind variables of row policies are named with this prefix; a statement may not use them.
const ROW_BIND_PREFIX: &str = "APP_ROW_POLICY_";

/// Where the value of one positional parameter comes from.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamSource {
    /// The current value of a page item (item name, e.g. `department`), or of a REST endpoint
    /// parameter (its name).
    Item(String),
    /// A constant from the metadata.
    Constant(Value),
    /// An application value (`:APP_USER`).
    App(AppValue),
}

/// Application values a query may bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppValue {
    /// The signed-in user's name; `null` for anonymous viewers.
    User,
}

/// One statement with positional placeholders; `params[i]` feeds placeholder `i + 1`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RenderedQuery {
    pub sql: String,
    pub params: Vec<ParamSource>,
}

/// Renders a query source of a region on `page` for an adapter speaking `dialect`. Every
/// reference to a table that `rules` limit reads only the rows they admit (E07-012); the
/// viewer's values become constant parameters, so the SQL text is the same for every viewer the
/// rules apply to.
pub fn render_query(
    dialect: Dialect,
    page: &Page,
    query: &Query,
    rules: &[RowRule],
) -> Result<RenderedQuery, DataError> {
    render_query_with(dialect, query, rules, &|bind| item_param(page, bind))
}

/// Renders a query whose bind variables `resolve` names: for a REST endpoint (E11-002) its
/// parameters, instead of page items. `resolve` gets the bind as written, without the colon.
pub fn render_query_with(
    dialect: Dialect,
    query: &Query,
    rules: &[RowRule],
    resolve: &dyn Fn(&str) -> Result<ParamSource, DataError>,
) -> Result<RenderedQuery, DataError> {
    match query {
        Query::Sql(sql) => render_sql(dialect, sql, rules, resolve),
        Query::QueryBuilder(builder) => render_builder(dialect, builder, rules, resolve),
    }
}

type Resolve<'a> = &'a dyn Fn(&str) -> Result<ParamSource, DataError>;

fn render_sql(
    dialect: Dialect,
    query: &SqlQuery,
    rules: &[RowRule],
    resolve: Resolve<'_>,
) -> Result<RenderedQuery, DataError> {
    let compatible = match (query.dialect, dialect) {
        (SqlDialect::Postgres, Dialect::Postgres) => true,
        (SqlDialect::Oracle, Dialect::Oracle) => true,
        (SqlDialect::Postgres, Dialect::Oracle) | (SqlDialect::Oracle, Dialect::Postgres) => false,
    };
    if !compatible {
        return Err(DataError::Unsupported(format!(
            "a `{:?}` statement cannot run on a `{dialect:?}` datasource",
            query.dialect
        )));
    }
    let mut row_values: Vec<Value> = Vec::new();
    let restrictions = rules
        .iter()
        .filter(|r| r.scope.reads())
        .map(|r| {
            r.restriction(dialect, |value| {
                row_values.push(value);
                format!(":{ROW_BIND_PREFIX}{}", row_values.len())
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let checked = rustapex_metadata::sql::restrict(query.dialect, &query.statement, &restrictions)
        .map_err(DataError::Unsupported)?;
    // `binds` are the names the author wrote.
    if let Some(name) = checked
        .binds
        .iter()
        .find(|b| b.starts_with(ROW_BIND_PREFIX))
    {
        return Err(DataError::Unsupported(format!(
            "bind variable `:{name}` is reserved for row policies"
        )));
    }
    let named = NamedQuery::parse(&checked.normalized)?;
    let source = |bind: &str| match bind
        .strip_prefix(ROW_BIND_PREFIX)
        .and_then(|n| n.parse::<usize>().ok())
        .and_then(|n| row_values.get(n.checked_sub(1)?))
    {
        Some(values) => Ok(ParamSource::Constant(values.clone())),
        None => resolve(bind),
    };
    if dialect.reuses_placeholders() {
        // One parameter per distinct bind name (APEX semantics, ADR-0022).
        Ok(RenderedQuery {
            sql: named.render_by_name(dialect),
            params: named
                .names()
                .iter()
                .map(|b| source(b))
                .collect::<Result<_, _>>()?,
        })
    } else {
        // Oracle binds each occurrence: a name used twice takes its value twice (ADR-0041).
        Ok(RenderedQuery {
            sql: named.render(dialect),
            params: named.occurrences().map(source).collect::<Result<_, _>>()?,
        })
    }
}

fn render_builder(
    dialect: Dialect,
    builder: &QueryBuilder,
    rules: &[RowRule],
    resolve: Resolve<'_>,
) -> Result<RenderedQuery, DataError> {
    let mut columns = builder
        .select
        .iter()
        .map(|c| dialect.quote_ident(c))
        .collect::<Result<Vec<_>, _>>()?;
    // Aggregates (schema 1.6, E06-011): functions from a closed list, identifiers quoted.
    for a in &builder.aggregates {
        let function = match a.function {
            AggregateFunction::Count => "count",
            AggregateFunction::Sum => "sum",
            AggregateFunction::Avg => "avg",
            AggregateFunction::Min => "min",
            AggregateFunction::Max => "max",
        };
        let argument = match (&a.column, a.function) {
            (Some(c), _) => dialect.quote_ident(c)?,
            (None, AggregateFunction::Count) => "*".to_owned(),
            (None, _) => {
                return Err(DataError::Unsupported(format!(
                    "aggregate `{}` needs a column",
                    a.alias
                )));
            }
        };
        columns.push(format!(
            "{function}({argument}) as {}",
            dialect.quote_ident(&a.alias)?
        ));
    }
    if columns.is_empty() {
        return Err(DataError::Unsupported(
            "a query builder selects at least one column or aggregate".to_owned(),
        ));
    }
    if builder.is_aggregate()
        && let Some(c) = builder
            .select
            .iter()
            .find(|c| !builder.group_by.contains(c))
    {
        return Err(DataError::Unsupported(format!(
            "column `{c}` is selected by an aggregate query but not grouped"
        )));
    }
    let select = columns.join(", ");
    let from = dialect.quote_qualified(builder.source.schema.as_deref(), &builder.source.table)?;
    let mut sql = format!("select {select} from {from}");
    let mut params = Vec::new();
    for (i, filter) in builder.filters.iter().enumerate() {
        sql.push_str(if i == 0 { " where " } else { " and " });
        sql.push_str(&condition(dialect, filter, &mut params, resolve)?);
    }
    let limits = rules
        .iter()
        .filter(|r| {
            r.scope.reads() && r.limits(builder.source.schema.as_deref(), &builder.source.table)
        })
        .flat_map(|r| &r.conditions);
    let mut first = builder.filters.is_empty();
    for c in limits {
        sql.push_str(if first { " where " } else { " and " });
        first = false;
        let condition = c.sql(dialect, None, |value| {
            params.push(ParamSource::Constant(value));
            dialect.placeholder(params.len())
        })?;
        sql.push_str(&condition);
    }
    if !builder.group_by.is_empty() {
        let group = builder
            .group_by
            .iter()
            .map(|c| dialect.quote_ident(c))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        sql.push_str(" group by ");
        sql.push_str(&group);
    }
    Ok(RenderedQuery { sql, params })
}

fn condition(
    dialect: Dialect,
    filter: &QueryFilter,
    params: &mut Vec<ParamSource>,
    resolve: Resolve<'_>,
) -> Result<String, DataError> {
    let column = dialect.quote_ident(&filter.column)?;
    let mut operand = || -> Result<String, DataError> {
        let param = match (&filter.bind, &filter.value) {
            (Some(bind), None) => resolve(bind)?,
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
        FilterOperator::Contains => dialect.contains_text(&column, &operand()?),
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
    if rustapex_metadata::is_application_bind(bind) {
        return Ok(ParamSource::App(AppValue::User));
    }
    page.item_for_bind(bind)
        .map(|item| ParamSource::Item(item.name.clone()))
        .ok_or_else(|| {
            DataError::Unsupported(format!(
                "bind variable `:{}` does not name an item on page {} (or :APP_USER)",
                bind.trim_start_matches(':').to_ascii_uppercase(),
                page.page_number
            ))
        })
}

/// Typed values for the parameters of `rendered`, in order. `param_types` are the
/// database's types for each placeholder (from describing the statement, ADR-0022);
/// `resolve` gives the current JSON value of an item or application parameter. Every value is
/// coerced to its parameter's type, so a value that does not fit is refused
/// ([`DataError::InvalidValue`]) instead of reaching the database as text.
pub fn bind_values(
    rendered: &RenderedQuery,
    param_types: &[String],
    mut resolve: impl FnMut(&ParamSource) -> serde_json::Value,
) -> Result<Vec<Value>, DataError> {
    if param_types.len() != rendered.params.len() {
        return Err(DataError::Unsupported(format!(
            "the statement has {} parameters but {} were described",
            rendered.params.len(),
            param_types.len()
        )));
    }
    rendered
        .params
        .iter()
        .zip(param_types)
        .map(|(source, data_type)| {
            let (name, json) = match source {
                ParamSource::Constant(v) => ("constant".to_owned(), v.to_json()),
                ParamSource::Item(item) => (item.clone(), resolve(source)),
                ParamSource::App(AppValue::User) => {
                    (rustapex_metadata::APP_USER_BIND.to_owned(), resolve(source))
                }
            };
            crate::coerce_json(&name, data_type, &json)
        })
        .collect()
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
