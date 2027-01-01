//! Workflow runtime API (E09-003): the approver's inbox, task decisions and submitting a
//! record for approval.
//!
//! ```text
//! GET  /api/v1/runtime/apps/{slug}/inbox                            open tasks for the viewer
//! POST /api/v1/runtime/apps/{slug}/tasks/{task}/decision            {decision, comment?}
//! POST /api/v1/runtime/apps/{slug}/workflows/{workflow}/submit      {key, comment?}
//! POST /api/v1/runtime/apps/{slug}/workflows/{workflow}/cancel      {key, comment?}
//! GET  /api/v1/runtime/apps/{slug}/page/workflow?path=/x            workflows of the page's record
//! POST /api/v1/runtime/apps/{slug}/page/workflow                    {path, workflow, action, comment?}
//! GET  /api/v1/runtime/apps/{slug}/page/workflow/history?path=/x&region=r   approval trail
//! GET  /api/v1/runtime/apps/{slug}/delegations                      given and received
//! POST /api/v1/runtime/apps/{slug}/delegations                      {delegate, starts_at, ends_at, comment?}
//! POST /api/v1/runtime/apps/{slug}/delegations/{id}/revoke
//! ```
//!
//! Delegation (E09-009): an approver hands their tasks of the application to another user for
//! a window. While it is active the delegate's inbox lists the delegator's tasks (marked
//! `on_behalf_of`) and the delegate may decide them; the trail and the audit record both
//! names. Delegations are never transitive, a delegate never decides their own request for
//! someone else, and only the delegator may revoke one. Inbox entries carry `due_at`,
//! `overdue` and `escalated` (step `sla`).
//!
//! `page/workflow/history` (E09-007) feeds a `workflow_history` region: the events of every
//! round of the region's workflow for the page's record, oldest first. It needs what the panel
//! needs plus the history region's own authorization; with no record open the trail is empty.
//!
//! The `page/workflow` pair (E09-004) acts on the record the viewer opened on a form page: the
//! key comes from the server-side page state (ADR-0013), never from the request, and the
//! viewer must be allowed to open the page and its form region. Every action that changes
//! state is written to `audit_logs` with the actor, the comment, the client IP and the request
//! id (`workflow_submit`, `workflow_approve`, …), in the transition's transaction.
//!
//! All three need a signed-in viewer (anonymous: 401) and an application with workflows (404
//! otherwise). The viewer's application roles are read fresh for every request (RBAC); the
//! engine decides who may act: a task is decided only by its assignee, so the inbox and the
//! decision endpoint can never be used on someone else's task (403). A task of another
//! application is not found (404). POSTs carry the session's CSRF token like every
//! state-changing request (ADR-0011).

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use rustapex_auth::UserStatus;
use rustapex_data::{AuditSink, DataChange, DataError, DataOperation, RecordAccess};
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{Page, RegionType, Workflow};
use rustapex_workflow::{
    Actor, Delegation, InboxItem, Instance, InstanceStatus, Outcome, Principal, TaskDecision,
    WorkflowError,
};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use super::auth::auth_error;
use super::form::{form_region, state_key};
use super::runtime::{Viewer, load, open_page, region_visible};
use crate::PlatformAuditSink;
use crate::error::{ApiError, ApiResult};
use crate::page_state;
use crate::security::RequestContext;
use crate::state::AppState;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(inbox))
        .routes(routes!(decide))
        .routes(routes!(submit))
        .routes(routes!(cancel))
        .routes(routes!(page_workflows, page_action))
        .routes(routes!(page_history))
        .routes(routes!(list_delegations, create_delegation))
        .routes(routes!(revoke_delegation))
}

type Context = Option<Extension<RequestContext>>;

/// The signed-in viewer as a workflow actor (with the request's IP and id for the audit);
/// anonymous viewers are asked to sign in. The users who delegated their tasks to the viewer
/// right now (E09-009) come with their current roles in the application, read fresh like the
/// viewer's; a disabled or deleted delegator lends nothing.
async fn actor(
    state: &AppState,
    application_id: Uuid,
    viewer: &Viewer,
    context: Context,
) -> ApiResult<Actor> {
    let identity = viewer.identity.as_ref().ok_or_else(|| {
        ApiError::AuthenticationRequired("sign in to see and act on your tasks".to_owned())
    })?;
    let ctx = context.map(|Extension(c)| c).unwrap_or_default();
    let mut delegators = Vec::new();
    for name in state
        .workflows()
        .delegators_of(
            application_id,
            &identity.username,
            OffsetDateTime::now_utc(),
        )
        .await
        .map_err(workflow_error)?
    {
        let Some(user) = state.users().find(&name).await.map_err(auth_error)? else {
            continue;
        };
        if user.status != UserStatus::Active {
            continue;
        }
        let roles = state
            .roles()
            .application_roles(user.id, application_id)
            .await
            .map_err(auth_error)?;
        delegators.push(Principal {
            username: user.username,
            roles: roles.into_iter().collect(),
        });
    }
    Ok(Actor {
        username: identity.username.clone(),
        roles: viewer.roles.iter().cloned().collect(),
        ip: ctx.ip.map(|ip| ip.to_string()),
        request_id: ctx.request_id,
        on_behalf: delegators,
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
        "due_at": task.due_at.map(rfc3339),
        "overdue": task.overdue_at(OffsetDateTime::now_utc()),
        "escalated": task.escalated_at.is_some(),
        "on_behalf_of": item.on_behalf_of,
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

#[utoipa::path(
    get,
    path = "/apps/{slug}/inbox",
    tag = "workflow",
    operation_id = "workflow_inbox",
    summary = "The viewer's open approval tasks",
    responses((status = 200, description = "Tasks", body = Object)),
    security(("session" = [])),
)]
async fn inbox(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    context: Context,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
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

#[utoipa::path(
    post,
    path = "/apps/{slug}/tasks/{task}/decision",
    tag = "workflow",
    operation_id = "workflow_decide",
    summary = "Approve, reject or return a task",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Decided", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn decide(
    State(state): State<AppState>,
    Path((slug, task_id)): Path<(String, String)>,
    context: Context,
    headers: HeaderMap,
    Json(body): Json<DecisionBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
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
struct RecordBody {
    key: String,
    comment: Option<String>,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/workflows/{workflow}/submit",
    tag = "workflow",
    operation_id = "workflow_submit",
    summary = "Start a workflow for a record",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Started", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn submit(
    State(state): State<AppState>,
    Path((slug, workflow_id)): Path<(String, String)>,
    context: Context,
    headers: HeaderMap,
    Json(body): Json<RecordBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    if let Some(wf) = def.workflow(&workflow_id) {
        require_record(&state, def, &viewer, wf, &body.key, Need::Write(&actor)).await?;
    }
    let outcome = state
        .workflows()
        .submit(
            app.application_id,
            &workflow_id,
            &body.key,
            &actor,
            body.comment.as_deref(),
        )
        .await
        .map_err(workflow_error)?;
    Ok(Json(outcome_body(def, &outcome)))
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/workflows/{workflow}/cancel",
    tag = "workflow",
    operation_id = "workflow_cancel",
    summary = "Cancel the running workflow of a record",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Cancelled", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn cancel(
    State(state): State<AppState>,
    Path((slug, workflow_id)): Path<(String, String)>,
    context: Context,
    headers: HeaderMap,
    Json(body): Json<RecordBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    require_workflows(def, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    if let Some(wf) = def.workflow(&workflow_id) {
        require_record(&state, def, &viewer, wf, &body.key, Need::Write(&actor)).await?;
    }
    let outcome = cancel_record(
        &state,
        app.application_id,
        &workflow_id,
        &body.key,
        &actor,
        body.comment.as_deref(),
    )
    .await?;
    Ok(Json(outcome_body(def, &outcome)))
}

/// What an action needs of the workflow's record.
#[derive(Debug, Clone, Copy)]
enum Need<'a> {
    /// Following its approval: the viewer must be able to read it.
    Read,
    /// Submitting or cancelling it, by this actor: they must be able to change it.
    Write(&'a Actor),
}

/// 404 unless the viewer may access the record of `workflow` (row policies, E07-012): nobody
/// submits, cancels or follows the approval of a record they cannot see. Submitting or
/// cancelling a record they may read but not change is refused with 403 and audited
/// (`row_denied`, E07-015). Deciding a task is different: the workflow gives an approver the
/// record, whatever their rows.
async fn require_record(
    state: &AppState,
    def: &ApplicationDefinition,
    viewer: &Viewer,
    workflow: &Workflow,
    key: &str,
    need: Need<'_>,
) -> ApiResult<()> {
    let subject = &workflow.subject;
    let rules = viewer.row_rules(def, &subject.datasource);
    if rules.is_empty() {
        return Ok(());
    }
    let ds = def.datasources.get(&subject.datasource).ok_or_else(|| {
        ApiError::NotFound(format!("datasource `{}` not found", subject.datasource))
    })?;
    let table = state
        .datasources()
        .describe(ds, subject.schema.as_deref(), &subject.table)
        .await
        .map_err(|e| {
            tracing::warn!(workflow = %workflow.id, error = %e, "subject catalogue lookup failed");
            ApiError::DatasourceUnavailable("the datasource is unavailable".to_owned())
        })?;
    let db = state.datasources().adapter(ds)?;
    let key = key.trim();
    let access =
        rustapex_data::record_access(db.as_ref(), &table, &subject.primary_key, key, &rules)
            .await?;
    match (access, need) {
        (RecordAccess::Hidden, _) => Err(ApiError::NotFound("record not found".to_owned())),
        (RecordAccess::ReadOnly, Need::Write(actor)) => {
            if let Some(identity) = &viewer.identity {
                let audit = PlatformAuditSink::new(
                    state.pool().clone(),
                    identity.workspace_id,
                    identity.application_id,
                    identity.username.clone(),
                )
                .with_actor_id(identity.user_id)
                .with_request(actor.request_id.clone(), actor.ip.clone());
                let change = DataChange {
                    operation: DataOperation::RowDenied,
                    table: format!("{}.{}", table.schema, table.name),
                    record_id: key.to_owned(),
                    old: None,
                    new: Some(serde_json::json!({ "workflow": workflow.id })),
                };
                if let Err(e) = audit.record(&change).await {
                    tracing::error!(error = %e, workflow = %workflow.id, "could not audit a denied workflow action");
                }
            }
            Err(DataError::RowDenied.into())
        }
        (RecordAccess::ReadOnly, Need::Read) | (RecordAccess::Writable, _) => Ok(()),
    }
}

/// A workflow action from a writing REST endpoint (E11-007, ADR-0048): the same checks as the
/// workflow buttons (a signed-in actor, a record they may change), then submit or cancel.
#[allow(clippy::too_many_arguments)]
pub(super) async fn rest_action(
    state: &AppState,
    app: &crate::metadata_cache::PublishedApp,
    viewer: &Viewer,
    context: Context,
    workflow_id: &str,
    key: &str,
    submit: bool,
    comment: Option<&str>,
) -> ApiResult<Value> {
    let def = &app.record.definition;
    let wf = def
        .workflow(workflow_id)
        .ok_or_else(|| ApiError::NotFound(format!("workflow `{workflow_id}` not found")))?;
    let actor = actor(state, app.application_id, viewer, context).await?;
    require_record(state, def, viewer, wf, key, Need::Write(&actor)).await?;
    let outcome = if submit {
        state
            .workflows()
            .submit(app.application_id, &wf.id, key, &actor, comment)
            .await
            .map_err(workflow_error)?
    } else {
        cancel_record(state, app.application_id, &wf.id, key, &actor, comment).await?
    };
    Ok(outcome_body(def, &outcome))
}

/// Cancels the running instance of a workflow for one record.
async fn cancel_record(
    state: &AppState,
    application_id: uuid::Uuid,
    workflow_id: &str,
    key: &str,
    actor: &Actor,
    comment: Option<&str>,
) -> ApiResult<Outcome> {
    let latest = state
        .workflows()
        .latest(application_id, workflow_id, key)
        .await
        .map_err(workflow_error)?
        .ok_or_else(|| ApiError::Conflict("this record is not in approval".to_owned()))?;
    // A cancel already done by this user is replayed by the engine; anything else that is
    // not running cannot be cancelled.
    if latest.status != InstanceStatus::Running && latest.status != InstanceStatus::Cancelled {
        return Err(ApiError::Conflict(format!(
            "this record is already {}",
            latest.status.as_str()
        )));
    }
    state
        .workflows()
        .cancel(latest.id, actor, comment)
        .await
        .map_err(workflow_error)
}

// --- the workflows of a form page's record (E09-004) ------------------------------------

/// Workflows whose subject is the table of the page's form region.
fn page_workflows_of<'d>(def: &'d ApplicationDefinition, page: &Page) -> Vec<&'d Workflow> {
    let Some(source) = form_region(page).and_then(|r| r.table_source()) else {
        return Vec::new();
    };
    def.workflows
        .iter()
        .filter(|w| {
            w.subject.datasource == source.datasource
                && w.subject.table == source.table
                && w.subject.schema == source.schema
        })
        .collect()
}

/// The page, its workflows and the record the viewer has open on it.
struct PageRecord<'d> {
    page: &'d Page,
    workflows: Vec<&'d Workflow>,
    key: Option<String>,
}

async fn page_record<'d>(
    state: &AppState,
    def: &'d ApplicationDefinition,
    viewer: &Viewer,
    path: &str,
) -> ApiResult<PageRecord<'d>> {
    let identity = viewer.identity.as_ref().ok_or_else(|| {
        ApiError::AuthenticationRequired("sign in to use the workflow of this page".to_owned())
    })?;
    let page = open_page(def, Some(path), viewer)?;
    let workflows = page_workflows_of(def, page);
    if let Some(region) = form_region(page)
        && !region_visible(page, &region.id, viewer)
    {
        return Err(viewer.denied("region"));
    }
    let key = page_state::load(state.pool(), state_key(identity, page))
        .await?
        .and_then(|s| s.record_key);
    // The record was accessible when it was opened; the viewer's rows may have changed since.
    if let (Some(key), Some(wf)) = (&key, workflows.first()) {
        require_record(state, def, viewer, wf, key, Need::Read).await?;
    }
    Ok(PageRecord {
        page,
        workflows,
        key,
    })
}

fn may_start(wf: &Workflow, actor: &Actor) -> bool {
    wf.start.roles.is_empty() || wf.start.roles.iter().any(|r| actor.has_role(r))
}

fn record_status(
    def: &ApplicationDefinition,
    wf: &Workflow,
    latest: Option<&Instance>,
    key: Option<&str>,
    actor: &Actor,
) -> Value {
    let status = latest.map(|i| i.status);
    let resubmittable = matches!(
        status,
        None | Some(InstanceStatus::Returned | InstanceStatus::Cancelled)
    );
    json!({
        "id": wf.id,
        "name": wf.name,
        "status": status,
        "current_step": latest.map(|i| i.current_step.clone()),
        "current_step_name": latest.map(|i| step_name(def, &wf.id, &i.current_step)),
        "submitted_by": latest.map(|i| i.started_by.clone()),
        "can_submit": key.is_some() && resubmittable && may_start(wf, actor),
        "can_cancel": latest.is_some_and(|i| {
            i.status == InstanceStatus::Running && i.started_by == actor.username
        }),
    })
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    path: String,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/page/workflow",
    tag = "workflow",
    operation_id = "workflow_page_workflows",
    summary = "Workflows of a page and the state of the open record",
    params(("path" = Option<String>, Query, description = "Page path")),
    responses((status = 200, description = "Workflows", body = Object)),
    security(("session" = [])),
)]
async fn page_workflows(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<PageQuery>,
    context: Context,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    let record = page_record(&state, def, &viewer, &q.path).await?;
    let mut workflows = Vec::new();
    for wf in &record.workflows {
        let latest = match &record.key {
            Some(key) => state
                .workflows()
                .latest(app.application_id, &wf.id, key)
                .await
                .map_err(workflow_error)?,
            None => None,
        };
        workflows.push(record_status(
            def,
            wf,
            latest.as_ref(),
            record.key.as_deref(),
            &actor,
        ));
    }
    Ok(Json(json!({
        "page": record.page.id,
        "key": record.key,
        "workflows": workflows,
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PageActionBody {
    path: String,
    workflow: String,
    action: String,
    comment: Option<String>,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/page/workflow",
    tag = "workflow",
    operation_id = "workflow_page_action",
    summary = "Submit or cancel a workflow from a page",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 200, description = "Done", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn page_action(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    context: Context,
    headers: HeaderMap,
    Json(body): Json<PageActionBody>,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    let record = page_record(&state, def, &viewer, &body.path).await?;
    let wf = record
        .workflows
        .iter()
        .find(|w| w.id == body.workflow)
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "workflow `{}` does not apply to this page",
                body.workflow
            ))
        })?;
    let key = record.key.as_deref().ok_or_else(|| {
        ApiError::BadRequest("save the record before submitting it for approval".to_owned())
    })?;
    require_record(&state, def, &viewer, wf, key, Need::Write(&actor)).await?;
    let comment = body.comment.as_deref();
    let outcome = match body.action.as_str() {
        "submit" => state
            .workflows()
            .submit(app.application_id, &wf.id, key, &actor, comment)
            .await
            .map_err(workflow_error)?,
        "cancel" => cancel_record(&state, app.application_id, &wf.id, key, &actor, comment).await?,
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown action `{other}`; use submit or cancel"
            )));
        }
    };
    Ok(Json(outcome_body(def, &outcome)))
}

// --- the approval history of a form page's record (E09-007) -----------------------------

#[derive(Debug, Deserialize)]
struct HistoryQuery {
    path: String,
    region: String,
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/page/workflow/history",
    tag = "workflow",
    operation_id = "workflow_page_history",
    summary = "Workflow history of the open record",
    params(("path" = Option<String>, Query, description = "Page path"), ("region" = Option<String>, Query, description = "Region id")),
    responses((status = 200, description = "History", body = Object)),
    security(("session" = [])),
)]
async fn page_history(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(q): Query<HistoryQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    let def = &app.record.definition;
    let record = page_record(&state, def, &viewer, &q.path).await?;
    let region = record
        .page
        .all_regions()
        .find(|r| r.id == q.region && r.kind == RegionType::WorkflowHistory)
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "page `{}` has no workflow history region `{}`",
                record.page.id, q.region
            ))
        })?;
    if !region_visible(record.page, &region.id, &viewer) {
        return Err(viewer.denied("region"));
    }
    let wf = region
        .workflow
        .as_deref()
        .and_then(|id| record.workflows.iter().find(|w| w.id == id))
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "region `{}` names no workflow of this page",
                region.id
            ))
        })?;
    let events = match &record.key {
        Some(key) => state
            .workflows()
            .history(app.application_id, &wf.id, key)
            .await
            .map_err(workflow_error)?,
        None => Vec::new(),
    };
    let mut rounds: Vec<Uuid> = Vec::new();
    let entries: Vec<Value> = events
        .iter()
        .map(|e| {
            let round = match rounds.iter().position(|i| *i == e.instance_id) {
                Some(n) => n + 1,
                None => {
                    rounds.push(e.instance_id);
                    rounds.len()
                }
            };
            json!({
                "at": rfc3339(e.created_at),
                "actor": e.actor,
                "action": e.action,
                "comment": e.comment,
                "on_behalf_of": e.on_behalf_of,
                "from_step": e.from_step,
                "from_step_name": e.from_step.as_deref().map(|s| step_name(def, &wf.id, s)),
                "to_step": e.to_step,
                "to_step_name": e.to_step.as_deref().map(|s| step_name(def, &wf.id, s)),
                "round": round,
            })
        })
        .collect();
    Ok(Json(json!({
        "page": record.page.id,
        "region": region.id,
        "workflow": wf.id,
        "workflow_name": wf.name,
        "key": record.key,
        "entries": entries,
    })))
}

// --- delegation (E09-009) ------------------------------------------------------------------

fn delegation_entry(d: &Delegation, viewer: &str, now: OffsetDateTime) -> Value {
    json!({
        "id": d.id,
        "delegator": d.delegator,
        "delegate": d.delegate,
        "starts_at": rfc3339(d.starts_at),
        "ends_at": rfc3339(d.ends_at),
        "comment": d.comment,
        "direction": if d.delegator == viewer { "given" } else { "received" },
        "active": d.active_at(now),
        "revoked": d.revoked_at.is_some(),
    })
}

#[utoipa::path(
    get,
    path = "/apps/{slug}/delegations",
    tag = "workflow",
    operation_id = "workflow_list_delegations",
    summary = "The viewer's delegations",
    responses((status = 200, description = "Delegations", body = Object)),
    security(("session" = [])),
)]
async fn list_delegations(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    context: Context,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    require_workflows(&app.record.definition, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    let now = OffsetDateTime::now_utc();
    let list = state
        .workflows()
        .delegations(app.application_id, &actor.username)
        .await
        .map_err(workflow_error)?;
    Ok(Json(json!({
        "delegations": list
            .iter()
            .map(|d| delegation_entry(d, &actor.username, now))
            .collect::<Vec<_>>(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DelegationBody {
    delegate: String,
    #[serde(with = "time::serde::rfc3339")]
    starts_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    ends_at: OffsetDateTime,
    comment: Option<String>,
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/delegations",
    tag = "workflow",
    operation_id = "workflow_create_delegation",
    summary = "Delegate approvals to another user for a period",
    request_body(content = Object, content_type = "application/json"),
    responses((status = 201, description = "Created", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn create_delegation(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    context: Context,
    headers: HeaderMap,
    Json(body): Json<DelegationBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    require_workflows(&app.record.definition, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    // The delegate must be an active platform user.
    let delegate = body.delegate.trim().to_lowercase();
    match state.users().find(&delegate).await.map_err(auth_error)? {
        Some(user) if user.status == UserStatus::Active => {}
        _ => {
            return Err(ApiError::BadRequest(format!(
                "`{delegate}` is not an active user"
            )));
        }
    }
    let d = state
        .workflows()
        .delegate(
            app.application_id,
            &actor,
            &delegate,
            body.starts_at,
            body.ends_at,
            body.comment.as_deref(),
        )
        .await
        .map_err(workflow_error)?;
    Ok((
        StatusCode::CREATED,
        Json(delegation_entry(
            &d,
            &actor.username,
            OffsetDateTime::now_utc(),
        )),
    ))
}

#[utoipa::path(
    post,
    path = "/apps/{slug}/delegations/{id}/revoke",
    tag = "workflow",
    operation_id = "workflow_revoke_delegation",
    summary = "Revoke a delegation",
    responses((status = 200, description = "Revoked", body = Object)),
    security(("session" = [], "csrf" = [])),
)]
async fn revoke_delegation(
    State(state): State<AppState>,
    Path((slug, id)): Path<(String, String)>,
    context: Context,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let (app, viewer) = load(&state, &slug, &headers).await?;
    require_workflows(&app.record.definition, &slug)?;
    let actor = actor(&state, app.application_id, &viewer, context).await?;
    let id = Uuid::parse_str(&id)
        .map_err(|_| ApiError::NotFound(format!("unknown delegation `{id}`")))?;
    let d = state
        .workflows()
        .revoke_delegation(app.application_id, id, &actor)
        .await
        .map_err(workflow_error)?;
    Ok(Json(delegation_entry(
        &d,
        &actor.username,
        OffsetDateTime::now_utc(),
    )))
}
