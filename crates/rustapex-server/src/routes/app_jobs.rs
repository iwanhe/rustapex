//! Application jobs (E02-008, ADR-0049): the jobs an application declares in its metadata
//! (schema 1.11), queued on their schedule or by a writing endpoint, run by the server's
//! worker.
//!
//! - [`APP_JOB_SCHEDULE`], a platform schedule, queues the next slot of every scheduled job of
//!   every published application. The slot's dedupe key keeps one job per slot, however many
//!   replicas tick.
//! - An endpoint whose process is `enqueue` queues a run as the caller ([`enqueue`]): the
//!   caller holds one of the job's roles and its parameters pass the job's validations; the
//!   job and the audit record (`job_enqueued`) are written in one transaction.
//! - [`APP_JOB`] runs one: it reads the *published* version again, so a job that version no
//!   longer declares (rolled back, removed) or whose schedule changed is skipped. A scheduled
//!   run holds the job's roles and no user attributes (user name `job:<id>`); a queued run is
//!   the caller, with their roles and attributes read again, and needs one of the job's roles
//!   still. Then its process: a `write` through the form access (row policies, one
//!   transaction, audit), a `workflow` action as the workflow panel takes it, or a `plugin`
//!   invocation queued like a plugin step's.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rustapex_auth::UserStatus;
use rustapex_jobs::{Job, JobHandler, NewJob};
use rustapex_metadata::model::{JobDefinition, JobProcess, JobSchedule, RestWorkflowAction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

use super::rest::write::{self, WriteOperation, WriteSpec};
use super::runtime::{Identity, Viewer};
use crate::data_audit::PlatformAuditSink;
use crate::error::{ApiError, ApiResult};
use crate::metadata_cache::PublishedApp;
use crate::security::RequestContext;
use crate::state::AppState;

/// Runs one application job. Payload: see [`Payload`].
pub const APP_JOB: &str = "app.job";
/// Queues the next slot of every scheduled application job.
pub const APP_JOB_SCHEDULE: &str = "app.jobs.schedule";

/// What an [`APP_JOB`] carries: references and parameters, never credentials.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Payload {
    application_id: Uuid,
    job: String,
    #[serde(default)]
    parameters: Map<String, Value>,
    /// The caller of the endpoint that queued the run; `None` for a scheduled run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    run_as: Option<RunAs>,
    /// The schedule a scheduled run was queued under; the run is skipped if the published job
    /// has another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    schedule: Option<JobSchedule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RunAs {
    user_id: Uuid,
    username: String,
}

/// The slot after `now` of `schedule`: its number and when it starts. Slots are counted from
/// the Unix epoch and shifted by the offset.
#[must_use]
pub fn next_slot(schedule: JobSchedule, now: OffsetDateTime) -> (i64, OffsetDateTime) {
    let every = i64::from(schedule.every.max(1));
    let offset = i64::from(schedule.offset.unwrap_or(0));
    let slot = (now.unix_timestamp() - offset).div_euclid(every) + 1;
    let start =
        OffsetDateTime::from_unix_timestamp(slot.saturating_mul(every) + offset).unwrap_or(now);
    (slot, start)
}

/// The dedupe key of one slot of one job of one application.
fn slot_key(application_id: Uuid, job: &str, schedule: JobSchedule, slot: i64) -> String {
    format!(
        "{APP_JOB}:{application_id}:{job}@{}+{}#{slot}",
        schedule.every,
        schedule.offset.unwrap_or(0)
    )
}

/// Queues a run of `job_id` from an `enqueue` endpoint, as the caller. `values` are the
/// endpoint's parameters, typed; the job's validations run on them before anything is queued.
/// Answers `202` with the job's id.
pub(super) async fn enqueue(
    state: &AppState,
    app: &PublishedApp,
    viewer: &Viewer,
    identity: &Identity,
    job_id: &str,
    values: BTreeMap<String, Value>,
    ctx: &RequestContext,
) -> ApiResult<Response> {
    let job = app
        .record
        .definition
        .job(job_id)
        .ok_or_else(|| ApiError::NotFound(format!("job `{job_id}` not found")))?;
    if !holds_a_role(&viewer.roles, job) {
        return Err(ApiError::Forbidden(format!(
            "you do not have a role that runs job `{job_id}`"
        )));
    }
    write::check(&job.parameters, &job.validations, &values)?;
    let parameters: Map<String, Value> = values.into_iter().collect();
    let payload = Payload {
        application_id: app.application_id,
        job: job.id.clone(),
        parameters: parameters.clone(),
        run_as: Some(RunAs {
            user_id: identity.user_id,
            username: identity.username.clone(),
        }),
        schedule: None,
    };
    let payload = serde_json::to_value(&payload).map_err(|e| ApiError::Internal(e.into()))?;
    let attempts = i32::try_from(job.attempts(false)).unwrap_or(3);
    let mut tx = state.pool().begin().await?;
    let queued = rustapex_jobs::enqueue_in(
        &mut tx,
        NewJob::new(APP_JOB, payload)
            .attempts(attempts)
            .application(app.application_id),
    )
    .await
    .map_err(|e| match e {
        rustapex_jobs::JobError::Invalid(m) => ApiError::BadRequest(m),
        other => ApiError::Internal(other.into()),
    })?
    .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("the job was not queued")))?;
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, action, object_type, object_id, new_data,
             ip_address, correlation_id)
         values ($1, $2, $3, $4, 'job_enqueued', 'job', $5, $6, $7::inet, $8)",
    )
    .bind(rustapex_core::new_id())
    .bind(app.workspace_id)
    .bind(app.application_id)
    .bind(&identity.username)
    .bind(queued.id.to_string())
    .bind(json!({ "job": job.id, "parameters": parameters }))
    .bind(ctx.ip.map(|ip| ip.to_string()))
    .bind(ctx.request_id.as_deref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "job_id": queued.id, "job": job.id, "status": "queued" })),
    )
        .into_response())
}

fn holds_a_role(roles: &HashSet<String>, job: &JobDefinition) -> bool {
    job.roles.iter().any(|r| roles.contains(r))
}

/// Queues the next slot of every scheduled job of the published applications.
pub(crate) struct ScheduleAppJobs(pub AppState);

#[async_trait]
impl JobHandler for ScheduleAppJobs {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        let added = schedule_app_jobs(&self.0, OffsetDateTime::now_utc())
            .await
            .map_err(|e| format!("scheduling application jobs failed: {e}"))?;
        if added > 0 {
            tracing::debug!(added, "application job slots queued");
        }
        Ok(())
    }
}

/// Queues the slot after `now` of every scheduled job of every published application (an
/// existing slot adds nothing). Returns how many it added.
pub async fn schedule_app_jobs(state: &AppState, now: OffsetDateTime) -> ApiResult<usize> {
    let apps: Vec<(Uuid, String)> = sqlx::query_as(
        "select a.id, a.slug
           from applications a
           join application_versions v on v.id = a.published_version_id
          where a.status = 'published'
            and jsonb_typeof(v.definition -> 'jobs') = 'array'",
    )
    .fetch_all(state.pool())
    .await?;
    let mut added = 0;
    for (application_id, slug) in apps {
        let Some(app) = state
            .metadata_cache()
            .published(state.pool(), &slug)
            .await?
        else {
            continue;
        };
        for job in &app.record.definition.jobs {
            let Some(schedule) = job.schedule else {
                continue;
            };
            let (slot, start) = next_slot(schedule, now);
            let payload = Payload {
                application_id,
                job: job.id.clone(),
                parameters: Map::new(),
                run_as: None,
                schedule: Some(schedule),
            };
            let payload =
                serde_json::to_value(&payload).map_err(|e| ApiError::Internal(e.into()))?;
            let queued = state
                .jobs()
                .enqueue(
                    NewJob::new(APP_JOB, payload)
                        .at(start)
                        .dedupe(slot_key(application_id, &job.id, schedule, slot))
                        .attempts(i32::try_from(job.attempts(true)).unwrap_or(1))
                        .application(application_id),
                )
                .await
                .map_err(|e| ApiError::Internal(e.into()))?;
            if queued.is_some() {
                added += 1;
            }
        }
    }
    Ok(added)
}

/// Runs one [`APP_JOB`].
pub(crate) struct RunAppJob(pub AppState);

#[async_trait]
impl JobHandler for RunAppJob {
    async fn run(&self, job: &Job) -> Result<(), String> {
        let payload: Payload = serde_json::from_value(job.payload.clone())
            .map_err(|e| format!("the job payload is not an application job: {e}"))?;
        run(&self.0, &payload, job.id).await
    }
}

/// What one run did, for the log.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    /// Not run: the reason (the job is no longer published as it was queued).
    Skipped(&'static str),
}

async fn run(state: &AppState, p: &Payload, job_uuid: Uuid) -> Result<(), String> {
    match run_inner(state, p, job_uuid).await {
        Ok(Outcome::Done) => {
            tracing::info!(job = %p.job, application = %p.application_id, "application job ran");
            Ok(())
        }
        Ok(Outcome::Skipped(why)) => {
            tracing::info!(job = %p.job, application = %p.application_id, reason = why, "application job skipped");
            Ok(())
        }
        Err(e) => Err(message(e)),
    }
}

/// An error as the job trail shows it: never internals, which are logged instead.
fn message(e: ApiError) -> String {
    match e {
        ApiError::ValidationFailed(items) => {
            let parts: Vec<String> = items
                .iter()
                .map(|i| format!("{}: {}", i.item, i.message))
                .collect();
            format!("the parameters are not valid: {}", parts.join("; "))
        }
        ApiError::Internal(inner) => {
            tracing::error!(error = %inner, "application job failed");
            "internal error (see the server log)".to_owned()
        }
        other => other.to_string(),
    }
}

async fn run_inner(state: &AppState, p: &Payload, job_uuid: Uuid) -> ApiResult<Outcome> {
    let slug: Option<String> =
        sqlx::query_scalar("select slug from applications where id = $1 and status = 'published'")
            .bind(p.application_id)
            .fetch_optional(state.pool())
            .await?;
    let Some(slug) = slug else {
        return Ok(Outcome::Skipped("the application is not published"));
    };
    let Some(app) = state
        .metadata_cache()
        .published(state.pool(), &slug)
        .await?
    else {
        return Ok(Outcome::Skipped("the application is not published"));
    };
    let def = &app.record.definition;
    let Some(job) = def.job(&p.job) else {
        return Ok(Outcome::Skipped(
            "the published version does not declare the job",
        ));
    };
    let identity = |user_id: Uuid, username: String| Identity {
        user_id,
        username,
        session_id: Uuid::nil(),
        workspace_id: app.workspace_id,
        application_id: app.application_id,
    };
    let (viewer, email) = match &p.run_as {
        None => {
            if job.schedule.is_none() || job.schedule != p.schedule {
                return Ok(Outcome::Skipped(
                    "the published version runs the job on another schedule",
                ));
            }
            let viewer = Viewer {
                signed_in: true,
                roles: job.roles.iter().cloned().collect(),
                attributes: BTreeMap::new(),
                identity: Some(identity(Uuid::nil(), format!("job:{}", job.id))),
            };
            (viewer, None)
        }
        Some(run_as) => {
            let user = state
                .users()
                .get(run_as.user_id)
                .await
                .map_err(super::auth::auth_error)?
                .filter(|u| u.status == UserStatus::Active)
                .ok_or_else(|| {
                    ApiError::Forbidden(format!(
                        "`{}`, who queued the job, is no longer an active user",
                        run_as.username
                    ))
                })?;
            let roles = state
                .roles()
                .application_roles(user.id, app.application_id)
                .await
                .map_err(super::auth::auth_error)?;
            if !holds_a_role(&roles, job) {
                return Err(ApiError::Forbidden(format!(
                    "`{}` no longer holds a role that runs job `{}`",
                    user.username, job.id
                )));
            }
            let attributes = if def.row_policies.is_empty() {
                BTreeMap::new()
            } else {
                state
                    .attributes()
                    .of_user(user.id, app.application_id)
                    .await
                    .map_err(super::auth::auth_error)?
            };
            let viewer = Viewer {
                signed_in: true,
                roles,
                attributes,
                identity: Some(identity(user.id, user.username.clone())),
            };
            (viewer, user.email)
        }
    };
    let Some(who) = viewer.identity.clone() else {
        return Err(ApiError::Internal(anyhow::anyhow!("a job runs as someone")));
    };
    // The job may have changed since the run was queued: its parameters are checked again.
    let values = write::parameters(&job.parameters, p.parameters.clone())?;
    write::check(&job.parameters, &job.validations, &values)?;
    match &job.process {
        JobProcess::Write {
            operation,
            datasource,
            schema,
            table,
            primary_key,
            key,
            values: columns,
        } => {
            let spec = WriteSpec {
                region: format!("job_{}", job.id),
                operation: match operation {
                    rustapex_metadata::model::JobWriteOperation::Create => WriteOperation::Create,
                    rustapex_metadata::model::JobWriteOperation::Update => WriteOperation::Update,
                    rustapex_metadata::model::JobWriteOperation::Delete => WriteOperation::Delete,
                },
                datasource,
                schema: schema.as_deref(),
                table,
                primary_key,
                key: key.as_deref(),
                columns,
            };
            let mut audit = PlatformAuditSink::new(
                state.pool().clone(),
                app.workspace_id,
                app.application_id,
                who.username.clone(),
            )
            .with_request(Some(format!("job:{job_uuid}")), None);
            if p.run_as.is_some() {
                audit = audit.with_actor_id(who.user_id);
            }
            write::write_record(state, def, &viewer, &audit, &who.username, &spec, &values).await?;
        }
        JobProcess::Workflow {
            workflow,
            action,
            key,
            comment,
        } => {
            let key = text(&values, key)
                .ok_or_else(|| ApiError::BadRequest(format!("parameter `{key}` is required")))?;
            let comment = comment.as_ref().and_then(|c| text(&values, c));
            super::workflow::rest_action(
                state,
                &app,
                &viewer,
                None,
                workflow,
                &key,
                *action == RestWorkflowAction::Submit,
                comment.as_deref(),
            )
            .await?;
        }
        process @ JobProcess::Plugin { plugin, .. } => {
            let installed = state
                .plugins()
                .find(std::slice::from_ref(plugin))
                .await
                .map_err(|e| ApiError::Internal(e.into()))?;
            let run = rustapex_plugins::JobRun {
                application_id: app.application_id,
                application: &slug,
                job: &job.id,
                user: rustapex_plugins::Submitter {
                    username: &who.username,
                    email: email.as_deref(),
                },
                parameters: &values,
            };
            let invocation = rustapex_plugins::job_invocation(&run, process, &installed)
                .map_err(ApiError::Conflict)?;
            state
                .plugins()
                .enqueue(vec![invocation])
                .await
                .map_err(|e| ApiError::Internal(e.into()))?;
        }
    }
    Ok(Outcome::Done)
}

/// A given parameter as text (keys and comments); `None` when not given.
fn text(values: &BTreeMap<String, Value>, name: &str) -> Option<String> {
    match values.get(name)? {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// The two handlers, for the server's worker.
#[must_use]
pub(crate) fn handlers(state: &AppState) -> [(&'static str, Arc<dyn JobHandler>); 2] {
    [
        (APP_JOB, Arc::new(RunAppJob(state.clone()))),
        (APP_JOB_SCHEDULE, Arc::new(ScheduleAppJobs(state.clone()))),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn at(ts: i64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(ts).unwrap()
    }

    #[test]
    fn the_next_slot_follows_now_and_the_offset() {
        let hourly = JobSchedule {
            every: 3600,
            offset: None,
        };
        assert_eq!(next_slot(hourly, at(7_200)), (3, at(10_800)));
        assert_eq!(next_slot(hourly, at(7_199)), (2, at(7_200)));
        // Daily at 19:00 UTC (02:00 in Jakarta).
        let daily = JobSchedule {
            every: 86_400,
            offset: Some(68_400),
        };
        let (slot, start) = next_slot(daily, at(86_400 + 3_600));
        assert_eq!(start, at(86_400 + 68_400));
        assert_eq!(slot, 1);
        let (_, after) = next_slot(daily, at(86_400 + 68_400));
        assert_eq!(after, at(2 * 86_400 + 68_400));
    }

    #[test]
    fn slot_keys_fit_the_queue() {
        let key = slot_key(
            Uuid::nil(),
            &"j".repeat(63),
            JobSchedule {
                every: 2_592_000,
                offset: Some(2_591_999),
            },
            i64::MAX,
        );
        assert!(key.len() <= 200, "{}", key.len());
    }

    #[test]
    fn payloads_round_trip() {
        let p = Payload {
            application_id: Uuid::nil(),
            job: "sync".into(),
            parameters: Map::new(),
            run_as: None,
            schedule: Some(JobSchedule {
                every: 60,
                offset: None,
            }),
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(serde_json::from_value::<Payload>(v).unwrap(), p);
    }
}
