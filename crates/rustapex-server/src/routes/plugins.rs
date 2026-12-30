//! Installed action plugins (E12-001, ADR-0039). Behind [`crate::authz::require_platform`],
//! so callers hold `apps:read` (GET) or `apps:write`. Listing and reading plugins is open to
//! every platform user (developers name them in metadata); everything else, the invocations
//! included, also needs `plugins:manage` (ADMIN).
//!
//! ```text
//! GET    /api/v1/plugins                           installed plugins (no secrets)
//! POST   /api/v1/plugins                           install; returns the secret once
//! GET    /api/v1/plugins/{id}                      one plugin with its manifest
//! PATCH  /api/v1/plugins/{id}                      manifest, endpoint, grant, enabled
//! DELETE /api/v1/plugins/{id}                      uninstall (invocations are kept)
//! POST   /api/v1/plugins/{id}/rotate-secret        new secret, returned once
//! GET    /api/v1/plugins/{id}/invocations?limit=   newest first
//! ```
//!
//! Endpoints are checked against the outbound policy and the manifest's hosts when installed
//! or changed, and again before every request.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json, middleware};
use rustapex_auth::Permission;
use rustapex_plugins::{Install, PluginError, PluginPatch, PluginPermission};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::authz::Caller;
use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, install))
        .routes(routes!(detail, update, uninstall))
        .routes(routes!(rotate))
        .routes(routes!(invocations))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

fn plugin_error(e: PluginError) -> ApiError {
    match e {
        PluginError::Invalid(m) => ApiError::BadRequest(m),
        PluginError::NotFound => ApiError::NotFound("plugin not found".to_owned()),
        PluginError::Conflict(m) => ApiError::Conflict(m),
        other => ApiError::Internal(other.into()),
    }
}

fn permissions() -> Vec<&'static str> {
    PluginPermission::ALL.iter().map(|p| p.as_str()).collect()
}

#[utoipa::path(
    get,
    path = "/",
    tag = "plugins",
    operation_id = "plugins_list",
    summary = "Installed plugins",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Plugins", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let plugins = state.plugins().list().await.map_err(plugin_error)?;
    Ok(Json(
        json!({ "plugins": plugins, "permissions": permissions() }),
    ))
}

#[utoipa::path(
    post,
    path = "/",
    tag = "plugins",
    operation_id = "plugins_install",
    summary = "Install a plugin from its manifest; the signing secret is returned once",
    description = "Needs `apps:write`, `plugins:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 201, description = "Installed", body = Object)),
    security(("api_token" = ["apps:write", "plugins:manage"]), ("session" = [], "csrf" = [])),
)]
async fn install(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Json(body): Json<Install>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    caller.0.require(Permission::PluginsManage)?;
    let (plugin, secret) = state
        .plugins()
        .install(&body, &caller.0.audit_actor(&ctx))
        .await
        .map_err(plugin_error)?;
    tracing::info!(plugin = %plugin.id, version = %plugin.version, "plugin installed");
    Ok((
        StatusCode::CREATED,
        Json(json!({ "plugin": plugin, "secret": secret })),
    ))
}

#[utoipa::path(
    get,
    path = "/{id}",
    tag = "plugins",
    operation_id = "plugins_detail",
    summary = "One plugin with its manifest",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Plugin", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn detail(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let plugin = state.plugins().get(&id).await.map_err(plugin_error)?;
    Ok(Json(json!({ "plugin": plugin })))
}

#[utoipa::path(
    patch,
    path = "/{id}",
    tag = "plugins",
    operation_id = "plugins_update",
    summary = "Upgrade a plugin's manifest, or change its endpoint, granted permissions or enabled flag",
    description = "Needs `apps:write`, `plugins:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Updated", body = Object)),
    security(("api_token" = ["apps:write", "plugins:manage"]), ("session" = [], "csrf" = [])),
)]
async fn update(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path(id): Path<String>,
    Json(body): Json<PluginPatch>,
) -> ApiResult<Json<Value>> {
    caller.0.require(Permission::PluginsManage)?;
    let plugin = state
        .plugins()
        .update(&id, &body, &caller.0.audit_actor(&ctx))
        .await
        .map_err(plugin_error)?;
    Ok(Json(json!({ "plugin": plugin })))
}

#[utoipa::path(
    delete,
    path = "/{id}",
    tag = "plugins",
    operation_id = "plugins_uninstall",
    summary = "Uninstall a plugin; its invocations are kept",
    description = "Needs `apps:write`, `plugins:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 204, description = "Uninstalled")),
    security(("api_token" = ["apps:write", "plugins:manage"]), ("session" = [], "csrf" = [])),
)]
async fn uninstall(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    caller.0.require(Permission::PluginsManage)?;
    state
        .plugins()
        .uninstall(&id, &caller.0.audit_actor(&ctx))
        .await
        .map_err(plugin_error)?;
    tracing::info!(plugin = %id, "plugin uninstalled");
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/{id}/rotate-secret",
    tag = "plugins",
    operation_id = "plugins_rotate",
    summary = "Rotate the signing secret; the new one is returned once",
    description = "Needs `apps:write`, `plugins:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "New secret", body = Object)),
    security(("api_token" = ["apps:write", "plugins:manage"]), ("session" = [], "csrf" = [])),
)]
async fn rotate(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    caller.0.require(Permission::PluginsManage)?;
    let secret = state
        .plugins()
        .rotate_secret(&id, &caller.0.audit_actor(&ctx))
        .await
        .map_err(plugin_error)?;
    Ok(Json(json!({ "secret": secret })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InvocationsQuery {
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/{id}/invocations",
    tag = "plugins",
    operation_id = "plugins_invocations",
    summary = "Recent invocations of a plugin and their results",
    description = "Needs `apps:read`, `plugins:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("limit" = Option<String>, Query, description = "Most rows to return")),
    responses((status = 200, description = "Invocations", body = Object)),
    security(("api_token" = ["apps:read", "plugins:manage"]), ("session" = [])),
)]
async fn invocations(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<InvocationsQuery>,
) -> ApiResult<Json<Value>> {
    caller.0.require(Permission::PluginsManage)?;
    let invocations = state
        .plugins()
        .invocations(&id, q.limit.unwrap_or(50))
        .await
        .map_err(plugin_error)?;
    Ok(Json(json!({ "invocations": invocations })))
}
