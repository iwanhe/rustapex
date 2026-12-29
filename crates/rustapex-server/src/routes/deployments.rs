//! Platform API: application deployments (E10-006, ADR-0033).
//!
//! ```text
//! POST /api/v1/deployments                       deploy a package (`*.rpx.json` body)
//! GET  /api/v1/deployments?application=slug&limit=50   deployments, newest first
//! ```
//!
//! Deploying runs the package's SQL scripts against the application's datasources, so it needs
//! the `apps:deploy` permission (ADMIN). Listing needs `apps:read`. A package that does not
//! verify is refused with 422 `invalid_package`, invalid metadata with 422 `invalid_metadata`;
//! a deployment that stops (a failing or changed script, a catalogue mismatch) is recorded and
//! answered with 422 `deployment_failed` (or the error that stopped it); a deployment of the same
//! application already running answers 409.

use axum::extract::{Query, State};
use axum::http::{HeaderMap, header};
use axum::routing::get;
use axum::{Json, Router, middleware};
use rustapex_auth::Permission;
use rustapex_metadata::package::{Package, PackageError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::authz::{Audit, Caller};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/", get(list).post(deploy))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

async fn deploy(
    State(state): State<AppState>,
    Caller(caller): Caller,
    Audit(ctx): Audit,
    headers: HeaderMap,
    body: String,
) -> ApiResult<Json<Value>> {
    caller.require(Permission::AppsDeploy)?;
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
    let (package, validated) = Package::from_json(&body).map_err(|e| match e {
        PackageError::Metadata(v) => ApiError::Invalid(v.issues),
        other => ApiError::InvalidPackage(other.to_string()),
    })?;
    let deployment = crate::deploy::deploy(&state, &package, &validated, &ctx).await?;
    Ok(Json(json!({ "deployment": deployment })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    application: Option<String>,
    limit: Option<i64>,
}

async fn list(State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let limit = q.limit.unwrap_or(50);
    if !(1..=500).contains(&limit) {
        return Err(ApiError::BadRequest(
            "limit must be between 1 and 500".to_owned(),
        ));
    }
    let slug = q.application.as_deref().filter(|s| !s.is_empty());
    let rows = crate::deploy::list(state.pool(), slug, limit).await?;
    Ok(Json(json!({ "deployments": rows })))
}
