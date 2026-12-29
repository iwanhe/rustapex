//! Platform API: application deployments and the environment (E10-006, E10-007; ADR-0033,
//! ADR-0034).
//!
//! ```text
//! GET  /api/v1/environment                       name and whether deployments need approval
//! POST /api/v1/deployments                       deploy a package (`*.rpx.json` body, or
//!                                                {"package": …, "promoted_from": {…}})
//! GET  /api/v1/deployments?application=&status=&kind=&limit=   newest first
//! GET  /api/v1/deployments/{id}                  one deployment
//! GET  /api/v1/deployments/{id}/package          the package it carried, as sent
//! POST /api/v1/deployments/{id}/approve          {"comment"?} approve and run a pending one
//! POST /api/v1/deployments/{id}/reject           {"comment"?} reject (or withdraw) a pending one
//! ```
//!
//! Deploying runs the package's SQL scripts against the application's datasources, so it needs
//! `apps:deploy` (ADMIN). Where the environment needs approval (`RUSTAPEX_DEPLOY_APPROVAL=
//! required`), a deployment answers 202 with status `pending` and runs only once another user
//! with `deployments:approve` approves it; the requester may withdraw it with `reject`. Reading
//! needs `apps:read`. A package that does not verify is refused with 422 `invalid_package`,
//! invalid metadata with 422 `invalid_metadata`; a deployment that stops is recorded and
//! answered with 422 `deployment_failed` (or the error that stopped it); a deployment of the
//! same application already running, or already waiting for approval, answers 409.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::{Json, middleware};
use rustapex_auth::Permission;
use rustapex_metadata::package::{Package, PackageError};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::authz::{Audit, Caller};
use crate::deploy::{self, ListFilter, Request};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(detail))
        .routes(routes!(package))
        .routes(routes!(approve))
        .routes(routes!(reject))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

pub fn environment_router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(environment))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

#[utoipa::path(
    get,
    path = "/",
    tag = "environment",
    operation_id = "environment_environment",
    summary = "This server's environment name and approval mode",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Environment", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn environment(State(state): State<AppState>) -> Json<Value> {
    let env = state.environment_config();
    Json(json!({
        "name": env.name,
        "deploy_approval": if env.deploy_approval { "required" } else { "none" },
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Where a promoted package was deployed before.
#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct PromotedFrom {
    environment: String,
    deployment: Uuid,
}

fn require_json(headers: &HeaderMap) -> ApiResult<()> {
    if let Some(ct) = headers.get(header::CONTENT_TYPE)
        && !ct
            .to_str()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .starts_with("application/json")
    {
        return Err(ApiError::UnsupportedMediaType(
            "a deployment package is sent as application/json".to_owned(),
        ));
    }
    Ok(())
}

fn status_of(d: &deploy::Deployment) -> StatusCode {
    if d.status == "pending" {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    }
}

#[utoipa::path(
    post,
    path = "/",
    tag = "deployments",
    operation_id = "deployments_create",
    summary = "Deploy a package (pending approval in a protected environment)",
    description = "Needs `apps:write`, `apps:deploy` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Deployed", body = Object), (status = 202, description = "Waiting for approval", body = Object)),
    security(("api_token" = ["apps:write", "apps:deploy"]), ("session" = [], "csrf" = [])),
)]
async fn create(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    headers: HeaderMap,
    body: String,
) -> ApiResult<(StatusCode, Json<Value>)> {
    caller.require(Permission::AppsDeploy)?;
    require_json(&headers)?;
    let invalid = |m: String| ApiError::InvalidPackage(format!("not a RustAPEX package: {m}"));
    let mut value: Value = serde_json::from_str(&body).map_err(|e| invalid(e.to_string()))?;
    // A bare package, or {"package": …, "promoted_from": …} from `rustapex app promote`.
    let (package_value, promoted_from) = if value.get("format").is_some() {
        (value, None)
    } else {
        let promoted = value
            .get_mut("promoted_from")
            .map(Value::take)
            .filter(|v| !v.is_null())
            .map(serde_json::from_value::<PromotedFrom>)
            .transpose()
            .map_err(|e| ApiError::BadRequest(format!("promoted_from: {e}")))?;
        if let Some(p) = &promoted
            && (p.environment.is_empty() || p.environment.len() > crate::environment::MAX_NAME_LEN)
        {
            return Err(ApiError::BadRequest(
                "promoted_from.environment must be 1 to 63 characters".to_owned(),
            ));
        }
        if let Some(obj) = value.as_object()
            && let Some(extra) = obj
                .keys()
                .find(|k| !matches!(k.as_str(), "package" | "promoted_from"))
        {
            return Err(invalid(format!("unknown field `{extra}`")));
        }
        let package = value
            .get_mut("package")
            .map(Value::take)
            .unwrap_or_default();
        (
            package,
            promoted
                .map(|p| serde_json::to_value(p).map_err(|e| ApiError::Internal(e.into())))
                .transpose()?,
        )
    };
    let (package, validated) =
        Package::from_json(&package_value.to_string()).map_err(|e| match e {
            PackageError::Metadata(v) => ApiError::Invalid(v.issues),
            other => ApiError::InvalidPackage(other.to_string()),
        })?;
    let request = Request::Package {
        package: &package,
        validated: &validated,
        promoted_from,
    };
    let d = deploy::request(&state, request, &caller, &ctx).await?;
    Ok((status_of(&d), Json(json!({ "deployment": d }))))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    application: Option<String>,
    status: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/",
    tag = "deployments",
    operation_id = "deployments_list",
    summary = "Deployment history",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("application" = Option<String>, Query, description = "Application slug"), ("status" = Option<String>, Query, description = "Deployment status, e.g. `pending`"), ("kind" = Option<String>, Query, description = "`package` or `rollback`"), ("limit" = Option<String>, Query, description = "Most rows to return")),
    responses((status = 200, description = "Deployments", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::BadRequest(
            "limit must be between 1 and 500".to_owned(),
        ));
    }
    let status = q.status.as_deref().filter(|s| !s.is_empty());
    if let Some(s) = status
        && !matches!(s, "pending" | "rejected" | "succeeded" | "failed")
    {
        return Err(ApiError::BadRequest(format!(
            "unknown status `{s}`; use pending, rejected, succeeded or failed"
        )));
    }
    let kind = q.kind.as_deref().filter(|s| !s.is_empty());
    if let Some(k) = kind
        && !matches!(k, "package" | "rollback")
    {
        return Err(ApiError::BadRequest(format!(
            "unknown kind `{k}`; use package or rollback"
        )));
    }
    let filter = ListFilter {
        slug: q.application.as_deref().filter(|s| !s.is_empty()),
        status,
        kind,
        limit,
    };
    let rows = deploy::list(state.pool(), &filter).await?;
    Ok(Json(json!({ "deployments": rows })))
}

#[utoipa::path(
    get,
    path = "/{id}",
    tag = "deployments",
    operation_id = "deployments_detail",
    summary = "One deployment",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Deployment", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn detail(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    Ok(Json(
        json!({ "deployment": deploy::get(state.pool(), id).await? }),
    ))
}

#[utoipa::path(
    get,
    path = "/{id}/package",
    tag = "deployments",
    operation_id = "deployments_package",
    summary = "The package a deployment carried, as sent",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Package", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn package(State(state): State<AppState>, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    Ok(Json(deploy::package(state.pool(), id).await?))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    comment: Option<String>,
}

fn decision(body: &str) -> ApiResult<Option<String>> {
    if body.trim().is_empty() {
        return Ok(None);
    }
    let d: Decision =
        serde_json::from_str(body).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let comment = d
        .comment
        .map(|c| c.trim().to_owned())
        .filter(|c| !c.is_empty());
    if comment.as_ref().is_some_and(|c| c.chars().count() > 2000) {
        return Err(ApiError::BadRequest(
            "comment must be at most 2000 characters".to_owned(),
        ));
    }
    Ok(comment)
}

#[utoipa::path(
    post,
    path = "/{id}/approve",
    tag = "deployments",
    operation_id = "deployments_approve",
    summary = "Approve and run a pending deployment (another user than the requester)",
    description = "Needs `apps:write`, `deployments:approve` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Option<Object>, content_type = "application/json"),
    responses((status = 200, description = "Approved and run", body = Object)),
    security(("api_token" = ["apps:write", "deployments:approve"]), ("session" = [], "csrf" = [])),
)]
async fn approve(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    Path(id): Path<Uuid>,
    body: String,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::DeploymentsApprove)?;
    let comment = decision(&body)?;
    let d = deploy::approve(&state, id, &caller, comment, &ctx).await?;
    Ok(Json(json!({ "deployment": d })))
}

#[utoipa::path(
    post,
    path = "/{id}/reject",
    tag = "deployments",
    operation_id = "deployments_reject",
    summary = "Reject or withdraw a pending deployment",
    description = "Needs `apps:write` (personal API token scopes, or the signed-in user’s platform roles).",
    request_body(content = Option<Object>, content_type = "application/json"),
    responses((status = 200, description = "Rejected", body = Object)),
    security(("api_token" = ["apps:write"]), ("session" = [], "csrf" = [])),
)]
async fn reject(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    Path(id): Path<Uuid>,
    body: String,
) -> ApiResult<Json<Value>> {
    let comment = decision(&body)?;
    let d = deploy::reject(&state, id, &caller, comment, &ctx).await?;
    Ok(Json(json!({ "deployment": d })))
}
