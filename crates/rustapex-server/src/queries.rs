//! Query sources and query lists of values at run time (#123, #124, ADR-0022).
//!
//! A query from the metadata is rendered for its datasource's dialect
//! ([`rustapex_data::render_query`]) and *described* by the datasource — prepared, never
//! executed — which gives its output columns and the type of every parameter. Publish uses the
//! description to verify the query ([`crate::catalog::verify`]); the runtime uses it to plan the
//! report or list and to coerce each bound value to its parameter's type.
//!
//! Parameter values come from the page: item values ([`page_values`]) and `:APP_USER`, the
//! signed-in user's name. Nothing from a request is ever written into the SQL.

use std::collections::BTreeMap;
use std::sync::Arc;

use rustapex_data::{
    AppValue, DataError, ParamSource, RenderedQuery, RowRule, bind_values, render_query,
    render_query_with,
};
use rustapex_db::{DatabaseAdapter, QueryDescription, Value};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Page, Query, RestEndpoint};
use serde_json::Value as Json;

use crate::datasources::{CatalogError, DatasourceRegistry};

/// A query rendered for its datasource and described by it.
#[derive(Clone)]
pub struct PlannedQuery {
    pub rendered: RenderedQuery,
    pub described: Arc<QueryDescription>,
    pub db: Arc<dyn DatabaseAdapter>,
}

/// Why a query could not be planned.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("unknown datasource `{0}`")]
    UnknownDatasource(String),
    /// The metadata cannot be rendered (unknown bind, wrong dialect …).
    #[error("{0}")]
    Render(#[source] rustapex_data::DataError),
    /// The datasource refused or could not describe the statement.
    #[error(transparent)]
    Describe(#[from] CatalogError),
}

/// What the bind variables of a query name: items of a page, or the parameters of a REST
/// endpoint (E11-002). Either may also bind `:APP_USER`.
#[derive(Debug, Clone, Copy)]
pub enum Binds<'a> {
    Page(&'a Page),
    Endpoint(&'a RestEndpoint),
}

/// Renders `query` (of a region or item on `page`), limited to the rows `rules` admit, and
/// describes it on `datasource`.
pub async fn plan(
    registry: &DatasourceRegistry,
    def: &ApplicationDefinition,
    page: &Page,
    datasource: &str,
    query: &Query,
    rules: &[RowRule],
) -> Result<PlannedQuery, PlanError> {
    plan_for(registry, def, Binds::Page(page), datasource, query, rules).await
}

/// [`plan`] for a query whose binds name page items or endpoint parameters.
pub async fn plan_for(
    registry: &DatasourceRegistry,
    def: &ApplicationDefinition,
    binds: Binds<'_>,
    datasource: &str,
    query: &Query,
    rules: &[RowRule],
) -> Result<PlannedQuery, PlanError> {
    let ds = def
        .datasources
        .get(datasource)
        .ok_or_else(|| PlanError::UnknownDatasource(datasource.to_owned()))?;
    let db = registry.adapter(ds).map_err(CatalogError::from)?;
    let rendered = match binds {
        Binds::Page(page) => render_query(db.dialect(), page, query, rules),
        Binds::Endpoint(endpoint) => render_query_with(db.dialect(), query, rules, &|bind| {
            endpoint_param(endpoint, bind)
        }),
    }
    .map_err(PlanError::Render)?;
    let described = registry.describe_query(ds, &rendered.sql).await?;
    Ok(PlannedQuery {
        rendered,
        described,
        db,
    })
}

/// An endpoint's bind variable: one of its parameters (by name), or `:APP_USER`.
fn endpoint_param(endpoint: &RestEndpoint, bind: &str) -> Result<ParamSource, DataError> {
    if rustapex_metadata::is_application_bind(bind) {
        return Ok(ParamSource::App(AppValue::User));
    }
    endpoint
        .parameter_for_bind(bind)
        .map(|p| ParamSource::Item(p.name.clone()))
        .ok_or_else(|| {
            DataError::Unsupported(format!(
                "bind variable `:{}` does not name a parameter of endpoint `{}` (or :APP_USER)",
                bind.trim_start_matches(':').to_ascii_lowercase(),
                endpoint.name
            ))
        })
}

impl PlannedQuery {
    /// Typed values for the query's parameters from the page's item `values` and the
    /// signed-in user (`None` for anonymous viewers, bound as `null`).
    pub fn bind(
        &self,
        values: &BTreeMap<String, Json>,
        user: Option<&str>,
    ) -> Result<Vec<Value>, rustapex_data::DataError> {
        bind_values(
            &self.rendered,
            &self.described.params,
            |source| match source {
                ParamSource::Item(name) => values.get(name).cloned().unwrap_or(Json::Null),
                ParamSource::App(AppValue::User) => {
                    user.map_or(Json::Null, |u| Json::String(u.to_owned()))
                }
                ParamSource::Constant(v) => v.to_json(),
            },
        )
    }

    /// Parameter types the runtime cannot coerce values for, with their position (1-based).
    pub fn unsupported_params(&self) -> Vec<(usize, &str)> {
        self.described
            .params
            .iter()
            .enumerate()
            .filter(|(_, t)| !rustapex_data::supported_type(t))
            .map(|(i, t)| (i + 1, t.as_str()))
            .collect()
    }
}

/// Explains a statement the database refused, with a hint for the common case of a bind
/// variable whose first use gives it no type (`:P10_X is null or …`).
#[must_use]
pub fn refusal_message(message: &str) -> String {
    if message.contains("could not determine data type of parameter") {
        format!(
            "{message}: give the bind variable a type where it is first used, e.g. `:P10_ITEM::text is null`"
        )
    } else {
        message.to_owned()
    }
}

impl From<PlanError> for crate::error::ApiError {
    fn from(value: PlanError) -> Self {
        use rustapex_db::DatabaseError as D;
        match value {
            PlanError::UnknownDatasource(ds) => {
                Self::NotFound(format!("datasource `{ds}` not found"))
            }
            PlanError::Render(e) => e.into(),
            PlanError::Describe(CatalogError::Datasource(e)) => e.into(),
            PlanError::Describe(CatalogError::Database(D::Unavailable(_) | D::Timeout)) => {
                Self::DatasourceUnavailable("the datasource is unavailable or too slow".to_owned())
            }
            PlanError::Describe(CatalogError::Database(e)) => {
                // Published queries were described at publish; the database changed since.
                tracing::warn!(error = %e, "a published query no longer runs");
                Self::DatasourceUnavailable(
                    "the query cannot run on the datasource as it is now; publish the application again"
                        .to_owned(),
                )
            }
        }
    }
}
