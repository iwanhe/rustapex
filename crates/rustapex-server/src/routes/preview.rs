//! Draft preview with data (#132, ADR-0040): the Builder's preview reads rows and form values
//! of the version it edits, and never writes.
//!
//! ```text
//! GET  /api/v1/applications/{slug}/preview/regions/{region}/rows   same query as the runtime
//! GET  /api/v1/applications/{slug}/preview/pages/{page}/state[?key=42]
//! POST /api/v1/applications/{slug}/preview/pages/{page}/submit     always 403 preview_read_only
//! ```
//!
//! These routes sit behind the platform API's `require_platform`: reading needs `apps:read`
//! (the same right that shows the draft itself), and the submit route needs `apps:write` to be
//! reached at all. The version read is the one the Builder edits (the open draft, else the live
//! version). The data is read as the caller would read it in the runtime: with their own
//! application roles, attributes (row policies) and user name, so the preview never shows more
//! rows than the runtime would. Nothing is kept: no page state, no report settings. A write
//! from the preview answers 403, which the `access_denied` audit records like any refused call.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use rustapex_metadata::model::Page;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::runtime::{
    Identity, Viewer, display_request, report_region, report_request, run_report,
};
use crate::authz::{Caller, Credential};
use crate::error::{ApiError, ApiResult};
use crate::metadata_cache::PublishedApp;
use crate::state::AppState;
use crate::store;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(rows))
        .routes(routes!(page_state))
        .routes(routes!(submit))
}

/// The version the Builder edits, as the runtime code expects it, and the caller as its viewer.
async fn load(
    state: &AppState,
    slug: &str,
    caller: &Caller,
    headers: &HeaderMap,
) -> ApiResult<(PublishedApp, Viewer)> {
    let workspace_id = store::default_workspace(state.pool()).await?;
    let application_id = store::application_id(state.pool(), workspace_id, slug).await?;
    let record = store::editable_version(state.pool(), application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application `{slug}` has no version")))?;
    let user = &caller.0.user;
    let roles = state
        .roles()
        .application_roles(user.id, application_id)
        .await
        .map_err(super::auth::auth_error)?;
    let attributes = if record.definition.row_policies.is_empty() {
        BTreeMap::new()
    } else {
        state
            .attributes()
            .of_user(user.id, application_id)
            .await
            .map_err(super::auth::auth_error)?
    };
    // A session caller's page state is theirs to read; a token caller has none.
    let session_id = match caller.0.credential {
        Credential::Session => super::auth::signed_in(state, headers)
            .await?
            .map_or(Uuid::nil(), |(_, session, _)| session.id),
        Credential::ApiToken { .. } => Uuid::nil(),
    };
    let viewer = Viewer {
        signed_in: true,
        roles,
        attributes,
        identity: Some(Identity {
            user_id: user.id,
            username: user.username.clone(),
            session_id,
            workspace_id,
            application_id,
        }),
    };
    Ok((
        PublishedApp {
            application_id,
            workspace_id,
            record,
        },
        viewer,
    ))
}

/// The page `page_id` of `record`, if the viewer may open it.
fn page<'a>(record: &'a PublishedApp, viewer: &Viewer, page_id: &str) -> ApiResult<&'a Page> {
    let page = record
        .definition
        .page(page_id)
        .ok_or_else(|| ApiError::NotFound(format!("page `{page_id}` not found")))?;
    if !viewer.may(page.authorization.as_ref()) {
        return Err(viewer.denied("page"));
    }
    Ok(page)
}

#[utoipa::path(
    get,
    path = "/{slug}/preview/regions/{region}/rows",
    tag = "applications",
    operation_id = "applications_preview_rows",
    summary = "Rows of a report-like region of the draft, for the Builder's preview",
    description = "Needs `apps:read`. Reads the version the Builder edits with the caller's own application roles and row policies; the query is the runtime's (`page`, `page_size`, `sort`, `filter`, `q`, `columns`, `total`).",
    params(("slug" = String, Path, description = "Application slug"), ("region" = String, Path, description = "Region id")),
    responses((status = 200, description = "Rows", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn rows(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, region_id)): Path<(String, String)>,
    Query(params): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &caller, &headers).await?;
    let (page, region) = report_region(&record, &viewer, &region_id)?;
    let request = display_request(region, report_request(&params)?);
    let result = run_report(&state, &record, &viewer, page, region, request).await?;
    let rows: Vec<Vec<Value>> = result
        .rows
        .iter()
        .map(|row| row.iter().map(rustapex_db::Value::to_json).collect())
        .collect();
    Ok(Json(json!({
        "columns": result.columns,
        "available": result.available,
        "rows": rows,
        "page": result.page,
        "page_size": result.page_size,
        "has_more": result.has_more,
        "total": result.total,
        "keys": result.keys,
        "revision": record.info.revision,
    })))
}

#[derive(Debug, Deserialize)]
struct StateQuery {
    key: Option<String>,
}

#[utoipa::path(
    get,
    path = "/{slug}/preview/pages/{page}/state",
    tag = "applications",
    operation_id = "applications_preview_page_state",
    summary = "Item values of a draft page (and the record for a key), for the Builder's preview",
    description = "Needs `apps:read`. Answers like the runtime's page state, read with the caller's own application roles and row policies, and keeps nothing.",
    params(("slug" = String, Path, description = "Application slug"), ("page" = String, Path, description = "Page id"), ("key" = Option<String>, Query, description = "Primary key of the record")),
    responses((status = 200, description = "Page state", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn page_state(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, page_id)): Path<(String, String)>,
    Query(q): Query<StateQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (record, viewer) = load(&state, &slug, &caller, &headers).await?;
    let page = page(&record, &viewer, &page_id)?;
    super::form::state_of(
        &state,
        &slug,
        &record,
        &viewer,
        page,
        q.key.as_deref(),
        false,
    )
    .await
    .map(Json)
}

#[utoipa::path(
    post,
    path = "/{slug}/preview/pages/{page}/submit",
    tag = "applications",
    operation_id = "applications_preview_submit",
    summary = "Refuses a submit from the Builder's preview",
    description = "The preview never writes: every call answers `403 preview_read_only` and is audited as `access_denied`. Publish the draft and use the runtime to save data.",
    params(("slug" = String, Path, description = "Application slug"), ("page" = String, Path, description = "Page id")),
    responses((status = 403, description = "The preview is read only")),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn submit(Path((_slug, _page)): Path<(String, String)>) -> ApiError {
    ApiError::PreviewReadOnly(
        "the preview reads data but never writes it; publish the draft to save records".to_owned(),
    )
}
