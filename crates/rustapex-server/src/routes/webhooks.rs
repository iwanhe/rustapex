//! Outgoing webhooks of an application (E11-003, ADR-0028). Merged into the platform API
//! router, so callers are authenticated and hold `apps:read` (GET) or `apps:write`; every
//! route also needs `webhooks:manage` (ADMIN).
//!
//! ```text
//! GET    /api/v1/applications/{slug}/webhooks                        list (no secrets)
//! POST   /api/v1/applications/{slug}/webhooks                        register; returns the secret once
//! GET    /api/v1/applications/{slug}/webhooks/{id}                   one webhook
//! PATCH  /api/v1/applications/{slug}/webhooks/{id}                   url, events, description, enabled
//! DELETE /api/v1/applications/{slug}/webhooks/{id}                   delete with its deliveries
//! POST   /api/v1/applications/{slug}/webhooks/{id}/rotate-secret     new secret, returned once
//! POST   /api/v1/applications/{slug}/webhooks/{id}/ping              queue a `ping` delivery
//! GET    /api/v1/applications/{slug}/webhooks/{id}/deliveries?limit= newest first
//! ```
//!
//! URLs are checked against the outbound policy when registered and again on every request.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use rustapex_auth::Permission;
use rustapex_webhooks::{EVENT_TYPES, NewWebhook, WebhookError, WebhookPatch};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::authz::Caller;
use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::state::AppState;
use crate::store;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(detail, update, remove))
        .routes(routes!(rotate))
        .routes(routes!(ping))
        .routes(routes!(deliveries))
}

fn webhook_error(e: WebhookError) -> ApiError {
    match e {
        WebhookError::Invalid(m) => ApiError::BadRequest(m),
        WebhookError::NotFound => ApiError::NotFound("webhook not found".to_owned()),
        WebhookError::Conflict(m) => ApiError::Conflict(m),
        other => ApiError::Internal(other.into()),
    }
}

/// The application's id, after checking the caller may manage its webhooks.
async fn application(state: &AppState, caller: &Caller, slug: &str) -> ApiResult<Uuid> {
    caller.0.require(Permission::WebhooksManage)?;
    let ws = store::default_workspace(state.pool()).await?;
    store::application_id(state.pool(), ws, slug).await
}

fn webhook_id(id: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| ApiError::NotFound("webhook not found".to_owned()))
}

#[utoipa::path(
    get,
    path = "/{slug}/webhooks",
    tag = "webhooks",
    operation_id = "webhooks_list",
    summary = "Webhooks of an application",
    description = "Needs `apps:read`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Webhooks", body = Object)),
    security(("api_token" = ["apps:read", "webhooks:manage"]), ("session" = [])),
)]
async fn list(
    State(state): State<AppState>,
    caller: Caller,
    Path(slug): Path<String>,
) -> ApiResult<Json<Value>> {
    let app = application(&state, &caller, &slug).await?;
    let hooks = state.webhooks().list(app).await.map_err(webhook_error)?;
    Ok(Json(
        json!({ "slug": slug, "webhooks": hooks, "events": EVENT_TYPES }),
    ))
}

#[utoipa::path(
    post,
    path = "/{slug}/webhooks",
    tag = "webhooks",
    operation_id = "webhooks_create",
    summary = "Register a webhook; the signing secret is returned once",
    description = "Needs `apps:write`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 201, description = "Created", body = Object)),
    security(("api_token" = ["apps:write", "webhooks:manage"]), ("session" = [], "csrf" = [])),
)]
async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path(slug): Path<String>,
    Json(body): Json<NewWebhook>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let app = application(&state, &caller, &slug).await?;
    let (hook, secret) = state
        .webhooks()
        .create(app, &body, &caller.0.audit_actor(&ctx))
        .await
        .map_err(webhook_error)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "webhook": hook, "secret": secret })),
    ))
}

#[utoipa::path(
    get,
    path = "/{slug}/webhooks/{id}",
    tag = "webhooks",
    operation_id = "webhooks_detail",
    summary = "One webhook",
    description = "Needs `apps:read`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Webhook", body = Object)),
    security(("api_token" = ["apps:read", "webhooks:manage"]), ("session" = [])),
)]
async fn detail(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let app = application(&state, &caller, &slug).await?;
    let hook = state
        .webhooks()
        .get(app, webhook_id(&id)?)
        .await
        .map_err(webhook_error)?;
    Ok(Json(json!({ "webhook": hook })))
}

#[utoipa::path(
    patch,
    path = "/{slug}/webhooks/{id}",
    tag = "webhooks",
    operation_id = "webhooks_update",
    summary = "Change a webhook",
    description = "Needs `apps:write`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Updated", body = Object)),
    security(("api_token" = ["apps:write", "webhooks:manage"]), ("session" = [], "csrf" = [])),
)]
async fn update(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, id)): Path<(String, String)>,
    Json(body): Json<WebhookPatch>,
) -> ApiResult<Json<Value>> {
    let app = application(&state, &caller, &slug).await?;
    let hook = state
        .webhooks()
        .update(app, webhook_id(&id)?, &body, &caller.0.audit_actor(&ctx))
        .await
        .map_err(webhook_error)?;
    Ok(Json(json!({ "webhook": hook })))
}

#[utoipa::path(
    delete,
    path = "/{slug}/webhooks/{id}",
    tag = "webhooks",
    operation_id = "webhooks_remove",
    summary = "Delete a webhook",
    description = "Needs `apps:write`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 204, description = "Deleted")),
    security(("api_token" = ["apps:write", "webhooks:manage"]), ("session" = [], "csrf" = [])),
)]
async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<StatusCode> {
    let app = application(&state, &caller, &slug).await?;
    state
        .webhooks()
        .delete(app, webhook_id(&id)?, &caller.0.audit_actor(&ctx))
        .await
        .map_err(webhook_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    post,
    path = "/{slug}/webhooks/{id}/rotate-secret",
    tag = "webhooks",
    operation_id = "webhooks_rotate",
    summary = "Rotate the signing secret; the new one is returned once",
    description = "Needs `apps:write`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "New secret", body = Object)),
    security(("api_token" = ["apps:write", "webhooks:manage"]), ("session" = [], "csrf" = [])),
)]
async fn rotate(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    let app = application(&state, &caller, &slug).await?;
    let secret = state
        .webhooks()
        .rotate_secret(app, webhook_id(&id)?, &caller.0.audit_actor(&ctx))
        .await
        .map_err(webhook_error)?;
    Ok(Json(json!({ "secret": secret })))
}

#[utoipa::path(
    post,
    path = "/{slug}/webhooks/{id}/ping",
    tag = "webhooks",
    operation_id = "webhooks_ping",
    summary = "Queue a test delivery",
    description = "Needs `apps:write`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 202, description = "Queued", body = Object)),
    security(("api_token" = ["apps:write", "webhooks:manage"]), ("session" = [], "csrf" = [])),
)]
async fn ping(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, id)): Path<(String, String)>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let app = application(&state, &caller, &slug).await?;
    let delivery = state
        .webhooks()
        .ping(app, webhook_id(&id)?)
        .await
        .map_err(webhook_error)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "delivery": delivery }))))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveriesQuery {
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/{slug}/webhooks/{id}/deliveries",
    tag = "webhooks",
    operation_id = "webhooks_deliveries",
    summary = "Recent deliveries and their results",
    description = "Needs `apps:read`, `webhooks:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Deliveries", body = Object)),
    security(("api_token" = ["apps:read", "webhooks:manage"]), ("session" = [])),
)]
async fn deliveries(
    State(state): State<AppState>,
    caller: Caller,
    Path((slug, id)): Path<(String, String)>,
    Query(q): Query<DeliveriesQuery>,
) -> ApiResult<Json<Value>> {
    let app = application(&state, &caller, &slug).await?;
    let deliveries = state
        .webhooks()
        .deliveries(app, webhook_id(&id)?, q.limit.unwrap_or(50))
        .await
        .map_err(webhook_error)?;
    Ok(Json(json!({ "deliveries": deliveries })))
}
