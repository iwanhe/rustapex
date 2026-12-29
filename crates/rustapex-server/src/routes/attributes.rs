//! User attributes of an application (E07-012, ADR-0029). Merged into the platform API router,
//! so callers are already authenticated and hold `apps:read` (GET) or `apps:write`
//! (PUT/DELETE).
//!
//! ```text
//! GET    /api/v1/applications/{slug}/attributes                          declared names and values
//! PUT    /api/v1/applications/{slug}/attributes/{name}/users/{username}  {"values": ["IT"]}  (roles:manage)
//! DELETE /api/v1/applications/{slug}/attributes/{name}/users/{username}  remove              (roles:manage)
//! ```
//!
//! Row policies decide with these values which rows a user reads and writes, so setting them
//! needs the same permission as assigning roles. Names come from
//! `application.security.user_attributes` of the published version. A value that is no longer
//! declared can still be removed. Changes apply to the user's next request.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use rustapex_auth::{AuthError, Permission};
use serde::Deserialize;
use serde_json::{Value, json};

use super::roles::role_error;
use crate::authz::Caller;
use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::state::AppState;
use crate::store;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(set, remove))
}

fn attribute_error(e: AuthError) -> ApiError {
    match e {
        AuthError::InvalidAttribute(m) => ApiError::BadRequest(m),
        other => role_error(other),
    }
}

/// Attribute names the published version declares; none before the first publish.
async fn declared(state: &AppState, slug: &str) -> ApiResult<Vec<String>> {
    Ok(state
        .metadata_cache()
        .published(state.pool(), slug)
        .await?
        .and_then(|app| {
            app.record
                .definition
                .application
                .security
                .as_ref()
                .map(|s| s.user_attributes.clone())
        })
        .unwrap_or_default())
}

#[utoipa::path(
    get,
    path = "/{slug}/attributes",
    tag = "attributes",
    operation_id = "attributes_list",
    summary = "User attributes for row policies",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Attributes", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>, Path(slug): Path<String>) -> ApiResult<Json<Value>> {
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    let users = state
        .attributes()
        .list(app_id)
        .await
        .map_err(attribute_error)?;
    Ok(Json(json!({
        "slug": slug,
        "declared": declared(&state, &slug).await?,
        "attributes": users,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Values {
    values: Vec<String>,
}

#[utoipa::path(
    put,
    path = "/{slug}/attributes/{name}/users/{username}",
    tag = "attributes",
    operation_id = "attributes_set",
    summary = "Set a user's attribute value",
    description = "Needs `apps:write`, `roles:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Set", body = Object)),
    security(("api_token" = ["apps:write", "roles:manage"]), ("session" = [], "csrf" = [])),
)]
async fn set(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, name, username)): Path<(String, String, String)>,
    Json(body): Json<Values>,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::RolesManage)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    if !declared(&state, &slug).await?.contains(&name) {
        return Err(ApiError::NotFound(
            "attribute not found: it must be declared in application.security.user_attributes of the published version"
                .to_owned(),
        ));
    }
    let values = state
        .attributes()
        .set(
            app_id,
            &username,
            &name,
            &body.values,
            &caller.audit_actor(&ctx),
        )
        .await
        .map_err(attribute_error)?;
    Ok(Json(json!({
        "slug": slug,
        "username": username.trim().to_lowercase(),
        "name": name,
        "values": values,
    })))
}

#[utoipa::path(
    delete,
    path = "/{slug}/attributes/{name}/users/{username}",
    tag = "attributes",
    operation_id = "attributes_remove",
    summary = "Remove a user's attribute value",
    description = "Needs `apps:write`, `roles:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 204, description = "Removed")),
    security(("api_token" = ["apps:write", "roles:manage"]), ("session" = [], "csrf" = [])),
)]
async fn remove(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, name, username)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    caller.require(Permission::RolesManage)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    // Idempotent: removing an attribute the user does not have is not an error.
    state
        .attributes()
        .set(app_id, &username, &name, &[], &caller.audit_actor(&ctx))
        .await
        .map_err(attribute_error)?;
    Ok(StatusCode::NO_CONTENT)
}
