//! Application role assignments (E07-005). Merged into the platform API router, so callers
//! are already authenticated and hold `apps:read` (GET) or `apps:write` (PUT/DELETE).
//!
//! ```text
//! GET    /api/v1/applications/{slug}/roles                          roles and their holders
//! PUT    /api/v1/applications/{slug}/roles/{role}/users/{username}  assign  (roles:manage)
//! DELETE /api/v1/applications/{slug}/roles/{role}/users/{username}  remove  (roles:manage)
//! ```
//!
//! Roles come from `application.security.roles` of the published version and are
//! synchronised on publish and rollback. Only active roles can be assigned; a retired role
//! can still be removed. Changes apply to the user's next request.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use rustapex_auth::{AuthError, Permission};
use serde_json::{Value, json};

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
        .routes(routes!(assign, unassign))
}

#[utoipa::path(
    get,
    path = "/{slug}/roles",
    tag = "roles",
    operation_id = "roles_list",
    summary = "Application roles and their holders",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Roles", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>, Path(slug): Path<String>) -> ApiResult<Json<Value>> {
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    let roles = state
        .roles()
        .list_application_roles(app_id)
        .await
        .map_err(role_error)?;
    Ok(Json(json!({ "slug": slug, "roles": roles })))
}

#[utoipa::path(
    put,
    path = "/{slug}/roles/{role}/users/{username}",
    tag = "roles",
    operation_id = "roles_assign",
    summary = "Give a user an application role",
    description = "Needs `apps:write`, `roles:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Already assigned", body = Object), (status = 201, description = "Assigned", body = Object)),
    security(("api_token" = ["apps:write", "roles:manage"]), ("session" = [], "csrf" = [])),
)]
async fn assign(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, role, username)): Path<(String, String, String)>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    caller.require(Permission::RolesManage)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    let assigned = state
        .roles()
        .assign(app_id, &role, &username, &caller.audit_actor(&ctx))
        .await
        .map_err(role_error)?;
    let status = if assigned {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(
            json!({ "slug": slug, "role": role, "username": username.trim().to_lowercase(), "assigned": true }),
        ),
    ))
}

#[utoipa::path(
    delete,
    path = "/{slug}/roles/{role}/users/{username}",
    tag = "roles",
    operation_id = "roles_unassign",
    summary = "Take an application role from a user",
    description = "Needs `apps:write`, `roles:manage` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 204, description = "Removed")),
    security(("api_token" = ["apps:write", "roles:manage"]), ("session" = [], "csrf" = [])),
)]
async fn unassign(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Extension(ctx): Extension<RequestContext>,
    Path((slug, role, username)): Path<(String, String, String)>,
) -> ApiResult<StatusCode> {
    caller.require(Permission::RolesManage)?;
    let ws = store::default_workspace(state.pool()).await?;
    let app_id = store::application_id(state.pool(), ws, &slug).await?;
    // Idempotent: removing a role the user does not hold is not an error.
    state
        .roles()
        .unassign(app_id, &role, &username, &caller.audit_actor(&ctx))
        .await
        .map_err(role_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) fn role_error(e: AuthError) -> ApiError {
    match e {
        AuthError::NotFound => ApiError::NotFound("user not found".to_owned()),
        AuthError::UnknownRole => ApiError::NotFound(
            "role not found: it must be declared in application.security.roles of the published version"
                .to_owned(),
        ),
        AuthError::RetiredRole => ApiError::Conflict(e.to_string()),
        other => crate::routes::auth::auth_error(other),
    }
}
