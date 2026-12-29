//! Lists of values for select and LOV items (E06-012, #122, #124).
//!
//! ```text
//! GET /api/v1/runtime/apps/{slug}/page/lov?path=/x&item=P1_DEPT[&search=..][&limit=50][&P1_PARENT=v]
//! ```
//!
//! Static lists come from metadata; table lists (`lov: {datasource, table, value_column,
//! label_column, parents}`) and query lists (`lov: {datasource, query}`) are read through
//! [`rustapex_data::LovAccess`]: bounded, ordered by label and searchable by label. The page
//! state (`GET …/page/state`) carries the first entries of every such list on the page; this
//! endpoint serves searches in large lists and refreshes a cascading list when a parent item
//! changes. The item must be visible to the viewer (same rule as the page state).
//!
//! **Values a list depends on** — the parents of a cascading table list and the item bind
//! variables of a query list — come from the page state (or the items' defaults). A request
//! may override one with `P1_PARENT=value` only for an item the viewer could submit
//! (`form::editable`): what the browser shows before it is submitted. Anything else is
//! refused (400 for items the list does not depend on, 403 for items the viewer cannot change).
//! `:APP_USER` is always the signed-in user.
//!
//! On submit, a value for a select/LOV item must be one of the list's values for the submitted
//! values of the items it depends on; anything else is a `422` item error (`validation:
//! "lov"`), checked on the server against the database.
//!
//! [`Lovs`] plans each item's list once per request.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::Json as Body;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use rustapex_data::{
    DEFAULT_LOV_ROWS, DataError, LovAccess, LovEntry, LovPage, LovScope, MAX_LOV_ROWS,
    MAX_LOV_SEARCH,
};
use rustapex_db::DatabaseAdapter;
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Item, ItemType, Lov, Page};
use serde_json::{Value as Json, json};

use super::form::{page_items, page_values, submittable};
use super::runtime::{Viewer, load, open_page};
use crate::error::{ApiError, ApiResult};
use crate::queries::{PlannedQuery, plan};
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(lov))
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/page/lov",
    tag = "runtime",
    operation_id = "runtime_lov",
    summary = "Values of a list of values item",
    params(("path" = Option<String>, Query, description = "Page path"), ("item" = Option<String>, Query, description = "Item name"), ("search" = Option<String>, Query, description = "Search text"), ("limit" = Option<String>, Query, description = "Most values to return")),
    responses((status = 200, description = "Values", body = Object)),
    security((), ("session" = [])),
)]
async fn lov(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> ApiResult<Body<Json>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let mut path = None;
    let mut item_name = None;
    let mut search = None;
    let mut limit = None;
    let mut overrides = Vec::new();
    for (key, value) in params {
        match key.as_str() {
            "path" => path = Some(value),
            "item" => item_name = Some(value),
            "search" => search = Some(value),
            "limit" => {
                limit = Some(value.parse::<u32>().map_err(|_| {
                    ApiError::BadRequest("`limit` must be a positive integer".to_owned())
                })?);
            }
            _ => overrides.push((key, value)),
        }
    }
    let item_name =
        item_name.ok_or_else(|| ApiError::BadRequest("`item` is required".to_owned()))?;
    let page = open_page(def, path.as_deref(), &viewer)?;
    let items = page_items(page, &viewer);
    let (item, visible) = items
        .iter()
        .find(|(i, _)| page.qualified_item_name(&i.name) == item_name)
        .copied()
        .ok_or_else(|| ApiError::NotFound(format!("item `{item_name}` not found on this page")))?;
    if !visible {
        return Err(viewer.denied("item"));
    }
    let lov = item
        .lov
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest(format!("item `{item_name}` has no list of values")))?;

    let mut values = page_values(&state, &viewer, &record, page).await?;
    let depends_on = lov.depends_on(page);
    let submittable = submittable(page, &items);
    for (key, raw) in overrides {
        let target = depends_on
            .iter()
            .find(|name| page.qualified_item_name(name) == key)
            .ok_or_else(|| ApiError::BadRequest(format!("unknown parameter `{key}`")))?;
        if !submittable.contains(target.as_str()) {
            return Err(ApiError::Forbidden(format!(
                "item `{key}` cannot be changed on this page"
            )));
        }
        let value = if raw.trim().is_empty() {
            Json::Null
        } else {
            Json::String(raw)
        };
        values.insert(target.clone(), value);
    }

    let mut lovs = Lovs::new(&state, def, page, values, &viewer);
    let search = search.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let result = lovs
        .fetch(item, search, limit.unwrap_or(DEFAULT_LOV_ROWS))
        .await?;
    Ok(Body(json!({
        "entries": result.entries,
        "has_more": result.has_more,
    })))
}

/// Whether an item takes its value from its list of values.
pub(super) fn has_list(item: &Item) -> bool {
    item.lov.is_some() && matches!(item.kind, ItemType::Select | ItemType::Lov)
}

/// Same value for list purposes: compared as text (`42` and `"42"` match).
fn same(a: &Json, b: &Json) -> bool {
    fn text(v: &Json) -> Option<String> {
        match v {
            Json::String(s) => Some(s.clone()),
            Json::Number(n) => Some(n.to_string()),
            Json::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
    matches!((text(a), text(b)), (Some(x), Some(y)) if x == y)
}

/// A planned table or query list.
#[derive(Clone)]
struct Planned {
    access: LovAccess,
    db: Arc<dyn DatabaseAdapter>,
    query: Option<PlannedQuery>,
}

/// The lists of one page for one request, with the item values they depend on. Each item's
/// list is planned once.
pub(super) struct Lovs<'a> {
    state: &'a AppState,
    def: &'a ApplicationDefinition,
    page: &'a Page,
    values: BTreeMap<String, Json>,
    viewer: &'a Viewer,
    plans: HashMap<String, Planned>,
}

impl<'a> Lovs<'a> {
    pub(super) fn new(
        state: &'a AppState,
        def: &'a ApplicationDefinition,
        page: &'a Page,
        values: BTreeMap<String, Json>,
        viewer: &'a Viewer,
    ) -> Self {
        Self {
            state,
            def,
            page,
            values,
            viewer,
            plans: HashMap::new(),
        }
    }

    async fn plan(&mut self, item: &Item, lov: &Lov) -> ApiResult<Planned> {
        if let Some(planned) = self.plans.get(&item.name) {
            return Ok(planned.clone());
        }
        let planned = match lov {
            Lov::Static { .. } => {
                return Err(ApiError::BadRequest(
                    "a static list is not read from a datasource".to_owned(),
                ));
            }
            Lov::Table {
                datasource,
                table,
                value_column,
                label_column,
                parents,
            } => {
                let ds = self.def.datasources.get(datasource).ok_or_else(|| {
                    ApiError::NotFound(format!("datasource `{datasource}` not found"))
                })?;
                let meta = self
                    .state
                    .datasources()
                    .describe(ds, None, table)
                    .await
                    .map_err(|e| {
                        tracing::warn!(%table, error = %e, "LOV catalogue lookup failed");
                        ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
                    })?;
                let db = self.state.datasources().adapter(ds)?;
                let columns: Vec<String> = parents.iter().map(|p| p.column.clone()).collect();
                let access = LovAccess::table(
                    db.dialect(),
                    &meta,
                    value_column,
                    label_column,
                    &columns,
                    &self.viewer.row_rules(self.def, datasource),
                )?;
                Planned {
                    access,
                    db,
                    query: None,
                }
            }
            Lov::Query { datasource, query } => {
                let planned = plan(
                    self.state.datasources(),
                    self.def,
                    self.page,
                    datasource,
                    query,
                    &self.viewer.row_rules(self.def, datasource),
                )
                .await?;
                let access = LovAccess::for_query(
                    planned.db.dialect(),
                    &planned.rendered.sql,
                    planned.rendered.params.len(),
                    &planned.described.columns,
                )?;
                Planned {
                    access,
                    db: Arc::clone(&planned.db),
                    query: Some(planned),
                }
            }
        };
        self.plans.insert(item.name.clone(), planned.clone());
        Ok(planned)
    }

    /// The scope of a list for the current values; `None` when a value it depends on cannot
    /// be bound (the list is then empty).
    fn scope(&self, lov: &Lov, planned: &Planned) -> ApiResult<Option<LovScope>> {
        let parents = match lov {
            Lov::Table { parents, .. } => parents
                .iter()
                .map(|p| self.values.get(&p.item).cloned().unwrap_or(Json::Null))
                .collect(),
            _ => Vec::new(),
        };
        let query_params = match &planned.query {
            None => Vec::new(),
            Some(q) => match q.bind(
                &self.values,
                self.viewer.identity.as_ref().map(|i| i.username.as_str()),
            ) {
                Ok(v) => v,
                Err(DataError::InvalidValue { .. }) => return Ok(None),
                Err(other) => return Err(other.into()),
            },
        };
        Ok(Some(LovScope {
            query_params,
            parents,
        }))
    }

    /// Up to `limit` entries of the item's list whose label contains `search`.
    pub(super) async fn fetch(
        &mut self,
        item: &Item,
        search: Option<&str>,
        limit: u32,
    ) -> ApiResult<LovPage> {
        let lov = item
            .lov
            .as_ref()
            .ok_or_else(|| ApiError::BadRequest("the item has no list of values".to_owned()))?;
        if let Lov::Static { values } = lov {
            if search.is_some_and(|s| s.chars().count() > MAX_LOV_SEARCH) {
                return Err(ApiError::BadRequest(format!(
                    "search text is longer than {MAX_LOV_SEARCH} characters"
                )));
            }
            let needle = search.map(str::to_lowercase);
            let matching: Vec<LovEntry> = values
                .iter()
                .filter(|e| {
                    needle
                        .as_deref()
                        .is_none_or(|n| e.label.to_lowercase().contains(n))
                })
                .map(|e| LovEntry {
                    value: e.value.clone(),
                    label: e.label.clone(),
                })
                .collect();
            let limit = limit.clamp(1, MAX_LOV_ROWS) as usize;
            return Ok(LovPage {
                has_more: matching.len() > limit,
                entries: matching.into_iter().take(limit).collect(),
            });
        }
        let planned = self.plan(item, lov).await?;
        let Some(scope) = self.scope(lov, &planned)? else {
            return Ok(LovPage {
                entries: Vec::new(),
                has_more: false,
            });
        };
        Ok(planned
            .access
            .fetch(planned.db.as_ref(), &scope, search, limit)
            .await?)
    }

    /// The first entries of a table or query list, plus the entry for `current` when it is
    /// not among them, so the selected value always has its label.
    pub(super) async fn options(&mut self, item: &Item, current: &Json) -> ApiResult<LovPage> {
        let mut page = self.fetch(item, None, DEFAULT_LOV_ROWS).await?;
        if !current.is_null()
            && !page.entries.iter().any(|e| same(&e.value, current))
            && let Some(lov) = item
                .lov
                .as_ref()
                .filter(|l| !matches!(l, Lov::Static { .. }))
        {
            let planned = self.plan(item, lov).await?;
            if let Some(scope) = self.scope(lov, &planned)?
                && let Some(entry) = planned
                    .access
                    .lookup(planned.db.as_ref(), &scope, current)
                    .await?
            {
                page.entries.push(entry);
            }
        }
        Ok(page)
    }

    /// Whether `value` (not null) is one of the item's list values, for the current values of
    /// the items the list depends on.
    pub(super) async fn contains(&mut self, item: &Item, value: &Json) -> ApiResult<bool> {
        match item.lov.as_ref() {
            None => Ok(true),
            Some(Lov::Static { values }) => Ok(values.iter().any(|e| same(&e.value, value))),
            Some(lov) => {
                let planned = self.plan(item, lov).await?;
                let Some(scope) = self.scope(lov, &planned)? else {
                    return Ok(false);
                };
                Ok(planned
                    .access
                    .lookup(planned.db.as_ref(), &scope, value)
                    .await?
                    .is_some())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::same;
    use serde_json::json;

    #[test]
    fn values_compare_as_text() {
        assert!(same(&json!(42), &json!("42")));
        assert!(same(&json!("FIN"), &json!("FIN")));
        assert!(!same(&json!("FIN"), &json!("fin")));
        assert!(!same(&json!(null), &json!(null)));
        assert!(!same(&json!([1]), &json!([1])));
    }
}
