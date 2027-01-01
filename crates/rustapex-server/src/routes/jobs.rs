//! Background jobs for platform users (E11-004, E02-008).
//!
//! ```text
//! GET  /api/v1/jobs?status=dead&kind=app.job&application=purchase-request&limit=50   newest first
//! GET  /api/v1/jobs/{id}                                                  job and its trail
//! POST /api/v1/jobs/{id}/requeue   {"max_attempts": 3}                    a dead job runs again
//! ```
//!
//! Behind [`crate::authz::require_platform`]: any platform role may read (`apps:read`).
//! Queueing a dead job again needs `jobs:manage` too and is audited (`job_requeued`,
//! ADR-0049). Job payloads and errors are shown as stored, so jobs never carry credentials
//! (ADR-0026).

use axum::extract::{Path, Query, State};
use axum::{Extension, Json, middleware};
use rustapex_auth::Permission;
use rustapex_jobs::{JobError, JobStatus, RequeuedBy};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::authz::Caller;
use crate::error::{ApiError, ApiResult};
use crate::security::RequestContext;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub fn router(state: AppState) -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(detail))
        .routes(routes!(requeue))
        .route_layer(middleware::from_fn_with_state(
            state,
            crate::authz::require_platform,
        ))
}

fn job_error(e: JobError) -> ApiError {
    match e {
        JobError::NotFound(m) => ApiError::NotFound(m),
        JobError::Invalid(m) => ApiError::BadRequest(m),
        JobError::Conflict(m) => ApiError::Conflict(m),
        other => ApiError::Internal(other.into()),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    status: Option<String>,
    kind: Option<String>,
    /// An application's slug: only its jobs (ADR-0049).
    application: Option<String>,
    limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/",
    tag = "jobs",
    operation_id = "jobs_list",
    summary = "Background jobs",
    description = "Needs `apps:read` (personal API token scopes, or the signed-in user’s platform roles).",
    params(("status" = Option<String>, Query, description = "Job status"), ("kind" = Option<String>, Query, description = "Job kind"), ("application" = Option<String>, Query, description = "Only the jobs of this application (slug)"), ("limit" = Option<String>, Query, description = "Most rows to return")),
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
    let application = match q.application.as_deref().filter(|a| !a.is_empty()) {
        None => None,
        Some(slug) => {
            let ws = crate::store::default_workspace(state.pool()).await?;
            Some(
                crate::store::get_application(state.pool(), ws, slug)
                    .await?
                    .id,
            )
        }
    };
    let jobs = state
        .jobs()
        .list(status, kind, application, q.limit.unwrap_or(100))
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

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequeueBody {
    /// Attempts for the new run (1–100); omitted: the job's old budget.
    max_attempts: Option<i32>,
}

#[utoipa::path(
    post,
    path = "/{id}/requeue",
    tag = "jobs",
    operation_id = "jobs_requeue",
    summary = "Queue a dead job again",
    description = "Needs `apps:write`, `jobs:manage` (personal API token scopes, or the signed-in user’s platform roles). Only a dead job can be queued again: due now, its attempts counted afresh. Audited as `job_requeued`.",
    request_body(content = Object, description = "Optional `{\"max_attempts\": 1-100}`", content_type = "application/json"),
    responses((status = 200, description = "The job, queued", body = Object), (status = 409, description = "The job is not dead")),
    security(("api_token" = ["apps:write", "jobs:manage"]), ("session" = [], "csrf" = [])),
)]
async fn requeue(
    State(state): State<AppState>,
    caller: Caller,
    Extension(ctx): Extension<RequestContext>,
    Path(id): Path<String>,
    body: Option<Json<RequeueBody>>,
) -> ApiResult<Json<Value>> {
    caller.0.require(Permission::JobsManage)?;
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound(format!("unknown job `{id}`")))?;
    let body = body.map(|Json(b)| b).unwrap_or_default();
    let actor = caller.0.audit_actor(&ctx);
    let by = RequeuedBy {
        actor: &actor.name,
        ip_address: actor.ip_address.as_deref(),
        correlation_id: actor.correlation_id.as_deref(),
    };
    let job = state
        .jobs()
        .requeue(id, body.max_attempts, &by)
        .await
        .map_err(job_error)?;
    tracing::info!(job = %job.id, kind = %job.kind, actor = %actor.name, "dead job queued again");
    Ok(Json(json!({ "job": job })))
}
