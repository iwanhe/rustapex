//! Transitions (E09-002, ADR-0024).
//!
//! Each transition is one platform transaction:
//!
//! 1. lock what changes — the task and its instance (`select … for update`), or the instance,
//!    or, for a submit, the subject key (`pg_advisory_xact_lock`);
//! 2. check the state and the actor; a repeat of the same action by the same user returns the
//!    current state with `replayed: true` and changes nothing;
//! 3. write the task, instance and event rows;
//! 4. write the new status to the subject row in the application datasource;
//! 5. commit.
//!
//! If step 4 fails, the platform transaction rolls back and nothing changed. If the commit in
//! step 5 fails after step 4 succeeded, the subject row shows a status the engine does not
//! have; the next transition writes the right one again. The engine's tables are the source of
//! truth, the status column is a convenience for reports.

use std::sync::Arc;

use async_trait::async_trait;
use rustapex_db::DatabaseAdapter;
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::{
    Workflow, WorkflowAssignee, WorkflowOutcome, WorkflowStep, WorkflowStepType,
};
use rustapex_metadata::workflow::Decision;
use serde::Serialize;
use serde_json::{Map, Value as Json};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::condition::next_step;
use crate::subject::SubjectAccess;
use crate::{
    Actor, Event, Instance, InstanceStatus, MAX_COMMENT_CHARS, Task, TaskDecision, TaskStatus,
    WorkflowError,
};

/// Longest business key (the subject's primary key as text).
const MAX_KEY_CHARS: usize = 200;

const INSTANCE_COLUMNS: &str = "i.id, i.application_id, i.version_id, i.workflow_id, i.business_key, \
     i.status, i.current_step, i.payload, i.started_by, i.started_at, i.ended_by, i.ended_at";
const TASK_COLUMNS: &str = "t.id, t.instance_id, t.step_id, t.assignee_role, t.assignee_users, \
     t.status, t.decision, t.decided_by, t.comment, t.created_at, t.completed_at";

/// Finds a workflow's subject: the application datasource and the access plan for its table.
/// The server resolves it through its datasource registry and catalogue.
#[async_trait]
pub trait SubjectResolver: Send + Sync {
    async fn subject(
        &self,
        definition: &ApplicationDefinition,
        workflow: &Workflow,
    ) -> Result<(Arc<dyn DatabaseAdapter>, SubjectAccess), WorkflowError>;
}

/// Most tasks one inbox lists.
pub const INBOX_LIMIT: i64 = 500;

/// Most events one record's approval history returns (the newest ones).
pub const HISTORY_LIMIT: i64 = 1000;

/// An open task with the instance it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InboxItem {
    pub task: Task,
    pub instance: Instance,
}

/// The state after a transition.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome {
    pub instance: Instance,
    /// The open task of a running instance.
    pub open_task: Option<Task>,
    /// `true` when the action had already been done by the same user; nothing changed.
    pub replayed: bool,
}

/// Runs workflow transitions against the platform database.
#[derive(Clone)]
pub struct WorkflowEngine {
    pool: PgPool,
    subjects: Arc<dyn SubjectResolver>,
}

impl std::fmt::Debug for WorkflowEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowEngine").finish_non_exhaustive()
    }
}

fn comment_text(comment: Option<&str>) -> Result<Option<String>, WorkflowError> {
    let Some(c) = comment.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(None);
    };
    if c.chars().count() > MAX_COMMENT_CHARS {
        return Err(WorkflowError::Invalid(format!(
            "a comment may have at most {MAX_COMMENT_CHARS} characters"
        )));
    }
    Ok(Some(c.to_owned()))
}

fn workflow<'d>(def: &'d ApplicationDefinition, id: &str) -> Result<&'d Workflow, WorkflowError> {
    def.workflow(id)
        .ok_or_else(|| WorkflowError::NotFound(format!("unknown workflow `{id}`")))
}

fn step<'w>(wf: &'w Workflow, id: &str) -> Result<&'w WorkflowStep, WorkflowError> {
    wf.step(id)
        .ok_or_else(|| WorkflowError::Corrupt(format!("workflow `{}` has no step `{id}`", wf.id)))
}

/// The role or users a task for `step` is assigned to, read from the payload for a column
/// assignee.
fn resolve_assignee(
    step: &WorkflowStep,
    payload: &Map<String, Json>,
) -> Result<(Option<String>, Vec<String>), WorkflowError> {
    match &step.assignee {
        Some(WorkflowAssignee::Role { role }) => Ok((Some(role.clone()), Vec::new())),
        Some(WorkflowAssignee::Users { users }) => Ok((None, users.clone())),
        Some(WorkflowAssignee::Column { column }) => {
            match payload.get(column).and_then(Json::as_str).map(str::trim) {
                Some(user) if !user.is_empty() => Ok((None, vec![user.to_lowercase()])),
                _ => Err(WorkflowError::InvalidTransition(format!(
                    "step `{}` has no approver: column `{column}` of the record is empty",
                    step.id
                ))),
            }
        }
        None => Err(WorkflowError::Corrupt(format!(
            "approval step `{}` has no assignee",
            step.id
        ))),
    }
}

fn payload_map(instance: &Instance) -> Map<String, Json> {
    instance.payload.as_object().cloned().unwrap_or_default()
}

impl WorkflowEngine {
    #[must_use]
    pub fn new(pool: PgPool, subjects: Arc<dyn SubjectResolver>) -> Self {
        Self { pool, subjects }
    }

    /// Starts the workflow `workflow_id` of the published version of `application_id` for the
    /// subject row `business_key`. Refused when the actor lacks a start role, when a running
    /// instance exists (unless the same actor started it: then the call is a replay), or when
    /// the record was already approved or rejected. A returned or cancelled record may be
    /// submitted again; the new instance re-reads the row.
    pub async fn submit(
        &self,
        application_id: Uuid,
        workflow_id: &str,
        business_key: &str,
        actor: &Actor,
        comment: Option<&str>,
    ) -> Result<Outcome, WorkflowError> {
        let comment = comment_text(comment)?;
        let key = business_key.trim();
        if key.is_empty() || key.chars().count() > MAX_KEY_CHARS {
            return Err(WorkflowError::Invalid(format!(
                "a record key has 1 to {MAX_KEY_CHARS} characters"
            )));
        }
        let (version_id, def) = self.published(application_id).await?;
        let wf = workflow(&def, workflow_id)?;
        if !wf.start.roles.is_empty() && !wf.start.roles.iter().any(|r| actor.has_role(r)) {
            return Err(WorkflowError::NotAllowed(format!(
                "starting `{}` needs one of the roles {}",
                wf.id,
                wf.start.roles.join(", ")
            )));
        }

        let mut tx = self.pool.begin().await?;
        // Serialises submits of the same record; the partial unique index backs it up.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!(
                "rustapex-workflow:{application_id}:{workflow_id}:{key}"
            ))
            .execute(&mut *tx)
            .await?;
        let latest = fetch_instances(
            &mut tx,
            "i.application_id = $1 and i.workflow_id = $2 and i.business_key = $3 \
             order by i.started_at desc, i.id desc limit 1",
            |q| q.bind(application_id).bind(workflow_id).bind(key),
        )
        .await?
        .into_iter()
        .next();
        if let Some(latest) = latest {
            match latest.status {
                InstanceStatus::Running if latest.started_by == actor.username => {
                    let open_task = open_task(&mut tx, latest.id).await?;
                    tx.rollback().await?;
                    return Ok(Outcome {
                        instance: latest,
                        open_task,
                        replayed: true,
                    });
                }
                InstanceStatus::Running => return Err(WorkflowError::AlreadyRunning),
                InstanceStatus::Approved | InstanceStatus::Rejected => {
                    return Err(WorkflowError::InvalidTransition(format!(
                        "this record was already {}",
                        latest.status.as_str()
                    )));
                }
                InstanceStatus::Returned | InstanceStatus::Cancelled => {}
            }
        }

        let (db, access) = self.subjects.subject(&def, wf).await?;
        let payload = access.read(db.as_ref(), key).await?;
        let first = step(wf, &wf.start.step)?;
        let (role, users) = resolve_assignee(first, &payload)?;

        let instance_id = rustapex_core::new_id();
        sqlx::query(
            "insert into workflow_instances
                (id, application_id, version_id, workflow_id, business_key, status, current_step,
                 payload, started_by)
             values ($1, $2, $3, $4, $5, 'running', $6, $7, $8)",
        )
        .bind(instance_id)
        .bind(application_id)
        .bind(version_id)
        .bind(workflow_id)
        .bind(key)
        .bind(&first.id)
        .bind(Json::Object(payload))
        .bind(&actor.username)
        .execute(&mut *tx)
        .await
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_unique_violation() => WorkflowError::AlreadyRunning,
            _ => WorkflowError::Database(e),
        })?;
        let task_id = insert_task(&mut tx, instance_id, &first.id, role, users).await?;
        insert_event(
            &mut tx,
            instance_id,
            Some(task_id),
            "submit",
            &actor.username,
            comment.as_deref(),
            None,
            Some(&first.id),
        )
        .await?;
        audit(
            &mut tx,
            application_id,
            "submit",
            actor,
            &Audited {
                instance_id,
                workflow_id,
                key,
                task_id: Some(task_id),
                from_step: None,
                to_step: Some(&first.id),
                status: InstanceStatus::Running,
                comment: comment.as_deref(),
            },
        )
        .await?;
        access
            .set_status(db.as_ref(), key, first.status.as_deref())
            .await?;
        let outcome = outcome(&mut tx, instance_id, false).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    /// Approves, rejects or returns an open task. Only an assignee may decide; a decided task
    /// cannot be decided again (the same decision by the same user is a replay).
    pub async fn decide(
        &self,
        task_id: Uuid,
        decision: TaskDecision,
        actor: &Actor,
        comment: Option<&str>,
    ) -> Result<Outcome, WorkflowError> {
        let comment = comment_text(comment)?;
        let mut tx = self.pool.begin().await?;
        // Locks the task and its instance: a concurrent decision waits here and then sees
        // the task decided.
        let row = sqlx::query(AssertSqlSafe(format!(
            "select {TASK_COLUMNS}, {INSTANCE_COLUMNS}
               from workflow_tasks t join workflow_instances i on i.id = t.instance_id
              where t.id = $1
                for update of t, i"
        )))
        .bind(task_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| WorkflowError::NotFound(format!("unknown task `{task_id}`")))?;
        let task = task_from_row(&row)?;
        let instance = instance_from_row(&row, 11)?;

        match task.status {
            TaskStatus::Open => {}
            TaskStatus::Completed
                if task.decision == Some(decision)
                    && task.decided_by.as_deref() == Some(actor.username.as_str()) =>
            {
                let outcome = outcome(&mut tx, instance.id, true).await?;
                tx.rollback().await?;
                return Ok(outcome);
            }
            TaskStatus::Completed => {
                return Err(WorkflowError::AlreadyDecided {
                    decision: task
                        .decision
                        .map_or("decided", TaskDecision::as_str)
                        .to_owned(),
                    by: task.decided_by.unwrap_or_default(),
                });
            }
            TaskStatus::Cancelled => {
                return Err(WorkflowError::InvalidTransition(format!(
                    "this task was closed because the request was {}",
                    instance.status.as_str()
                )));
            }
        }
        if !task.assigned_to(actor) {
            return Err(WorkflowError::NotAllowed(
                "this task is not assigned to you".to_owned(),
            ));
        }

        let def = self.version(instance.version_id).await?;
        let wf = workflow(&def, &instance.workflow_id)?;
        let current = step(wf, &task.step_id)?;
        let payload = payload_map(&instance);

        sqlx::query(
            "update workflow_tasks
                set status = 'completed', decision = $2, decided_by = $3, comment = $4,
                    completed_at = now()
              where id = $1",
        )
        .bind(task.id)
        .bind(decision.as_str())
        .bind(&actor.username)
        .bind(&comment)
        .execute(&mut *tx)
        .await?;

        let (to_step, status) = match decision {
            TaskDecision::Return => {
                end_instance(&mut tx, instance.id, InstanceStatus::Returned, None, actor).await?;
                (None, wf.return_status.as_deref())
            }
            TaskDecision::Approve | TaskDecision::Reject => {
                let d = if decision == TaskDecision::Approve {
                    Decision::Approve
                } else {
                    Decision::Reject
                };
                let target_id = current
                    .next(d)
                    .and_then(|n| next_step(n, &payload))
                    .ok_or_else(|| {
                        WorkflowError::Corrupt(format!(
                            "step `{}` has no route for `{}`",
                            current.id,
                            decision.as_str()
                        ))
                    })?;
                let target = step(wf, target_id)?;
                match (target.kind, target.outcome) {
                    (WorkflowStepType::Terminal, Some(outcome)) => {
                        let end = match outcome {
                            WorkflowOutcome::Approved => InstanceStatus::Approved,
                            WorkflowOutcome::Rejected => InstanceStatus::Rejected,
                        };
                        end_instance(&mut tx, instance.id, end, Some(&target.id), actor).await?;
                    }
                    (WorkflowStepType::Terminal, None) => {
                        return Err(WorkflowError::Corrupt(format!(
                            "terminal step `{}` has no outcome",
                            target.id
                        )));
                    }
                    (WorkflowStepType::Approval, _) => {
                        let (role, users) = resolve_assignee(target, &payload)?;
                        insert_task(&mut tx, instance.id, &target.id, role, users).await?;
                        sqlx::query(
                            "update workflow_instances set current_step = $2 where id = $1",
                        )
                        .bind(instance.id)
                        .bind(&target.id)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                (Some(target.id.as_str()), target.status.as_deref())
            }
        };
        insert_event(
            &mut tx,
            instance.id,
            Some(task.id),
            decision.as_str(),
            &actor.username,
            comment.as_deref(),
            Some(&current.id),
            to_step,
        )
        .await?;
        let new_status: Option<String> =
            sqlx::query_scalar("select status from workflow_instances where id = $1")
                .bind(instance.id)
                .fetch_optional(&mut *tx)
                .await?;
        audit(
            &mut tx,
            instance.application_id,
            decision.as_str(),
            actor,
            &Audited {
                instance_id: instance.id,
                workflow_id: &instance.workflow_id,
                key: &instance.business_key,
                task_id: Some(task.id),
                from_step: Some(&current.id),
                to_step,
                status: InstanceStatus::parse(new_status.as_deref().unwrap_or("running"))?,
                comment: comment.as_deref(),
            },
        )
        .await?;
        if status.is_some() {
            let (db, access) = self.subjects.subject(&def, wf).await?;
            access
                .set_status(db.as_ref(), &instance.business_key, status)
                .await?;
        }
        let outcome = outcome(&mut tx, instance.id, false).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    /// Cancels a running instance. Only its initiator may; its open task is closed.
    pub async fn cancel(
        &self,
        instance_id: Uuid,
        actor: &Actor,
        comment: Option<&str>,
    ) -> Result<Outcome, WorkflowError> {
        let comment = comment_text(comment)?;
        let mut tx = self.pool.begin().await?;
        let instance = fetch_instances(&mut tx, "i.id = $1 for update", |q| q.bind(instance_id))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| WorkflowError::NotFound(format!("unknown request `{instance_id}`")))?;
        match instance.status {
            InstanceStatus::Running => {}
            InstanceStatus::Cancelled
                if instance.ended_by.as_deref() == Some(actor.username.as_str()) =>
            {
                let outcome = outcome(&mut tx, instance.id, true).await?;
                tx.rollback().await?;
                return Ok(outcome);
            }
            other => {
                return Err(WorkflowError::InvalidTransition(format!(
                    "the request is already {}",
                    other.as_str()
                )));
            }
        }
        if instance.started_by != actor.username {
            return Err(WorkflowError::NotAllowed(
                "only the user who submitted the request can cancel it".to_owned(),
            ));
        }
        let task_id: Option<Uuid> = sqlx::query_scalar(
            "update workflow_tasks set status = 'cancelled', completed_at = now()
              where instance_id = $1 and status = 'open'
          returning id",
        )
        .bind(instance.id)
        .fetch_optional(&mut *tx)
        .await?;
        end_instance(&mut tx, instance.id, InstanceStatus::Cancelled, None, actor).await?;
        insert_event(
            &mut tx,
            instance.id,
            task_id,
            "cancel",
            &actor.username,
            comment.as_deref(),
            Some(&instance.current_step),
            None,
        )
        .await?;
        audit(
            &mut tx,
            instance.application_id,
            "cancel",
            actor,
            &Audited {
                instance_id: instance.id,
                workflow_id: &instance.workflow_id,
                key: &instance.business_key,
                task_id,
                from_step: Some(&instance.current_step),
                to_step: None,
                status: InstanceStatus::Cancelled,
                comment: comment.as_deref(),
            },
        )
        .await?;
        let def = self.version(instance.version_id).await?;
        let wf = workflow(&def, &instance.workflow_id)?;
        if wf.cancel_status.is_some() {
            let (db, access) = self.subjects.subject(&def, wf).await?;
            access
                .set_status(
                    db.as_ref(),
                    &instance.business_key,
                    wf.cancel_status.as_deref(),
                )
                .await?;
        }
        let outcome = outcome(&mut tx, instance.id, false).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    pub async fn instance(&self, id: Uuid) -> Result<Instance, WorkflowError> {
        let mut conn = self.pool.acquire().await?;
        fetch_instances(&mut conn, "i.id = $1", |q| q.bind(id))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| WorkflowError::NotFound(format!("unknown request `{id}`")))
    }

    /// The open tasks of `application_id` that `actor` may decide (E09-003): tasks of one of
    /// their roles or naming them, oldest first.
    pub async fn inbox(
        &self,
        application_id: Uuid,
        actor: &Actor,
    ) -> Result<Vec<InboxItem>, WorkflowError> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "select {TASK_COLUMNS}, {INSTANCE_COLUMNS}
               from workflow_tasks t join workflow_instances i on i.id = t.instance_id
              where i.application_id = $1 and i.status = 'running' and t.status = 'open'
                and (t.assignee_role = any($2) or $3 = any(t.assignee_users))
              order by t.created_at, t.id
              limit $4"
        )))
        .bind(application_id)
        .bind(&actor.roles)
        .bind(&actor.username)
        .bind(INBOX_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(InboxItem {
                    task: task_from_row(r)?,
                    instance: instance_from_row(r, 11)?,
                })
            })
            .collect()
    }

    /// A task and its instance.
    pub async fn task(&self, task_id: Uuid) -> Result<InboxItem, WorkflowError> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "select {TASK_COLUMNS}, {INSTANCE_COLUMNS}
               from workflow_tasks t join workflow_instances i on i.id = t.instance_id
              where t.id = $1"
        )))
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| WorkflowError::NotFound(format!("unknown task `{task_id}`")))?;
        Ok(InboxItem {
            task: task_from_row(&row)?,
            instance: instance_from_row(&row, 11)?,
        })
    }

    /// The newest instance of a workflow for one record.
    pub async fn latest(
        &self,
        application_id: Uuid,
        workflow_id: &str,
        business_key: &str,
    ) -> Result<Option<Instance>, WorkflowError> {
        let mut conn = self.pool.acquire().await?;
        Ok(fetch_instances(
            &mut conn,
            "i.application_id = $1 and i.workflow_id = $2 and i.business_key = $3 \
             order by i.started_at desc, i.id desc limit 1",
            |q| q.bind(application_id).bind(workflow_id).bind(business_key),
        )
        .await?
        .into_iter()
        .next())
    }

    /// Every task of an instance, oldest first.
    pub async fn tasks(&self, instance_id: Uuid) -> Result<Vec<Task>, WorkflowError> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "select {TASK_COLUMNS} from workflow_tasks t where t.instance_id = $1
              order by t.created_at, t.id"
        )))
        .bind(instance_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(task_from_row).collect()
    }

    /// The trail of an instance, oldest first.
    pub async fn events(&self, instance_id: Uuid) -> Result<Vec<Event>, WorkflowError> {
        let rows = sqlx::query(
            "select id, instance_id, task_id, action, actor, comment, from_step, to_step, created_at
               from workflow_events where instance_id = $1 order by id",
        )
        .bind(instance_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(event).collect()
    }

    /// The approval trail of one record (E09-007): the events of every instance of the
    /// workflow for `business_key` (each submit starts a new one), oldest first. At most the
    /// newest [`HISTORY_LIMIT`] events.
    pub async fn history(
        &self,
        application_id: Uuid,
        workflow_id: &str,
        business_key: &str,
    ) -> Result<Vec<Event>, WorkflowError> {
        let rows = sqlx::query(
            "select * from (
                select e.id, e.instance_id, e.task_id, e.action, e.actor, e.comment, e.from_step,
                       e.to_step, e.created_at
                  from workflow_events e
                  join workflow_instances i on i.id = e.instance_id
                 where i.application_id = $1 and i.workflow_id = $2 and i.business_key = $3
                 order by e.id desc
                 limit $4
             ) h order by id",
        )
        .bind(application_id)
        .bind(workflow_id)
        .bind(business_key)
        .bind(HISTORY_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(event).collect()
    }

    /// The published version of an application.
    async fn published(
        &self,
        application_id: Uuid,
    ) -> Result<(Uuid, ApplicationDefinition), WorkflowError> {
        let row: Option<(Uuid, Json)> = sqlx::query_as(
            "select v.id, v.definition
               from applications a join application_versions v on v.id = a.published_version_id
              where a.id = $1 and a.status = 'published'",
        )
        .bind(application_id)
        .fetch_optional(&self.pool)
        .await?;
        let (id, definition) = row.ok_or_else(|| {
            WorkflowError::NotFound("the application is not published".to_owned())
        })?;
        Ok((id, parse_definition(definition)?))
    }

    /// The version an instance was started with: its workflow stays the same even after a
    /// newer version is published.
    async fn version(&self, version_id: Uuid) -> Result<ApplicationDefinition, WorkflowError> {
        let definition: Option<Json> =
            sqlx::query_scalar("select definition from application_versions where id = $1")
                .bind(version_id)
                .fetch_optional(&self.pool)
                .await?;
        parse_definition(definition.ok_or_else(|| {
            WorkflowError::Corrupt(format!("application version `{version_id}` is missing"))
        })?)
    }
}

fn parse_definition(definition: Json) -> Result<ApplicationDefinition, WorkflowError> {
    serde_json::from_value(definition)
        .map_err(|e| WorkflowError::Corrupt(format!("stored metadata does not parse: {e}")))
}

type PgQuery<'q> = sqlx::query::Query<'q, Postgres, sqlx::postgres::PgArguments>;

async fn fetch_instances<'q>(
    conn: &mut sqlx::PgConnection,
    filter: &str,
    bind: impl FnOnce(PgQuery<'q>) -> PgQuery<'q>,
) -> Result<Vec<Instance>, WorkflowError> {
    // Static SQL: the filter is always one of this module's constants.
    let sql = format!("select {INSTANCE_COLUMNS} from workflow_instances i where {filter}");
    let rows = bind(sqlx::query(AssertSqlSafe(sql)))
        .fetch_all(conn)
        .await?;
    rows.iter().map(|r| instance_from_row(r, 0)).collect()
}

async fn open_task(
    conn: &mut sqlx::PgConnection,
    instance_id: Uuid,
) -> Result<Option<Task>, WorkflowError> {
    sqlx::query(AssertSqlSafe(format!(
        "select {TASK_COLUMNS} from workflow_tasks t where t.instance_id = $1 and t.status = 'open'"
    )))
    .bind(instance_id)
    .fetch_optional(conn)
    .await?
    .as_ref()
    .map(task_from_row)
    .transpose()
}

async fn outcome(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    replayed: bool,
) -> Result<Outcome, WorkflowError> {
    let instance = fetch_instances(tx, "i.id = $1", |q| q.bind(instance_id))
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| WorkflowError::Corrupt(format!("instance `{instance_id}` vanished")))?;
    let open_task = open_task(tx, instance_id).await?;
    Ok(Outcome {
        instance,
        open_task,
        replayed,
    })
}

async fn insert_task(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    step_id: &str,
    role: Option<String>,
    users: Vec<String>,
) -> Result<Uuid, WorkflowError> {
    let id = rustapex_core::new_id();
    sqlx::query(
        "insert into workflow_tasks (id, instance_id, step_id, assignee_role, assignee_users)
         values ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(instance_id)
    .bind(step_id)
    .bind(role)
    .bind(users)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

async fn end_instance(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    status: InstanceStatus,
    terminal_step: Option<&str>,
    actor: &Actor,
) -> Result<(), WorkflowError> {
    sqlx::query(
        "update workflow_instances
            set status = $2, current_step = coalesce($3, current_step), ended_by = $4,
                ended_at = now()
          where id = $1",
    )
    .bind(instance_id)
    .bind(status.as_str())
    .bind(terminal_step)
    .bind(&actor.username)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_event(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    task_id: Option<Uuid>,
    action: &str,
    actor: &str,
    comment: Option<&str>,
    from_step: Option<&str>,
    to_step: Option<&str>,
) -> Result<(), WorkflowError> {
    sqlx::query(
        "insert into workflow_events
            (instance_id, task_id, action, actor, comment, from_step, to_step)
         values ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(instance_id)
    .bind(task_id)
    .bind(action)
    .bind(actor)
    .bind(comment)
    .bind(from_step)
    .bind(to_step)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What an audit entry says about a transition.
struct Audited<'a> {
    instance_id: Uuid,
    workflow_id: &'a str,
    key: &'a str,
    task_id: Option<Uuid>,
    from_step: Option<&'a str>,
    to_step: Option<&'a str>,
    status: InstanceStatus,
    comment: Option<&'a str>,
}

/// One `audit_logs` entry per transition (E09-004), written in the transition's transaction so
/// a transition is never committed without its audit (ADR-0010).
async fn audit(
    tx: &mut Transaction<'_, Postgres>,
    application_id: Uuid,
    action: &str,
    actor: &Actor,
    what: &Audited<'_>,
) -> Result<(), WorkflowError> {
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, action, object_type, object_id, new_data,
             ip_address, correlation_id)
         select $1, a.workspace_id, a.id, $3, $4, 'workflow_instance', $5, $6, $7::inet, $8
           from applications a where a.id = $2",
    )
    .bind(rustapex_core::new_id())
    .bind(application_id)
    .bind(&actor.username)
    .bind(format!("workflow_{action}"))
    .bind(what.instance_id.to_string())
    .bind(serde_json::json!({
        "workflow": what.workflow_id,
        "key": what.key,
        "task_id": what.task_id,
        "from_step": what.from_step,
        "to_step": what.to_step,
        "status": what.status.as_str(),
        "comment": what.comment,
    }))
    .bind(actor.ip.as_deref())
    .bind(actor.request_id.as_deref())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn instance_from_row(r: &PgRow, offset: usize) -> Result<Instance, WorkflowError> {
    let status: String = r.try_get(offset + 5)?;
    Ok(Instance {
        id: r.try_get(offset)?,
        application_id: r.try_get(offset + 1)?,
        version_id: r.try_get(offset + 2)?,
        workflow_id: r.try_get(offset + 3)?,
        business_key: r.try_get(offset + 4)?,
        status: InstanceStatus::parse(&status)?,
        current_step: r.try_get(offset + 6)?,
        payload: r.try_get(offset + 7)?,
        started_by: r.try_get(offset + 8)?,
        started_at: r.try_get(offset + 9)?,
        ended_by: r.try_get(offset + 10)?,
        ended_at: r.try_get(offset + 11)?,
    })
}

fn task_from_row(r: &PgRow) -> Result<Task, WorkflowError> {
    let status: String = r.try_get(5)?;
    let decision: Option<String> = r.try_get(6)?;
    Ok(Task {
        id: r.try_get(0)?,
        instance_id: r.try_get(1)?,
        step_id: r.try_get(2)?,
        assignee_role: r.try_get(3)?,
        assignee_users: r.try_get(4)?,
        status: TaskStatus::parse(&status)?,
        decision: decision.as_deref().and_then(TaskDecision::parse),
        decided_by: r.try_get(7)?,
        comment: r.try_get(8)?,
        created_at: r.try_get(9)?,
        completed_at: r.try_get(10)?,
    })
}

/// One `workflow_events` row.
fn event(r: &sqlx::postgres::PgRow) -> Result<Event, WorkflowError> {
    Ok(Event {
        id: r.try_get("id")?,
        instance_id: r.try_get("instance_id")?,
        task_id: r.try_get("task_id")?,
        action: r.try_get("action")?,
        actor: r.try_get("actor")?,
        comment: r.try_get("comment")?,
        from_step: r.try_get("from_step")?,
        to_step: r.try_get("to_step")?,
        created_at: r.try_get("created_at")?,
    })
}
