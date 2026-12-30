//! Page item state and page submit (E04-007, E04-011, E04-012; ADR-0013).
//!
//! ```text
//! GET  /api/v1/runtime/apps/{slug}/page/state?path=/x[&key=42]   bind the page, read item values
//! POST /api/v1/runtime/apps/{slug}/page/submit                   {path, button, items}
//! ```
//!
//! **State.** `GET …/page/state` binds a page to a record (`key`) or to a new record (no
//! key) and answers the item values the viewer may see: defaults for a new record, the stored
//! values for an existing one, formatted with the item's format mask. For signed-in viewers
//! the canonical values and the record key are kept server-side per session, application and
//! page (`page_session_state`), so two sessions never see each other's values.
//!
//! **Submit.** `POST …/page/submit` names a button and sends the values of the items the
//! viewer may change. The pipeline, in order:
//!
//! 1. Signed-in session required (401); CSRF is checked by middleware for every POST (403).
//! 2. Page and button authorization, including every region around the button (403, audited
//!    as `access_denied`). `navigate` buttons do not submit (400).
//! 3. Item binding: unknown items are refused (400); a value for an item the viewer may not
//!    change — hidden, read-only, display-only or not authorized — is tampering and refused
//!    (403, audited). Those items keep their server-side value.
//! 4. Format masks are parsed; validations run on the merged values (server authoritative);
//!    a select/LOV value must be in the item's list of values (E06-012, see `lov`).
//!    Any failure answers `422 validation_failed` with one error per item and writes nothing.
//! 5. `save`/`submit` insert (no record key yet) or update the changed writable columns;
//!    `delete` deletes the bound record; `cancel` forgets the page state. Every data change is
//!    audited before it is committed (ADR-0010).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::{Extension, Json as Body};
use rustapex_data::validate::{RuleSet, invalid_value_message, item_label, not_in_list_message};
use rustapex_data::{DataError, FormAccess, Record};
use rustapex_db::DatabaseAdapter;
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::actions::{self, Effects, Phase};
use rustapex_metadata::mask::FormatMask;
use rustapex_metadata::model::{
    Button, ButtonAction, Item, ItemType, Lov, Page, Region, RegionType,
};
use serde::Deserialize;
use serde_json::{Map, Value as Json, json};

use super::lov::{Lovs, has_list};
use super::runtime::{Viewer, load, open_page, region_visible};
use crate::PlatformAuditSink;
use crate::error::{ApiError, ApiResult, ItemError};
use crate::metadata_cache::PublishedApp;
use crate::page_state::{self, PageState, StateKey};
use crate::security::RequestContext;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(page_state))
        .routes(routes!(submit))
}

#[derive(Debug, Deserialize)]
struct StateQuery {
    path: Option<String>,
    key: Option<String>,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/page/state",
    tag = "runtime",
    operation_id = "runtime_page_state",
    summary = "Item values of a page (and the record for a key)",
    params(("path" = Option<String>, Query, description = "Page path"), ("key" = Option<String>, Query, description = "Primary key of the record")),
    responses((status = 200, description = "Page state", body = Object)),
    security((), ("session" = [])),
)]
async fn page_state(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<StateQuery>,
    headers: HeaderMap,
) -> ApiResult<Body<Json>> {
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let page = open_page(&record.definition, q.path.as_deref(), &viewer)?;
    state_of(
        &state,
        &slug,
        &record,
        &viewer,
        page,
        q.key.as_deref(),
        true,
    )
    .await
    .map(Body)
}

/// The page state answer for `page` of `record` (published, or the draft in the Builder's
/// preview, #132). With `keep`, the values and record key are kept for the session (the
/// runtime); the preview keeps nothing.
pub(super) async fn state_of(
    state: &AppState,
    slug: &str,
    record: &PublishedApp,
    viewer: &Viewer,
    page: &Page,
    key: Option<&str>,
    keep: bool,
) -> ApiResult<Json> {
    let def = &record.definition;
    let locale = locale(def);
    let form = form_region(page);
    let items = page_items(page, viewer);
    // A page without a form keeps what was entered (e.g. report filters, #123); a form starts
    // from its defaults (a new record) or from the record.
    let mut values = if form.is_none() {
        page_values(state, viewer, record, page).await?
    } else {
        defaults(page)
    };
    let mut record_key = None;

    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        let region = form.ok_or_else(|| {
            ApiError::BadRequest("this page has no form to load a record into".to_owned())
        })?;
        if !region_visible(page, &region.id, viewer) {
            return Err(viewer.denied("region"));
        }
        let (access, db) = form_access(state, def, region, viewer).await?;
        let pk = access.primary_key(key)?;
        let row = access.fetch(db.as_ref(), &pk).await?;
        merge_record(&mut values, &row);
        record_key = access.key_text(&row);
    }

    if keep && let Some(id) = &viewer.identity {
        let saved = PageState {
            revision: record.info.revision,
            record_key: record_key.clone(),
            values: values.clone(),
        };
        page_state::save(state.pool(), state_key(id, page), &saved).await?;
    }
    let rules = RuleSet::for_page(page, |i| items.visible(&i.name)).client_rules(page, locale);
    // First entries of every table and query list on the page (E06-012, #124), for the
    // current values of the items each list depends on (#122).
    let mut lovs = Lovs::new(state, def, page, values.clone(), viewer);
    let mut lov_options = Map::new();
    // Parents the viewer can change: the browser reloads the list when one of them changes,
    // passing its value (`GET …/page/lov?P10_PARENT=…`); other parents keep the server's value.
    let changeable = submittable(page, &items);
    let mut lov_parents = Map::new();
    for (item, visible) in items.iter() {
        let Some(lov) = item.lov.as_ref().filter(|_| *visible && has_list(item)) else {
            continue;
        };
        let name = page.qualified_item_name(&item.name);
        let parents: Vec<String> = lov
            .depends_on(page)
            .iter()
            .filter(|p| changeable.contains(p.as_str()))
            .map(|p| page.qualified_item_name(p))
            .collect();
        if !parents.is_empty() {
            lov_parents.insert(name.clone(), json!(parents));
        }
        if !matches!(lov, Lov::Static { .. }) {
            let current = values.get(&item.name).cloned().unwrap_or(Json::Null);
            let options = lovs.options(item, &current).await?;
            lov_options.insert(
                name,
                json!({ "entries": options.entries, "has_more": options.has_more }),
            );
        }
    }
    let files = super::files::links(
        state,
        slug,
        record.application_id,
        page,
        |i| items.visible(&i.name),
        &values,
    )
    .await?;
    Ok(json!({
        "key": record_key,
        "items": display(page, &items, &values, locale),
        "files": files,
        "validation_rules": rules,
        "lovs": lov_options,
        "lov_parents": lov_parents,
        "revision": record.info.revision,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitRequest {
    path: String,
    button: String,
    #[serde(default)]
    items: Map<String, Json>,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/page/submit",
    tag = "runtime",
    operation_id = "runtime_submit",
    summary = "Submit a page: validations, processes, branch",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Submitted", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn submit(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    context: Option<Extension<RequestContext>>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Body<Json>> {
    let req: SubmitRequest = serde_json::from_slice(&body)
        .map_err(|e| ApiError::BadRequest(format!("invalid submit request: {e}")))?;
    let (record, viewer) = load(&state, &slug, &headers).await?;
    let Some(identity) = viewer.identity.clone() else {
        return Err(ApiError::AuthenticationRequired(
            "sign in to submit this page".to_owned(),
        ));
    };
    let def = &record.definition;
    let page = open_page(def, Some(&req.path), &viewer)?;

    let (button, button_region) = find_button(page, &req.button).ok_or_else(|| {
        ApiError::NotFound(format!("button `{}` not found on this page", req.button))
    })?;
    if !viewer.may(button.authorization.as_ref())
        || !region_visible(page, &button_region.id, &viewer)
    {
        return Err(viewer.denied("button"));
    }
    if button.action == ButtonAction::Navigate {
        return Err(ApiError::BadRequest(format!(
            "button `{}` navigates; it does not submit the page",
            button.name
        )));
    }
    let redirect = button
        .target_page
        .as_deref()
        .and_then(|p| def.page(p))
        .map(|p| p.path.clone());
    let key = state_key(&identity, page);

    if button.action == ButtonAction::Cancel {
        page_state::clear(state.pool(), key).await?;
        return Ok(Body(json!({
            "status": "ok", "operation": "cancel", "key": null, "redirect": redirect,
        })));
    }

    let locale = locale(def);
    let form = form_region(page);
    let items = page_items(page, &viewer);
    let submitted = bind_items(page, &items, &req.items)?;

    let stored = match page_state::load(state.pool(), key).await? {
        Some(s) if s.revision != record.info.revision => {
            return Err(ApiError::Conflict(
                "the application was republished since this page was opened; reload the page"
                    .to_owned(),
            ));
        }
        Some(s) => s,
        None => PageState {
            revision: record.info.revision,
            record_key: None,
            values: defaults(page),
        },
    };

    let ctx = context.map(|Extension(c)| c).unwrap_or_default();
    let audit = PlatformAuditSink::new(
        state.pool().clone(),
        identity.workspace_id,
        identity.application_id,
        identity.username.clone(),
    )
    .with_actor_id(identity.user_id)
    .with_request(ctx.request_id.clone(), ctx.ip.map(|ip| ip.to_string()));

    if button.action == ButtonAction::Delete {
        let region = form.ok_or_else(|| {
            ApiError::BadRequest("this page has no form to delete from".to_owned())
        })?;
        if !region_visible(page, &region.id, &viewer) {
            return Err(viewer.denied("region"));
        }
        let record_key = stored
            .record_key
            .ok_or_else(|| ApiError::BadRequest("there is no record to delete".to_owned()))?;
        let (access, db) = form_access(&state, def, region, &viewer).await?;
        let pk = access.primary_key(&record_key)?;
        access
            .delete(db.as_ref(), &audit, &pk, Some(&stored.values))
            .await?;
        page_state::clear(state.pool(), key).await?;
        return Ok(Body(json!({
            "status": "ok", "operation": "delete", "key": record_key, "redirect": redirect,
        })));
    }

    // save / submit
    // A file item takes only a file uploaded for it (by this user) or the value it has.
    for (item, raw) in submitted.iter().filter(|(i, _)| i.kind == ItemType::File) {
        let value = normalize(item, raw.clone(), locale).unwrap_or(Json::Null);
        super::files::check_submitted(
            &state,
            record.application_id,
            page,
            item,
            identity.user_id,
            &value,
            stored.values.get(&item.name),
        )
        .await?;
    }
    let mut values = stored.values.clone();
    for item in page.all_items() {
        values
            .entry(item.name.clone())
            .or_insert_with(|| item.default.clone().unwrap_or(Json::Null));
    }
    let mut errors = Errors::new(page, locale);
    let listed: Vec<&Item> = submitted
        .iter()
        .map(|(i, _)| *i)
        .filter(|i| has_list(i))
        .collect();
    let submitted_items = submitted.clone();
    // What the browser evaluated its actions on: like it, take text that does not parse as is.
    let mut as_sent = BTreeMap::new();
    for (item, raw) in submitted {
        match normalize(item, raw.clone(), locale) {
            Ok(v) => {
                values.insert(item.name.clone(), v);
            }
            Err(reason) => {
                errors.invalid(item, &reason);
                as_sent.insert(item.name.clone(), raw);
            }
        }
    }
    // Dynamic actions (ADR-0021): what the browser showed for these values decides which
    // items could be sent; then the submit-time actions set their values.
    let mut seen = values.clone();
    seen.extend(as_sent);
    let shown = actions::evaluate(page, &mut seen, Phase::Display);
    check_dynamic(page, &submitted_items, &shown)?;
    let effects = actions::evaluate(page, &mut values, Phase::Submit);
    let rules = RuleSet::for_page(page, |i| {
        items.visible(&i.name) && !effects.hidden_by_action(page, i)
    });
    for e in rules.validate(&values, locale) {
        errors.push(&e.item, e.validation, e.message);
    }
    // A submitted select/LOV value must be one of the list's values (E06-012), for the
    // submitted values of the items the list depends on (#122).
    let mut lovs = Lovs::new(&state, def, page, values.clone(), &viewer);
    for item in listed {
        let value = values.get(&item.name).cloned().unwrap_or(Json::Null);
        if value.is_null() || errors.has(&item.name) {
            continue;
        }
        if !lovs.contains(item, &value).await? {
            errors.push(
                &item.name,
                "lov".to_owned(),
                not_in_list_message(locale, &item_label(item)),
            );
        }
    }

    let Some(region) = form else {
        // A page without a form: the values only live in the page state.
        errors.into_result()?;
        page_state::save(
            state.pool(),
            key,
            &PageState {
                values: values.clone(),
                ..stored
            },
        )
        .await?;
        crate::plugins::after_submit(
            &state,
            &crate::plugins::Submitted {
                application_id: record.application_id,
                application: &slug,
                page,
                operation: "none",
                username: &identity.username,
                user_id: identity.user_id,
                values: &values,
            },
        )
        .await;
        return Ok(Body(json!({
            "status": "ok", "operation": "none", "key": null,
            "items": display(page, &items, &values, locale), "redirect": redirect,
        })));
    };
    if !region_visible(page, &region.id, &viewer) {
        return Err(viewer.denied("region"));
    }
    let (access, db) = form_access(&state, def, region, &viewer).await?;
    let creating = stored.record_key.is_none();
    let mut write = Record::new();
    let writable: Vec<String> = access.writable_items().map(str::to_owned).collect();
    for name in writable {
        let new = values.get(&name).cloned().unwrap_or(Json::Null);
        if creating && new.is_null() {
            continue;
        }
        let coerced = match coerce(&access, &name, new) {
            Ok(v) => v,
            Err(DataError::InvalidValue { message, .. }) => {
                if let Some(item) = page.all_items().find(|i| i.name == name) {
                    errors.invalid(item, &message);
                }
                continue;
            }
            Err(other) => return Err(other.into()),
        };
        if !creating {
            let old = stored.values.get(&name).cloned().unwrap_or(Json::Null);
            if coerce(&access, &name, old).ok().as_ref() == Some(&coerced) {
                continue;
            }
        }
        write.insert(name, coerced);
    }
    errors.into_result()?;

    let (operation, row) = match &stored.record_key {
        Some(record_key) => {
            let pk = access.primary_key(record_key)?;
            (
                "update",
                access
                    .update(db.as_ref(), &audit, &pk, &write, Some(&stored.values))
                    .await?,
            )
        }
        None => ("create", access.create(db.as_ref(), &audit, &write).await?),
    };
    merge_record(&mut values, &row);
    let record_key = access.key_text(&row);
    page_state::save(
        state.pool(),
        key,
        &PageState {
            revision: record.info.revision,
            record_key: record_key.clone(),
            values: values.clone(),
        },
    )
    .await?;
    // Plugin steps (E12-001) run once the record is saved.
    crate::plugins::after_submit(
        &state,
        &crate::plugins::Submitted {
            application_id: record.application_id,
            application: &slug,
            page,
            operation,
            username: &identity.username,
            user_id: identity.user_id,
            values: &values,
        },
    )
    .await;
    let files = super::files::links(
        &state,
        &slug,
        record.application_id,
        page,
        |i| items.visible(&i.name),
        &values,
    )
    .await?;
    Ok(Body(json!({
        "status": "ok",
        "operation": operation,
        "key": record_key,
        "items": display(page, &items, &values, locale),
        "files": files,
        "redirect": redirect,
    })))
}

// --- items ----------------------------------------------------------------------------

/// The page's item values as the server holds them for this viewer: the signed-in viewer's
/// page state when it was made for the published revision, over the items' defaults.
pub(super) async fn page_values(
    state: &AppState,
    viewer: &Viewer,
    record: &PublishedApp,
    page: &Page,
) -> ApiResult<BTreeMap<String, Json>> {
    let mut values = defaults(page);
    if let Some(id) = &viewer.identity
        && let Some(stored) = page_state::load(state.pool(), state_key(id, page)).await?
        && stored.revision == record.info.revision
    {
        for (name, value) in stored.values {
            if let Some(slot) = values.get_mut(&name) {
                *slot = value;
            }
        }
    }
    Ok(values)
}

/// Names of the items the viewer could submit a value for (see [`editable`]).
pub(super) fn submittable<'a>(page: &'a Page, items: &PageItems<'a>) -> HashSet<&'a str> {
    let revealable = actions::revealable_items(page);
    items
        .iter()
        .filter(|(i, v)| editable(i, *v, &revealable))
        .map(|(i, _)| i.name.as_str())
        .collect()
}

/// The page's items and whether the viewer may see them (the item and every enclosing region
/// authorized).
pub(super) struct PageItems<'a> {
    items: Vec<(&'a Item, bool)>,
}

impl<'a> PageItems<'a> {
    pub(super) fn visible(&self, name: &str) -> bool {
        self.items.iter().any(|(i, v)| *v && i.name == name)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &(&'a Item, bool)> {
        self.items.iter()
    }
}

pub(super) fn page_items<'a>(page: &'a Page, viewer: &Viewer) -> PageItems<'a> {
    fn walk<'a>(
        regions: &'a [Region],
        allowed: bool,
        viewer: &Viewer,
        out: &mut Vec<(&'a Item, bool)>,
    ) {
        for r in regions {
            let allowed = allowed && viewer.may(r.authorization.as_ref());
            // A grid's columns are bound per row by its own endpoint, not as page items.
            let columns = if r.kind == RegionType::EditableGrid {
                &[][..]
            } else {
                &r.items[..]
            };
            for item in columns {
                out.push((item, allowed && viewer.may(item.authorization.as_ref())));
            }
            walk(&r.regions, allowed, viewer, out);
        }
    }
    let mut items = Vec::new();
    walk(&page.regions, true, viewer, &mut items);
    PageItems { items }
}

/// Whether the viewer may ever send a value for this item: authorized, not read-only, not a
/// hidden or display-only item, and shown — by the metadata or, for an item the metadata hides,
/// by a dynamic action that may reveal it (`revealable`). Whether it is shown and enabled *now*
/// is checked after the actions ran ([`check_dynamic`]).
fn editable(item: &Item, visible: bool, revealable: &HashSet<&str>) -> bool {
    visible
        && (item.hidden != Some(true) || revealable.contains(item.name.as_str()))
        && item.read_only != Some(true)
        && !matches!(item.kind, ItemType::Hidden | ItemType::DisplayOnly)
}

/// A submitted item must be shown and enabled under the page's dynamic actions, evaluated on
/// the submitted values exactly as the browser does (ADR-0021); otherwise the browser could not
/// have sent it, so it is tampering (403).
fn check_dynamic(page: &Page, submitted: &[(&Item, Json)], effects: &Effects) -> ApiResult<()> {
    for (item, _) in submitted {
        if !effects.item_shown(page, item) || !effects.item_enabled(&item.name) {
            return Err(ApiError::Forbidden(format!(
                "item `{}` cannot be changed on this page",
                page.qualified_item_name(&item.name)
            )));
        }
    }
    Ok(())
}

/// Maps submitted qualified names (`P10_AMOUNT`) to items, refusing unknown items (400) and
/// items the viewer may not change (403).
fn bind_items<'a>(
    page: &Page,
    items: &PageItems<'a>,
    submitted: &Map<String, Json>,
) -> ApiResult<Vec<(&'a Item, Json)>> {
    let by_name: HashMap<String, (&'a Item, bool)> = items
        .iter()
        .map(|(i, v)| (page.qualified_item_name(&i.name), (*i, *v)))
        .collect();
    let revealable = actions::revealable_items(page);
    submitted
        .iter()
        .map(|(name, value)| {
            let (item, visible) = by_name
                .get(name)
                .copied()
                .ok_or_else(|| ApiError::BadRequest(format!("unknown item `{name}`")))?;
            if !editable(item, visible, &revealable) {
                return Err(ApiError::Forbidden(format!(
                    "item `{name}` cannot be changed on this page"
                )));
            }
            Ok((item, value.clone()))
        })
        .collect()
}

/// A submitted value in canonical form: empty strings become `null`, masked values are parsed.
pub(super) fn normalize(item: &Item, raw: Json, locale: Option<&str>) -> Result<Json, String> {
    match raw {
        Json::String(s) if s.trim().is_empty() => Ok(Json::Null),
        Json::String(s) => match mask_of(item) {
            Some(mask) => mask
                .parse_value(&s, locale)
                .map(Json::String)
                .map_err(|e| e.to_string()),
            None => Ok(Json::String(s)),
        },
        v @ (Json::Null | Json::Bool(_) | Json::Number(_)) => Ok(v),
        Json::Array(_) | Json::Object(_) => Err("expected a single value".to_owned()),
    }
}

pub(super) fn mask_of(item: &Item) -> Option<FormatMask> {
    item.format_mask
        .as_deref()
        .and_then(|m| FormatMask::parse(m).ok())
}

/// Item defaults (`null` when an item has none).
fn defaults(page: &Page) -> BTreeMap<String, Json> {
    page.all_items()
        .map(|i| (i.name.clone(), i.default.clone().unwrap_or(Json::Null)))
        .collect()
}

/// Copies record values into the items bound to them.
fn merge_record(values: &mut BTreeMap<String, Json>, row: &Record) {
    for (item, value) in row {
        if let Some(slot) = values.get_mut(item) {
            *slot = value.to_json();
        }
    }
}

/// The values the viewer may see, by qualified name, formatted with their masks.
fn display(
    page: &Page,
    items: &PageItems<'_>,
    values: &BTreeMap<String, Json>,
    locale: Option<&str>,
) -> Map<String, Json> {
    items
        .iter()
        .filter(|(_, visible)| *visible)
        .map(|(item, _)| {
            let value = values.get(&item.name).cloned().unwrap_or(Json::Null);
            let shown = match (&value, mask_of(item)) {
                (Json::String(s), Some(mask)) => Json::String(mask.format(s, locale)),
                (Json::Number(n), Some(mask)) => Json::String(mask.format(&n.to_string(), locale)),
                _ => value,
            };
            (page.qualified_item_name(&item.name), shown)
        })
        .collect()
}

fn coerce(access: &FormAccess, item: &str, value: Json) -> Result<rustapex_db::Value, DataError> {
    let mut input = Map::new();
    input.insert(item.to_owned(), value);
    access
        .coerce_input(&input)?
        .remove(item)
        .ok_or_else(|| DataError::NotAllowed(item.to_owned()))
}

/// Collects one error per item, in page order.
struct Errors<'a> {
    page: &'a Page,
    locale: Option<&'a str>,
    seen: HashSet<String>,
    list: Vec<(usize, ItemError)>,
}

impl<'a> Errors<'a> {
    fn new(page: &'a Page, locale: Option<&'a str>) -> Self {
        Self {
            page,
            locale,
            seen: HashSet::new(),
            list: Vec::new(),
        }
    }

    fn invalid(&mut self, item: &Item, reason: &str) {
        let message = invalid_value_message(self.locale, &item_label(item), reason);
        self.push(&item.name, "invalid_value".to_owned(), message);
    }

    fn has(&self, item: &str) -> bool {
        self.seen.contains(item)
    }

    fn push(&mut self, item: &str, validation: String, message: String) {
        if !self.seen.insert(item.to_owned()) {
            return;
        }
        let order = self
            .page
            .all_items()
            .position(|i| i.name == item)
            .unwrap_or(usize::MAX);
        self.list.push((
            order,
            ItemError {
                item: self.page.qualified_item_name(item),
                validation,
                message,
                row: None,
            },
        ));
    }

    fn into_result(mut self) -> ApiResult<()> {
        if self.list.is_empty() {
            return Ok(());
        }
        self.list.sort_by_key(|(order, _)| *order);
        Err(ApiError::ValidationFailed(
            self.list.into_iter().map(|(_, e)| e).collect(),
        ))
    }
}

// --- page structure -------------------------------------------------------------------

/// The page's form region with a table source (publish allows at most one).
pub(super) fn form_region(page: &Page) -> Option<&Region> {
    page.all_regions()
        .find(|r| r.kind == RegionType::Form && r.table_source().is_some())
}

/// The button named `name` and the region that holds it (publish keeps names unique per page).
fn find_button<'a>(page: &'a Page, name: &str) -> Option<(&'a Button, &'a Region)> {
    page.all_regions()
        .find_map(|r| r.buttons.iter().find(|b| b.name == name).map(|b| (b, r)))
}

pub(super) fn locale(def: &ApplicationDefinition) -> Option<&str> {
    def.application
        .settings
        .as_ref()
        .and_then(|s| s.locale.as_deref())
}

pub(super) fn state_key<'a>(id: &super::runtime::Identity, page: &'a Page) -> StateKey<'a> {
    StateKey {
        session_id: id.session_id,
        application_id: id.application_id,
        page_id: &page.id,
    }
}

pub(super) async fn form_access(
    state: &AppState,
    def: &ApplicationDefinition,
    region: &Region,
    viewer: &Viewer,
) -> ApiResult<(FormAccess, Arc<dyn DatabaseAdapter>)> {
    let source = region
        .table_source()
        .ok_or_else(|| ApiError::NotFound(format!("region `{}` has no table source", region.id)))?;
    let ds = def.datasources.get(&source.datasource).ok_or_else(|| {
        ApiError::NotFound(format!("datasource `{}` not found", source.datasource))
    })?;
    let table = state
        .datasources()
        .describe(ds, source.schema.as_deref(), &source.table)
        .await
        .map_err(|e| {
            tracing::warn!(region = %region.id, error = %e, "form catalogue lookup failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        })?;
    let db = state.datasources().adapter(ds)?;
    let mut access = FormAccess::new(
        db.dialect(),
        region,
        &table,
        &viewer.row_rules(def, &source.datasource),
    )?;
    // An editable grid with a parent column edits the rows of its master record (E06-010).
    if region.kind == RegionType::EditableGrid
        && let Some(parent) = region
            .grid
            .as_ref()
            .and_then(|g| g.parent_column.as_deref())
    {
        access = access.with_parent(&table, parent)?;
    }
    Ok((access, db))
}
