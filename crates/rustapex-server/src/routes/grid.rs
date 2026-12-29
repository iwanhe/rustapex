//! Editable grids (E06-010, ADR-0037).
//!
//! ```text
//! GET  /api/v1/runtime/apps/{slug}/regions/{region}/grid?path=/x[&key=42]   columns and rows
//! POST /api/v1/runtime/apps/{slug}/regions/{region}/grid                    {path, insert, update, delete}
//! ```
//!
//! **Rows.** `GET` answers the grid's columns the viewer may see and its rows, at most the
//! grid's `max_rows`. A grid with a `parent_column` shows the rows of its master: the record
//! the page's form region opened (`key`, checked against the form's table and row policies, or
//! the record kept in the signed-in viewer's page state). Without a master (a new record) it
//! has no rows yet.
//!
//! **Save.** `POST` sends one batch: rows to insert, rows to update (key, changed values and
//! the row as read) and rows to delete (key and the row as read). The pipeline, in order:
//!
//! 1. Signed-in session required (401); CSRF is checked by middleware for every POST (403).
//! 2. Page and region authorization (403). A change the grid does not allow (403), a column
//!    the viewer may not change (403), an unknown column (400) or more rows than `max_rows`
//!    (400) are refused before anything is read.
//! 3. The master is the record of the viewer's page state for this page, read again through the
//!    form's table and row policies; without one the grid cannot be saved (400).
//! 4. Every row is validated: format masks, `required` columns and lists of values. Any
//!    failure answers `422 validation_failed` with the row (`{change, index}`) and column of
//!    each error, and writes nothing.
//! 5. The batch runs in one transaction (deletes, updates, inserts): rows of another master or
//!    outside the viewer's rows are not found, a row changed since it was read is a conflict
//!    (409), and every change is audited before the commit. The first failure rolls back all.

use std::collections::{BTreeMap, HashSet};

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::{Extension, Json as Body};
use rustapex_data::validate::{RuleSet, invalid_value_message, item_label, not_in_list_message};
use rustapex_data::{
    DataError, Expected, FormAccess, GridChanges, GridDelete, GridError, GridRow, GridUpdate,
    Record,
};
use rustapex_metadata::model::{GridOptions, Item, ItemType, Lov, Page, Region};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::form::{form_access, form_region, locale, mask_of, normalize, state_key};
use super::lov::{Lovs, has_list};
use super::runtime::{Viewer, load, open_page, region_visible};
use crate::PlatformAuditSink;
use crate::error::{ApiError, ApiResult, ItemError};
use crate::page_state;
use crate::security::RequestContext;
use crate::state::AppState;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(grid_rows, save_grid))
}

#[derive(Debug, Deserialize)]
struct RowsQuery {
    path: Option<String>,
    key: Option<String>,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/regions/{region}/grid",
    tag = "runtime",
    operation_id = "runtime_grid_rows",
    summary = "Columns and rows of an editable grid",
    params(
        ("path" = Option<String>, Query, description = "Page path"),
        ("key" = Option<String>, Query, description = "Primary key of the master record (grids with a parent column)"),
    ),
    responses((status = 200, description = "Grid columns and rows", body = Object)),
    security((), ("session" = [])),
)]
async fn grid_rows(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    Query(q): Query<RowsQuery>,
    headers: HeaderMap,
) -> ApiResult<Body<Json>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let def = &record.definition;
    let page = open_page(def, q.path.as_deref(), &viewer)?;
    let grid = find_grid(page, &region_id, &viewer)?;
    let options = grid.grid.clone().unwrap_or_default();
    let locale = locale(def);
    let columns: Vec<&Item> = grid
        .items
        .iter()
        .filter(|i| viewer.may(i.authorization.as_ref()))
        .collect();

    let (access, db) = form_access(&state, def, grid, &viewer).await?;
    let master = match (&options.parent_column, q.key.as_deref().map(str::trim)) {
        (None, _) => None,
        (Some(_), Some(key)) if !key.is_empty() => {
            Some(master_key(&state, def, page, &viewer, key).await?)
        }
        (Some(_), _) => match &viewer.identity {
            Some(id) => page_state::load(state.pool(), state_key(id, page))
                .await?
                .filter(|s| s.revision == record.info.revision)
                .and_then(|s| s.record_key),
            None => None,
        },
    };
    let limit = options.row_limit() as usize;
    let rows = match (&options.parent_column, &master) {
        (Some(_), None) => Vec::new(),
        (Some(_), Some(key)) => {
            let parent = access.parent_key(key)?;
            access.list(db.as_ref(), Some(&parent), limit + 1).await?
        }
        (None, _) => access.list(db.as_ref(), None, limit + 1).await?,
    };
    let has_more = rows.len() > limit;

    // First entries of every table list, so a cell shows its label.
    let mut lovs = Lovs::new(&state, def, page, BTreeMap::new(), &viewer);
    let mut lists = Map::new();
    for item in &columns {
        if matches!(item.lov, Some(Lov::Table { .. })) && has_list(item) {
            let options = lovs.options(item, &Json::Null).await?;
            lists.insert(
                item.name.clone(),
                json!({ "entries": options.entries, "has_more": options.has_more }),
            );
        }
    }
    let rules = RuleSet::for_grid(grid, |i| viewer.may(i.authorization.as_ref()))
        .client_rules_named(locale, str::to_owned);
    let saving = viewer.signed_in && (options.parent_column.is_none() || master.is_some());
    Ok(Body(json!({
        "region": grid.id,
        "master": master,
        "columns": columns.iter().map(|i| column(i)).collect::<Vec<_>>(),
        "rows": rows
            .iter()
            .take(limit)
            .map(|row| json!({
                "key": access.key_text(row),
                "values": cells(&columns, row, locale),
                "version": version(&columns, row),
            }))
            .collect::<Vec<_>>(),
        "has_more": has_more,
        "max_rows": limit,
        "insert": saving && options.allows_insert(),
        "update": saving && options.allows_update(),
        "delete": saving && options.allows_delete(),
        "lovs": lists,
        "validation_rules": rules,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveRequest {
    path: String,
    #[serde(default)]
    insert: Vec<Map<String, Json>>,
    #[serde(default)]
    update: Vec<UpdateRow>,
    #[serde(default)]
    delete: Vec<DeleteRow>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRow {
    key: String,
    #[serde(default)]
    values: Map<String, Json>,
    #[serde(default)]
    expected: Option<Expected>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteRow {
    key: String,
    #[serde(default)]
    expected: Option<Expected>,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/regions/{region}/grid",
    tag = "runtime",
    operation_id = "runtime_grid_save",
    summary = "Save an editable grid's changed rows in one transaction",
    request_body(content = Object, content_type = "application/json"),
    responses(
        (status = 200, description = "Saved", body = Object),
        (status = 409, description = "A row changed since it was read; nothing was saved"),
        (status = 422, description = "Some rows are not valid; nothing was saved"),
    ),
    security(("session" = [], "csrf" = [])),
)]
async fn save_grid(
    State(state): State<AppState>,
    Path((slug, region_id)): Path<(String, String)>,
    context: Option<Extension<RequestContext>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Body<Json>> {
    let req: SaveRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::BadRequest(format!("invalid grid request: {e}")))?;
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let Some(identity) = viewer.identity.clone() else {
        return Err(ApiError::AuthenticationRequired(
            "sign in to save this grid".to_owned(),
        ));
    };
    let def = &record.definition;
    let page = open_page(def, Some(&req.path), &viewer)?;
    let grid = find_grid(page, &region_id, &viewer)?;
    let options = grid.grid.clone().unwrap_or_default();
    allowed(&options, &req)?;
    let locale = locale(def);
    let editable = editable_columns(grid, &viewer);

    // Bind every row before anything is read: unknown or protected columns are refused.
    let inserts: Vec<BTreeMap<String, Json>> = req
        .insert
        .iter()
        .map(|values| bind(grid, &editable, values))
        .collect::<ApiResult<_>>()?;
    let updates: Vec<BTreeMap<String, Json>> = req
        .update
        .iter()
        .map(|u| bind(grid, &editable, &u.values))
        .collect::<ApiResult<_>>()?;

    let master = match options.parent_column {
        None => None,
        Some(_) => {
            let stored = page_state::load(state.pool(), state_key(&identity, page))
                .await?
                .filter(|s| s.revision == record.info.revision)
                .and_then(|s| s.record_key)
                .ok_or_else(|| {
                    ApiError::BadRequest(
                        "save the record first: its rows are saved with it".to_owned(),
                    )
                })?;
            Some(master_key(&state, def, page, &viewer, &stored).await?)
        }
    };
    let (access, db) = form_access(&state, def, grid, &viewer).await?;
    let parent = master
        .as_deref()
        .map(|k| access.parent_key(k))
        .transpose()?;

    // Validate every row; nothing is written unless all of them pass.
    let rules = RuleSet::for_grid(grid, |i| viewer.may(i.authorization.as_ref()));
    let mut lovs = Lovs::new(&state, def, page, BTreeMap::new(), &viewer);
    let mut errors = RowErrors::new(locale);
    let mut changes = GridChanges::default();
    for (i, raw) in inserts.iter().enumerate() {
        let row = GridRow::Insert(i);
        let mut values: BTreeMap<String, Json> = grid
            .items
            .iter()
            .filter(|c| editable.contains(c.name.as_str()))
            .map(|c| (c.name.clone(), c.default.clone().unwrap_or(Json::Null)))
            .collect();
        let read = errors.read(grid, row, raw, &mut values);
        let checked = errors
            .check(grid, row, &rules, &values, &mut lovs, &read, false)
            .await?;
        if let Some(record) = errors.coerce(grid, row, &access, &checked, true) {
            changes.insert.push(record);
        }
    }
    for (i, (u, raw)) in req.update.iter().zip(&updates).enumerate() {
        let row = GridRow::Update(i);
        let key = access.primary_key(&u.key)?;
        // Columns the update leaves out keep their stored value: only the sent ones are checked.
        let mut values = BTreeMap::new();
        let read = errors.read(grid, row, raw, &mut values);
        let checked = errors
            .check(grid, row, &rules, &values, &mut lovs, &read, true)
            .await?;
        let submitted: BTreeMap<String, Json> = checked
            .into_iter()
            .filter(|(k, _)| raw.contains_key(k))
            .collect();
        if let Some(values) = errors.coerce(grid, row, &access, &submitted, false) {
            changes.update.push(GridUpdate {
                key,
                values,
                expected: u.expected.clone(),
            });
        }
    }
    for d in &req.delete {
        changes.delete.push(GridDelete {
            key: access.primary_key(&d.key)?,
            expected: d.expected.clone(),
        });
    }
    errors.into_result()?;

    let ctx = context.map(|Extension(c)| c).unwrap_or_default();
    let audit = PlatformAuditSink::new(
        state.pool().clone(),
        identity.workspace_id,
        identity.application_id,
        identity.username.clone(),
    )
    .with_actor_id(identity.user_id)
    .with_request(ctx.request_id.clone(), ctx.ip.map(|ip| ip.to_string()));

    let saved = access
        .save_grid(db.as_ref(), &audit, parent.as_ref(), &changes)
        .await
        .map_err(|e| grid_error(grid, e))?;
    Ok(Body(json!({
        "status": "ok",
        "inserted": saved.inserted,
        "updated": saved.updated,
        "deleted": saved.deleted,
    })))
}

// --- helpers ------------------------------------------------------------------------------

/// The editable grid `id` on `page`, if the viewer may see it and every region around it.
fn find_grid<'a>(page: &'a Page, id: &str, viewer: &Viewer) -> ApiResult<&'a Region> {
    let grid = page.grids().find(|r| r.id == id).ok_or_else(|| {
        ApiError::NotFound(format!("editable grid `{id}` not found on this page"))
    })?;
    if !region_visible(page, &grid.id, viewer) {
        return Err(viewer.denied("region"));
    }
    Ok(grid)
}

/// The changes the grid allows and its row limit.
fn allowed(options: &GridOptions, req: &SaveRequest) -> ApiResult<()> {
    let refuse = |what: &str| {
        Err(ApiError::Forbidden(format!(
            "this grid does not allow {what}"
        )))
    };
    if !req.insert.is_empty() && !options.allows_insert() {
        return refuse("adding rows");
    }
    if !req.update.is_empty() && !options.allows_update() {
        return refuse("changing rows");
    }
    if !req.delete.is_empty() && !options.allows_delete() {
        return refuse("deleting rows");
    }
    let total = req.insert.len() + req.update.len() + req.delete.len();
    if total > options.row_limit() as usize {
        return Err(ApiError::BadRequest(format!(
            "a grid saves at most {} rows at once",
            options.row_limit()
        )));
    }
    Ok(())
}

/// Columns the viewer may change: authorized, with a source, not read-only, hidden or
/// display-only.
fn editable_columns<'a>(grid: &'a Region, viewer: &Viewer) -> HashSet<&'a str> {
    grid.items
        .iter()
        .filter(|i| {
            viewer.may(i.authorization.as_ref())
                && i.source.is_some()
                && i.read_only != Some(true)
                && i.hidden != Some(true)
                && !matches!(i.kind, ItemType::Hidden | ItemType::DisplayOnly)
        })
        .map(|i| i.name.as_str())
        .collect()
}

/// A row's submitted values by column; unknown columns are refused (400), protected ones are
/// tampering (403).
fn bind(
    grid: &Region,
    editable: &HashSet<&str>,
    values: &Map<String, Json>,
) -> ApiResult<BTreeMap<String, Json>> {
    values
        .iter()
        .map(|(name, value)| {
            if !grid.items.iter().any(|i| &i.name == name) {
                return Err(ApiError::BadRequest(format!("unknown column `{name}`")));
            }
            if !editable.contains(name.as_str()) {
                return Err(ApiError::Forbidden(format!(
                    "column `{name}` cannot be changed in this grid"
                )));
            }
            Ok((name.clone(), value.clone()))
        })
        .collect()
}

/// The master's key as stored, after reading it through the page's form (its table and the
/// viewer's row policies): a master the viewer cannot open has no rows to show or save.
async fn master_key(
    state: &AppState,
    def: &rustapex_metadata::ApplicationDefinition,
    page: &Page,
    viewer: &Viewer,
    key: &str,
) -> ApiResult<String> {
    let form = form_region(page).ok_or_else(|| {
        ApiError::BadRequest("this page has no form whose record owns the grid".to_owned())
    })?;
    if !region_visible(page, &form.id, viewer) {
        return Err(viewer.denied("region"));
    }
    let (access, db) = form_access(state, def, form, viewer).await?;
    let pk = access.primary_key(key)?;
    let row = access.fetch(db.as_ref(), &pk).await?;
    access
        .key_text(&row)
        .ok_or_else(|| ApiError::NotFound("record not found".to_owned()))
}

fn column(item: &Item) -> Json {
    json!({
        "name": item.name,
        "label": item_label(item),
        "type": item.kind,
        "required": item.required == Some(true),
        "read_only": item.read_only == Some(true)
            || matches!(item.kind, ItemType::Hidden | ItemType::DisplayOnly),
        "hidden": item.hidden == Some(true) || item.kind == ItemType::Hidden,
        "format_mask": item.format_mask,
        "help_text": item.help_text,
        "lov": match &item.lov {
            Some(Lov::Static { values }) => json!({ "static": values }),
            Some(_) => json!({ "table": true }),
            None => Json::Null,
        },
    })
}

/// A row's values for display, by column, formatted with the columns' masks.
fn cells(columns: &[&Item], row: &Record, locale: Option<&str>) -> Map<String, Json> {
    columns
        .iter()
        .map(|item| {
            let value = row
                .get(&item.name)
                .map_or(Json::Null, rustapex_db::Value::to_json);
            let shown = match (&value, mask_of(item)) {
                (Json::String(s), Some(mask)) => Json::String(mask.format(s, locale)),
                (Json::Number(n), Some(mask)) => Json::String(mask.format(&n.to_string(), locale)),
                _ => value,
            };
            (item.name.clone(), shown)
        })
        .collect()
}

/// A row's canonical values, sent back as `expected` for optimistic locking.
fn version(columns: &[&Item], row: &Record) -> Map<String, Json> {
    columns
        .iter()
        .filter_map(|item| {
            row.get(&item.name)
                .map(|v| (item.name.clone(), v.to_json()))
        })
        .collect()
}

fn grid_error(grid: &Region, error: GridError) -> ApiError {
    let message = match &error.error {
        DataError::Conflict(_) => {
            "someone else changed a row since you opened the grid; reload it and apply your change again"
                .to_owned()
        }
        DataError::NotFound => {
            "a row was deleted or is no longer one you may change; reload the grid".to_owned()
        }
        _ => return error.error.into(),
    };
    tracing::debug!(grid = %grid.id, row = ?error.row, "grid batch refused");
    match error.error {
        DataError::Conflict(_) => ApiError::Conflict(message),
        _ => ApiError::NotFound(message),
    }
}

/// Collects one error per row and column, in batch order.
struct RowErrors<'a> {
    locale: Option<&'a str>,
    list: Vec<ItemError>,
    seen: HashSet<(GridRow, String)>,
}

impl<'a> RowErrors<'a> {
    fn new(locale: Option<&'a str>) -> Self {
        Self {
            locale,
            list: Vec::new(),
            seen: HashSet::new(),
        }
    }

    fn push(&mut self, row: GridRow, item: &str, validation: String, message: String) {
        if self.seen.insert((row, item.to_owned())) {
            self.list.push(ItemError {
                item: item.to_owned(),
                validation,
                message,
                row: Some(row),
            });
        }
    }

    fn has(&self, row: GridRow, item: &str) -> bool {
        self.seen.contains(&(row, item.to_owned()))
    }

    /// Normalizes the submitted values into `values`; returns the columns that were read.
    fn read(
        &mut self,
        grid: &Region,
        row: GridRow,
        raw: &BTreeMap<String, Json>,
        values: &mut BTreeMap<String, Json>,
    ) -> HashSet<String> {
        let mut read = HashSet::new();
        for (name, value) in raw {
            let Some(item) = grid.items.iter().find(|i| &i.name == name) else {
                continue;
            };
            match normalize(item, value.clone(), self.locale) {
                Ok(v) => {
                    values.insert(name.clone(), v);
                    read.insert(name.clone());
                }
                Err(reason) => {
                    let message = invalid_value_message(self.locale, &item_label(item), &reason);
                    self.push(row, name, "invalid_value".to_owned(), message);
                }
            }
        }
        read
    }

    /// Required columns and lists of values (`partial`: only the columns in `values`); answers
    /// the row's values.
    #[allow(clippy::too_many_arguments)]
    async fn check(
        &mut self,
        grid: &Region,
        row: GridRow,
        rules: &RuleSet,
        values: &BTreeMap<String, Json>,
        lovs: &mut Lovs<'_>,
        read: &HashSet<String>,
        partial: bool,
    ) -> ApiResult<BTreeMap<String, Json>> {
        for e in rules.validate(values, self.locale) {
            if !partial || values.contains_key(&e.item) {
                self.push(row, &e.item, e.validation, e.message);
            }
        }
        for item in grid
            .items
            .iter()
            .filter(|i| read.contains(&i.name) && has_list(i))
        {
            let value = values.get(&item.name).cloned().unwrap_or(Json::Null);
            if value.is_null() || self.has(row, &item.name) {
                continue;
            }
            if !lovs.contains(item, &value).await? {
                self.push(
                    row,
                    &item.name,
                    "lov".to_owned(),
                    not_in_list_message(self.locale, &item_label(item)),
                );
            }
        }
        Ok(values.clone())
    }

    /// Typed values of the row's writable columns; `None` when one could not be read.
    fn coerce(
        &mut self,
        grid: &Region,
        row: GridRow,
        access: &FormAccess,
        values: &BTreeMap<String, Json>,
        creating: bool,
    ) -> Option<Record> {
        let writable: HashSet<&str> = access.writable_items().collect();
        let mut input = Map::new();
        for (name, value) in values {
            if !writable.contains(name.as_str()) || (creating && value.is_null()) {
                continue;
            }
            input.insert(name.clone(), value.clone());
        }
        let mut record = Record::new();
        let mut ok = true;
        for (name, value) in input {
            let mut one = Map::new();
            one.insert(name.clone(), value);
            match access.coerce_input(&one) {
                Ok(mut r) => record.append(&mut r),
                Err(DataError::InvalidValue { message, .. }) => {
                    if let Some(item) = grid.items.iter().find(|i| i.name == name) {
                        let message =
                            invalid_value_message(self.locale, &item_label(item), &message);
                        self.push(row, &name, "invalid_value".to_owned(), message);
                    }
                    ok = false;
                }
                Err(_) => ok = false,
            }
        }
        (ok && !self.list.iter().any(|e| e.row == Some(row))).then_some(record)
    }

    fn into_result(self) -> ApiResult<()> {
        if self.list.is_empty() {
            Ok(())
        } else {
            Err(ApiError::ValidationFailed(self.list))
        }
    }
}
