//! Lists of values for select and LOV items (E06-012).
//!
//! ```text
//! GET /api/v1/runtime/apps/{slug}/page/lov?path=/x&item=P1_DEPT[&search=fin][&limit=50]
//! ```
//!
//! Static lists come from metadata; table lists (`lov: {datasource, table, value_column,
//! label_column}`) are read through [`rustapex_data::LovAccess`]: bounded, ordered by label and
//! searchable by label. The page state (`GET …/page/state`) carries the first entries of every
//! table list on the page; this endpoint serves searches in large lists. The item must be
//! visible to the viewer (same rule as the page state).
//!
//! On submit, a value for a select/LOV item must be one of the list's values; anything else is
//! a `422` item error (`validation: "lov"`), checked on the server against the table.
//!
//! [`Lovs`] caches the catalogue lookup and the first page of each distinct table list for the
//! length of one request, so a page with several items over the same list reads it once.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json as Body, Router};
use rustapex_data::{DEFAULT_LOV_ROWS, LovAccess, LovEntry, LovPage, MAX_LOV_SEARCH};
use rustapex_db::DatabaseAdapter;
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Item, ItemType, Lov};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::form::page_items;
use super::runtime::{load, open_page};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub(super) fn router() -> Router<AppState> {
    Router::new().route("/apps/{slug}/page/lov", get(lov))
}

#[derive(Debug, Deserialize)]
struct LovQuery {
    path: Option<String>,
    item: String,
    search: Option<String>,
    limit: Option<u32>,
}

async fn lov(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<LovQuery>,
    headers: HeaderMap,
) -> ApiResult<Body<Json>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let page = open_page(def, q.path.as_deref(), &viewer)?;
    let items = page_items(page, &viewer);
    let (item, visible) = items
        .iter()
        .find(|(i, _)| page.qualified_item_name(&i.name) == q.item)
        .copied()
        .ok_or_else(|| ApiError::NotFound(format!("item `{}` not found on this page", q.item)))?;
    if !visible {
        return Err(viewer.denied("item"));
    }
    let lov = item
        .lov
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest(format!("item `{}` has no list of values", q.item)))?;
    let limit = q.limit.unwrap_or(DEFAULT_LOV_ROWS);
    let search = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let result = match lov {
        Lov::Static { values } => {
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
            let limit = limit.clamp(1, rustapex_data::MAX_LOV_ROWS) as usize;
            LovPage {
                has_more: matching.len() > limit,
                entries: matching.into_iter().take(limit).collect(),
            }
        }
        Lov::Table { .. } => {
            let mut lovs = Lovs::new(&state, def);
            let (access, db) = lovs.access(lov).await?;
            access.fetch(db.as_ref(), search, limit).await?
        }
    };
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LovKey {
    datasource: String,
    table: String,
    value_column: String,
    label_column: String,
}

type Planned = (LovAccess, Arc<dyn DatabaseAdapter>);

/// Table lists of one request: plans and first pages are read once per distinct list.
pub(super) struct Lovs<'a> {
    state: &'a AppState,
    def: &'a ApplicationDefinition,
    plans: HashMap<LovKey, Planned>,
    first: HashMap<LovKey, LovPage>,
}

impl<'a> Lovs<'a> {
    pub(super) fn new(state: &'a AppState, def: &'a ApplicationDefinition) -> Self {
        Self {
            state,
            def,
            plans: HashMap::new(),
            first: HashMap::new(),
        }
    }

    fn key(lov: &Lov) -> Option<LovKey> {
        match lov {
            Lov::Table {
                datasource,
                table,
                value_column,
                label_column,
            } => Some(LovKey {
                datasource: datasource.clone(),
                table: table.clone(),
                value_column: value_column.clone(),
                label_column: label_column.clone(),
            }),
            Lov::Static { .. } => None,
        }
    }

    async fn access(&mut self, lov: &Lov) -> ApiResult<Planned> {
        let key = Self::key(lov)
            .ok_or_else(|| ApiError::BadRequest("not a table list of values".to_owned()))?;
        if let Some(planned) = self.plans.get(&key) {
            return Ok(planned.clone());
        }
        let ds = self.def.datasources.get(&key.datasource).ok_or_else(|| {
            ApiError::NotFound(format!("datasource `{}` not found", key.datasource))
        })?;
        let table = self
            .state
            .datasources()
            .describe(ds, None, &key.table)
            .await
            .map_err(|e| {
                tracing::warn!(table = %key.table, error = %e, "LOV catalogue lookup failed");
                ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
            })?;
        let db = self.state.datasources().adapter(ds)?;
        let access = LovAccess::new(db.dialect(), &table, &key.value_column, &key.label_column)?;
        let planned = (access, db);
        self.plans.insert(key, planned.clone());
        Ok(planned)
    }

    /// The first entries of a table list (cached), plus the entry for `current` when it is
    /// not among them, so the selected value always has its label.
    pub(super) async fn options(&mut self, lov: &Lov, current: &Json) -> ApiResult<LovPage> {
        let key = Self::key(lov)
            .ok_or_else(|| ApiError::BadRequest("not a table list of values".to_owned()))?;
        let (access, db) = self.access(lov).await?;
        let mut page = match self.first.get(&key) {
            Some(p) => p.clone(),
            None => {
                let p = access.fetch(db.as_ref(), None, DEFAULT_LOV_ROWS).await?;
                self.first.insert(key, p.clone());
                p
            }
        };
        if !current.is_null()
            && !page.entries.iter().any(|e| same(&e.value, current))
            && let Some(entry) = access.lookup(db.as_ref(), current).await?
        {
            page.entries.push(entry);
        }
        Ok(page)
    }

    /// Whether `value` (not null) is one of the list's values.
    pub(super) async fn contains(&mut self, lov: &Lov, value: &Json) -> ApiResult<bool> {
        match lov {
            Lov::Static { values } => Ok(values.iter().any(|e| same(&e.value, value))),
            Lov::Table { .. } => {
                let (access, db) = self.access(lov).await?;
                Ok(access.lookup(db.as_ref(), value).await?.is_some())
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
