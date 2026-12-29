//! Background jobs, read-only, for platform users (E11-004).
//!
//! ```text
//! GET /api/v1/jobs?status=dead&kind=workflow.escalate_overdue&limit=50   newest first
//! GET /api/v1/jobs/{id}                                                   job and its trail
//! ```
//!
//! Behind [`crate::authz::require_platform`]: any platform role may read (`apps:read`). Job
//! payloads and errors are shown as stored, so jobs never carry credentials (ADR-0026).

use axum::extract::{Path, Query, State};
use axum::{Json, middleware};
use rustapex_jobs::{JobError, JobStatus};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(detail))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

fn job_error(e: JobError) -> ApiError {
    match e {
        JobError::NotFound(m) => ApiError::NotFound(m),
        JobError::Invalid(m) => ApiError::BadRequest(m),
        other => ApiError::Internal(other.into()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    status: Option<String>,
    kind: Option<String>,
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/",
    tag = "jobs",
    operation_id = "jobs_list",
    summary = "Background jobs",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("status" = Option<String>, Query, description = "Job status"), ("kind" = Option<String>, Query, description = "Job kind"), ("limit" = Option<String>, Query, description = "Most rows to return")),
    responses((status = 200, description = "Jobs", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn list(State(state): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<Value>> {
    let status = match q.status.as_deref() {
        None | Some("") => None,
        Some(s) => Some(JobStatus::parse(s).ok_or_else(|| {
            ApiError::BadRequest(format!(
                "unknown job status `{s}`; use queued, running, succeeded or dead"
            ))
        })?),
    };
    let kind = q.kind.as_deref().filter(|k| !k.is_empty());
    let jobs = state
        .jobs()
        .list(status, kind, q.limit.unwrap_or(100))
        .await
        .map_err(job_error)?;
    Ok(Json(json!({ "jobs": jobs })))
}

#[utoipa::path(
    get,
    path = "/{id}",
    tag = "jobs",
    operation_id = "jobs_detail",
    summary = "One background job",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    responses((status = 200, description = "Job", body = Object)),
    security(("api_token" = ["apps:read"]), ("session" = [])),
)]
async fn detail(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound(format!("unknown job `{id}`")))?;
    let job = state.jobs().get(id).await.map_err(job_error)?;
    let events = state.jobs().events(id).await.map_err(job_error)?;
    Ok(Json(json!({ "job": job, "events": events })))
}
