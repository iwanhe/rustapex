//! Workflow runtime API (E09-003): the approver's inbox, task decisions and submitting a
//! record for approval.
//!
//! ```text
//! GET  /api/v1/runtime/apps/{slug}/inbox                            open tasks for the viewer
//! POST /api/v1/runtime/apps/{slug}/tasks/{task}/decision            {decision, comment?}
//! POST /api/v1/runtime/apps/{slug}/workflows/{workflow}/submit      {key}
//! ```
//!
//! All three need a signed-in viewer (anonymous: 401) and an application with workflows (404
//! otherwise). The viewer's application roles are read fresh for every request (RBAC); the
//! engine decides who may act: a task is decided only by its assignee, so the inbox and the
//! decision endpoint can never be used on someone else's task (403). A task of another
//! application is not found (404). POSTs carry the session's CSRF token like every
//! state-changing request (ADR-0011).

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use rustapex_metadata::ApplicationDefinition;
use rustapex_workflow::{Actor, InboxItem, Outcome, TaskDecision, WorkflowError};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::runtime::{Viewer, load};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/apps/{slug}/inbox", get(inbox))
        .route("/apps/{slug}/tasks/{task}/decision", post(decide))
        .route("/apps/{slug}/workflows/{workflow}/submit", post(submit))
}

/// The signed-in viewer as a workflow actor; anonymous viewers are asked to sign in.
fn actor(viewer: &Viewer) -> ApiResult<Actor> {
    let identity = viewer.identity.as_ref().ok_or_else(|| {
        ApiError::AuthenticationRequired("sign in to see and act on your tasks".to_owned())
    })?;
    Ok(Actor {
        username: identity.username.clone(),
        roles: viewer.roles.iter().cloned().collect(),
    })
}

fn require_workflows(def: &ApplicationDefinition, slug: &str) -> ApiResult<()> {
    if def.workflows.is_empty() {
        return Err(ApiError::NotFound(format!(
            "application `{slug}` has no workflows"
        )));
    }
    Ok(())
}

/// Maps engine errors to API answers.
pub(crate) fn workflow_error(e: WorkflowError) -> ApiError {
    match e {
        WorkflowError::NotFound(m) => ApiError::NotFound(m),
        WorkflowError::NotAllowed(m) => ApiError::Forbidden(m),
        WorkflowError::InvalidTransition(m) => ApiError::Conflict(m),
        e @ (WorkflowError::AlreadyRunning | WorkflowError::AlreadyDecided { .. }) => {
            ApiError::Conflict(e.to_string())
        }
        WorkflowError::Invalid(m) => ApiError::BadRequest(m),
        WorkflowError::Datasource(e) => {
            tracing::warn!(error = %e, "workflow datasource call failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        }
        WorkflowError::Data(e) => ApiError::from(e),
        e @ (WorkflowError::Corrupt(_) | WorkflowError::Database(_)) => {
            ApiError::Internal(anyhow::Error::new(e))
        }
    }
}

fn workflow_name(def: &ApplicationDefinition, id: &str) -> String {
    def.workflow(id)
        .map_or_else(|| id.to_owned(), |w| w.name.clone())
}

fn step_name(def: &ApplicationDefinition, workflow: &str, step: &str) -> String {
    def.workflow(workflow)
        .and_then(|w| w.step(step))
        .and_then(|s| s.name.clone())
        .unwrap_or_else(|| step.to_owned())
}

/// RFC 3339 text: `json!` would write `time` values as arrays of numbers.
fn rfc3339(t: time::OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

fn inbox_entry(def: &ApplicationDefinition, item: &InboxItem) -> Value {
    let (task, instance) = (&item.task, &item.instance);
    // The record as submitted, without its status column: the snapshot predates the status
    // the workflow wrote, and the step already says where the request stands.
    let mut record = instance.payload.clone();
    if let (Some(map), Some(column)) = (
        record.as_object_mut(),
        def.workflow(&instance.workflow_id)
            .and_then(|w| w.subject.status_column.as_deref()),
    ) {
        map.remove(column);
    }
    json!({
        "task_id": task.id,
        "instance_id": instance.id,
        "workflow_id": instance.workflow_id,
        "workflow_name": workflow_name(def, &instance.workflow_id),
        "step_id": task.step_id,
        "step_name": step_name(def, &instance.workflow_id, &task.step_id),
        "key": instance.business_key,
        "submitted_by": instance.started_by,
        "submitted_at": rfc3339(instance.started_at),
        "assigned_at": rfc3339(task.created_at),
        "record": record,
    })
}

fn outcome_body(def: &ApplicationDefinition, o: &Outcome) -> Value {
    let i = &o.instance;
    json!({
        "instance": {
            "id": i.id,
            "workflow_id": i.workflow_id,
            "key": i.business_key,
            "status": i.status,
            "current_step": i.current_step,
            "current_step_name": step_name(def, &i.workflow_id, &i.current_step),
        },
        "open_task": o.open_task.as_ref().map(|t| json!({
            "id": t.id,
            "step_id": t.step_id,
            "assignee_role": t.assignee_role,
            "assignee_users": t.assignee_users,
        })),
        "replayed": o.replayed,
    })
}

async fn inbox(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&viewer)?;
    let items = state
        .workflows()
        .inbox(app.application_id, &actor)
        .await
        .map_err(workflow_error)?;
    let tasks: Vec<Value> = items.iter().map(|i| inbox_entry(def, i)).collect();
    Ok(Json(json!({ "tasks": tasks })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionBody {
    decision: String,
    comment: Option<String>,
}

async fn decide(
    State(state): State<AppState>,
    Path((slug, task_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<DecisionBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&viewer)?;
    let decision = match body.decision.as_str() {
        "approve" => TaskDecision::Approve,
        "reject" => TaskDecision::Reject,
        "return" => TaskDecision::Return,
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown decision `{other}`; use approve, reject or return"
            )));
        }
    };
    let not_found = || ApiError::NotFound(format!("task `{task_id}` not found"));
    let task_id = Uuid::parse_str(&task_id).map_err(|_| not_found())?;
    // A task of another application does not exist here.
    let item = match state.workflows().task(task_id).await {
        Ok(item) => item,
        Err(WorkflowError::NotFound(_)) => return Err(not_found()),
        Err(e) => return Err(workflow_error(e)),
    };
    if item.instance.application_id != app.application_id {
        return Err(not_found());
    }
    let outcome = state
        .workflows()
        .decide(task_id, decision, &actor, body.comment.as_deref())
        .await
        .map_err(workflow_error)?;
    Ok(Json(outcome_body(def, &outcome)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SubmitBody {
    key: String,
}

async fn submit(
    State(state): State<AppState>,
    Path((slug, workflow_id)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<SubmitBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&viewer)?;
    let outcome = state
        .workflows()
        .submit(app.application_id, &workflow_id, &body.key, &actor)
        .await
        .map_err(workflow_error)?;
    Ok(Json(outcome_body(def, &outcome)))
}
