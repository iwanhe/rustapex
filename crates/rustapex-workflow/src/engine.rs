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
    Workflow, WorkflowAssignee, WorkflowOutcome, WorkflowSla, WorkflowStep, WorkflowStepType,
};
use rustapex_metadata::workflow::Decision;
use serde::Serialize;
use serde_json::{Map, Value as Json};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgPool, Postgres, Row, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::condition::next_step;
use crate::subject::SubjectAccess;
use crate::{
    Actor, Delegation, Escalation, Event, Instance, InstanceStatus, MAX_COMMENT_CHARS, Task,
    TaskDecision, TaskStatus, WorkflowError,
};

/// Longest business key (the subject's primary key as text).
const MAX_KEY_CHARS: usize = 200;

const INSTANCE_COLUMNS: &str = "i.id, i.application_id, i.version_id, i.workflow_id, i.business_key, \
     i.status, i.current_step, i.payload, i.started_by, i.started_at, i.ended_by, i.ended_at";
const TASK_COLUMNS: &str = "t.id, t.instance_id, t.step_id, t.assignee_role, t.assignee_users, \
     t.status, t.decision, t.decided_by, t.comment, t.created_at, t.completed_at, t.due_at, \
     t.escalated_at";
/// Columns in `TASK_COLUMNS`: the instance columns follow them in joined rows.
const TASK_COLUMN_COUNT: usize = 13;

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
    /// The delegator whose task this is, when the viewer sees it as their delegate (E09-009).
    pub on_behalf_of: Option<String>,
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

/// Seconds until a new task of `step` is due, from its `sla` (E09-009).
fn due_in(step: &WorkflowStep) -> Option<i64> {
    step.sla.as_ref().and_then(WorkflowSla::due_in_seconds)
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
        let task_id =
            insert_task(&mut tx, instance_id, &first.id, role, users, due_in(first)).await?;
        insert_event(
            &mut tx,
            instance_id,
            Some(task_id),
            "submit",
            &actor.username,
            comment.as_deref(),
            None,
            Some(&first.id),
            None,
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
                on_behalf_of: None,
                reassigned_to: None,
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
        let instance = instance_from_row(&row, TASK_COLUMN_COUNT)?;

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
        let on_behalf_of = match task.acting_for(actor) {
            Some(on_behalf) => on_behalf,
            None => {
                return Err(WorkflowError::NotAllowed(
                    "this task is not assigned to you".to_owned(),
                ));
            }
        };
        // A delegate never decides their own request for someone else (E09-009).
        if on_behalf_of.is_some() && instance.started_by == actor.username {
            return Err(WorkflowError::NotAllowed(
                "you cannot decide your own request on behalf of its approver".to_owned(),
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
                        insert_task(
                            &mut tx,
                            instance.id,
                            &target.id,
                            role,
                            users,
                            due_in(target),
                        )
                        .await?;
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
            on_behalf_of,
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
                on_behalf_of,
                reassigned_to: None,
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
                on_behalf_of: None,
                reassigned_to: None,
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
    /// their roles or naming them and, through an active delegation (E09-009), those of the
    /// delegators in `actor.on_behalf` (marked with `on_behalf_of`), oldest first. A task the
    /// actor may decide themselves is listed once, as their own.
    pub async fn inbox(
        &self,
        application_id: Uuid,
        actor: &Actor,
    ) -> Result<Vec<InboxItem>, WorkflowError> {
        let mut items: Vec<InboxItem> = Vec::new();
        let principals = std::iter::once((actor.username.as_str(), &actor.roles, None)).chain(
            actor
                .on_behalf
                .iter()
                .map(|p| (p.username.as_str(), &p.roles, Some(p.username.clone()))),
        );
        for (username, roles, on_behalf_of) in principals {
            let rows = sqlx::query(AssertSqlSafe(format!(
                "select {TASK_COLUMNS}, {INSTANCE_COLUMNS}
                   from workflow_tasks t join workflow_instances i on i.id = t.instance_id
                  where i.application_id = $1 and i.status = 'running' and t.status = 'open'
                    and (t.assignee_role = any($2) or $3 = any(t.assignee_users))
                  order by t.created_at, t.id
                  limit $4"
            )))
            .bind(application_id)
            .bind(roles)
            .bind(username)
            .bind(INBOX_LIMIT)
            .fetch_all(&self.pool)
            .await?;
            for r in &rows {
                let task = task_from_row(r)?;
                if items.iter().any(|i| i.task.id == task.id) {
                    continue;
                }
                let instance = instance_from_row(r, TASK_COLUMN_COUNT)?;
                // A delegate does not get their own requests to decide for someone else.
                if on_behalf_of.is_some() && instance.started_by == actor.username {
                    continue;
                }
                items.push(InboxItem {
                    task,
                    instance,
                    on_behalf_of: on_behalf_of.clone(),
                });
            }
        }
        items.sort_by_key(|i| (i.task.created_at, i.task.id));
        items.truncate(usize::try_from(INBOX_LIMIT).unwrap_or(usize::MAX));
        Ok(items)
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
            instance: instance_from_row(&row, TASK_COLUMN_COUNT)?,
            on_behalf_of: None,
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
            "select id, instance_id, task_id, action, actor, comment, from_step, to_step,
                    on_behalf_of, created_at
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
                       e.to_step, e.on_behalf_of, e.created_at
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

    /// What a notification about a task needs (E11-005), read from the version the instance
    /// was started with. `None` when the task does not exist.
    pub async fn notice(&self, task_id: Uuid) -> Result<Option<TaskNotice>, WorkflowError> {
        let item = match self.task(task_id).await {
            Ok(item) => item,
            Err(WorkflowError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let def = self.version(item.instance.version_id).await?;
        let wf = workflow(&def, &item.instance.workflow_id)?;
        let current = step(wf, &item.task.step_id)?;
        Ok(Some(TaskNotice {
            application_id: item.instance.application_id,
            application_name: def.application.name.clone(),
            slug: def.application.slug.clone(),
            workflow_name: wf.name.clone(),
            step_name: current.name.clone().unwrap_or_else(|| current.id.clone()),
            key: item.instance.business_key.clone(),
            submitted_by: item.instance.started_by.clone(),
            settings_locale: def
                .application
                .settings
                .as_ref()
                .and_then(|s| s.locale.clone()),
            settings_timezone: def
                .application
                .settings
                .as_ref()
                .and_then(|s| s.timezone.clone()),
            task: item.task,
        }))
    }

    /// The active delegates (E09-009) of each of `delegators` in the application at `now`, as
    /// (delegator, delegate) pairs.
    pub async fn delegates_of(
        &self,
        application_id: Uuid,
        delegators: &[String],
        now: OffsetDateTime,
    ) -> Result<Vec<(String, String)>, WorkflowError> {
        Ok(sqlx::query_as(
            "select delegator, delegate from workflow_delegations
              where application_id = $1 and delegator = any($2) and revoked_at is null
                and starts_at <= $3 and ends_at > $3
              order by delegator, delegate",
        )
        .bind(application_id)
        .bind(delegators)
        .bind(now)
        .fetch_all(&self.pool)
        .await?)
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
    due_in_seconds: Option<i64>,
) -> Result<Uuid, WorkflowError> {
    let id = rustapex_core::new_id();
    sqlx::query(
        "insert into workflow_tasks
            (id, instance_id, step_id, assignee_role, assignee_users, due_at)
         values ($1, $2, $3, $4, $5, now() + $6::bigint * interval '1 second')",
    )
    .bind(id)
    .bind(instance_id)
    .bind(step_id)
    .bind(role)
    .bind(users)
    .bind(due_in_seconds)
    .execute(&mut **tx)
    .await?;
    notify(tx, id, "assigned").await?;
    Ok(id)
}

/// Everything a notification about a task shows (E11-005).
#[derive(Debug, Clone, PartialEq)]
pub struct TaskNotice {
    pub task: Task,
    pub application_id: Uuid,
    pub application_name: String,
    pub slug: String,
    pub workflow_name: String,
    pub step_name: String,
    /// The record's key.
    pub key: String,
    pub submitted_by: String,
    pub settings_locale: Option<String>,
    pub settings_timezone: Option<String>,
}

/// The job that emails the approvers of a task (E11-005). Enqueued in the transaction that
/// creates or reassigns the task, so it exists exactly when the task does; one per task and
/// reason. Payload: the task id and why (`assigned` or `escalated`).
pub const APPROVAL_REQUEST_JOB: &str = "mail.approval_request";

async fn notify(
    tx: &mut Transaction<'_, Postgres>,
    task_id: Uuid,
    reason: &str,
) -> Result<(), WorkflowError> {
    rustapex_jobs::enqueue_in(
        tx,
        rustapex_jobs::NewJob::new(
            APPROVAL_REQUEST_JOB,
            serde_json::json!({ "task_id": task_id, "reason": reason }),
        )
        .dedupe(format!("{APPROVAL_REQUEST_JOB}:{task_id}:{reason}")),
    )
    .await
    .map_err(|e| match e {
        rustapex_jobs::JobError::Database(d) => WorkflowError::Database(d),
        other => WorkflowError::Corrupt(format!("could not queue the notification: {other}")),
    })?;
    Ok(())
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
    on_behalf_of: Option<&str>,
) -> Result<(), WorkflowError> {
    let event_id: i64 = sqlx::query_scalar(
        "insert into workflow_events
            (instance_id, task_id, action, actor, comment, from_step, to_step, on_behalf_of)
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         returning id",
    )
    .bind(instance_id)
    .bind(task_id)
    .bind(action)
    .bind(actor)
    .bind(comment)
    .bind(from_step)
    .bind(to_step)
    .bind(on_behalf_of)
    .fetch_one(&mut **tx)
    .await?;
    announce(tx, instance_id, event_id, action).await
}

/// Queues the webhook fan-out of a trail event (E11-003), in the event's transaction, when an
/// enabled webhook of the application subscribes to it. Nothing is queued otherwise.
async fn announce(
    tx: &mut Transaction<'_, Postgres>,
    instance_id: Uuid,
    event_id: i64,
    action: &str,
) -> Result<(), WorkflowError> {
    let Some(event_type) = rustapex_webhooks::event_type_for_action(action) else {
        return Ok(());
    };
    let subscribed: bool = sqlx::query_scalar(
        "select exists (
            select 1 from webhooks w
              join workflow_instances i on i.application_id = w.application_id
             where i.id = $1 and w.enabled and $2 = any (w.events))",
    )
    .bind(instance_id)
    .bind(event_type)
    .fetch_one(&mut **tx)
    .await?;
    if !subscribed {
        return Ok(());
    }
    rustapex_jobs::enqueue_in(
        tx,
        rustapex_jobs::NewJob::new(
            rustapex_webhooks::EVENT_JOB,
            serde_json::json!({ "event_id": event_id }),
        )
        .dedupe(format!("{}:{event_id}", rustapex_webhooks::EVENT_JOB)),
    )
    .await
    .map_err(|e| match e {
        rustapex_jobs::JobError::Database(d) => WorkflowError::Database(d),
        other => WorkflowError::Corrupt(format!("could not queue the webhook event: {other}")),
    })?;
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
    /// The delegator a delegate acted for (E09-009).
    on_behalf_of: Option<&'a str>,
    /// Where an escalation moved the task (E09-009).
    reassigned_to: Option<&'a Json>,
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
        "on_behalf_of": what.on_behalf_of,
        "reassigned_to": what.reassigned_to,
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
        due_at: r.try_get(11)?,
        escalated_at: r.try_get(12)?,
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
        on_behalf_of: r.try_get("on_behalf_of")?,
        created_at: r.try_get("created_at")?,
    })
}

// --- due dates and escalation (E09-009) --------------------------------------------------

/// The user the escalation sweep acts as in the trail and the audit.
pub const SYSTEM_ACTOR: &str = "system";

/// Longest delegation window.
pub const MAX_DELEGATION_DAYS: i64 = 366;

impl WorkflowEngine {
    /// Marks open tasks due at or before `now` as overdue and, where their step has
    /// `sla.escalate_to`, reassigns them (E09-009). Each task is handled once, in its own
    /// transaction; `for update skip locked` lets several replicas sweep at the same time
    /// without handling a task twice. Returns at most `limit` handled tasks.
    pub async fn escalate_overdue(
        &self,
        now: OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<Escalation>, WorkflowError> {
        let mut done = Vec::new();
        while done.len() < limit {
            let mut tx = self.pool.begin().await?;
            let Some(row) = sqlx::query(AssertSqlSafe(format!(
                "select {TASK_COLUMNS}, {INSTANCE_COLUMNS}
                   from workflow_tasks t join workflow_instances i on i.id = t.instance_id
                  where t.status = 'open' and t.escalated_at is null and t.due_at <= $1
                    and i.status = 'running'
                  order by t.due_at, t.id
                  limit 1
                    for update of t skip locked"
            )))
            .bind(now)
            .fetch_optional(&mut *tx)
            .await?
            else {
                tx.rollback().await?;
                break;
            };
            let task = task_from_row(&row)?;
            let instance = instance_from_row(&row, TASK_COLUMN_COUNT)?;
            let def = self.version(instance.version_id).await?;
            let wf = workflow(&def, &instance.workflow_id)?;
            let current = step(wf, &task.step_id)?;
            let target = current.sla.as_ref().and_then(|s| s.escalate_to.as_ref());
            let reassigned_to = match target {
                Some(WorkflowAssignee::Role { role }) => Some(serde_json::json!({ "role": role })),
                Some(WorkflowAssignee::Users { users }) => {
                    Some(serde_json::json!({ "users": users }))
                }
                // The schema allows no column here; keep the assignee.
                Some(WorkflowAssignee::Column { .. }) | None => None,
            };
            match target {
                Some(WorkflowAssignee::Role { role }) => {
                    sqlx::query(
                        "update workflow_tasks
                            set escalated_at = $2, assignee_role = $3, assignee_users = '{}'
                          where id = $1",
                    )
                    .bind(task.id)
                    .bind(now)
                    .bind(role)
                    .execute(&mut *tx)
                    .await?;
                }
                Some(WorkflowAssignee::Users { users }) => {
                    sqlx::query(
                        "update workflow_tasks
                            set escalated_at = $2, assignee_role = null, assignee_users = $3
                          where id = $1",
                    )
                    .bind(task.id)
                    .bind(now)
                    .bind(users)
                    .execute(&mut *tx)
                    .await?;
                }
                Some(WorkflowAssignee::Column { .. }) | None => {
                    sqlx::query("update workflow_tasks set escalated_at = $2 where id = $1")
                        .bind(task.id)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            if reassigned_to.is_some() {
                notify(&mut tx, task.id, "escalated").await?;
            }
            insert_event(
                &mut tx,
                instance.id,
                Some(task.id),
                "escalate",
                SYSTEM_ACTOR,
                None,
                Some(&current.id),
                Some(&current.id),
                None,
            )
            .await?;
            audit(
                &mut tx,
                instance.application_id,
                "escalate",
                &Actor::new(SYSTEM_ACTOR, &[]),
                &Audited {
                    instance_id: instance.id,
                    workflow_id: &instance.workflow_id,
                    key: &instance.business_key,
                    task_id: Some(task.id),
                    from_step: Some(&current.id),
                    to_step: Some(&current.id),
                    status: instance.status,
                    comment: None,
                    on_behalf_of: None,
                    reassigned_to: reassigned_to.as_ref(),
                },
            )
            .await?;
            tx.commit().await?;
            done.push(Escalation {
                task_id: task.id,
                instance_id: instance.id,
                application_id: instance.application_id,
                reassigned_to,
            });
        }
        Ok(done)
    }

    // --- delegation (E09-009) ------------------------------------------------------------

    /// `delegator` hands their tasks of `application_id` to `delegate` from `starts_at` until
    /// `ends_at`. Refused: delegating to oneself, an empty or reversed window, a window that has
    /// already ended or is longer than [`MAX_DELEGATION_DAYS`] (400), and a window overlapping
    /// another of the delegator's delegations in the application (409). The server checks that
    /// the delegate is a user. Audited as `workflow_delegate`.
    pub async fn delegate(
        &self,
        application_id: Uuid,
        delegator: &Actor,
        delegate: &str,
        starts_at: OffsetDateTime,
        ends_at: OffsetDateTime,
        comment: Option<&str>,
    ) -> Result<Delegation, WorkflowError> {
        let comment = comment_text(comment)?;
        let delegate = delegate.trim();
        if delegate.is_empty() {
            return Err(WorkflowError::Invalid(
                "name the user to delegate to".to_owned(),
            ));
        }
        if delegate.eq_ignore_ascii_case(&delegator.username) {
            return Err(WorkflowError::Invalid(
                "you cannot delegate to yourself".to_owned(),
            ));
        }
        if ends_at <= starts_at {
            return Err(WorkflowError::Invalid(
                "a delegation must end after it starts".to_owned(),
            ));
        }
        if ends_at <= OffsetDateTime::now_utc() {
            return Err(WorkflowError::Invalid(
                "this delegation would already be over".to_owned(),
            ));
        }
        if ends_at - starts_at > time::Duration::days(MAX_DELEGATION_DAYS) {
            return Err(WorkflowError::Invalid(format!(
                "a delegation lasts at most {MAX_DELEGATION_DAYS} days"
            )));
        }
        let mut tx = self.pool.begin().await?;
        // Serialises the delegator's delegations, so two overlapping ones cannot both pass.
        sqlx::query("select pg_advisory_xact_lock(hashtextextended($1::text || '/' || $2, 7))")
            .bind(application_id)
            .bind(&delegator.username)
            .execute(&mut *tx)
            .await?;
        let overlapping: Option<String> = sqlx::query_scalar(
            "select delegate from workflow_delegations
              where application_id = $1 and delegator = $2 and revoked_at is null
                and starts_at < $4 and ends_at > $3
              limit 1",
        )
        .bind(application_id)
        .bind(&delegator.username)
        .bind(starts_at)
        .bind(ends_at)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(other) = overlapping {
            return Err(WorkflowError::InvalidTransition(format!(
                "this window overlaps your delegation to `{other}`; revoke it first"
            )));
        }
        let id = rustapex_core::new_id();
        let row = sqlx::query(AssertSqlSafe(format!(
            "insert into workflow_delegations
                (id, application_id, delegator, delegate, starts_at, ends_at, comment)
             values ($1, $2, $3, $4, $5, $6, $7)
             returning {DELEGATION_COLUMNS}"
        )))
        .bind(id)
        .bind(application_id)
        .bind(&delegator.username)
        .bind(delegate)
        .bind(starts_at)
        .bind(ends_at)
        .bind(&comment)
        .fetch_one(&mut *tx)
        .await?;
        let delegation = delegation_from_row(&row)?;
        audit_delegation(&mut tx, "delegate", delegator, &delegation).await?;
        tx.commit().await?;
        Ok(delegation)
    }

    /// Ends a delegation now. Only its delegator may (403); another application's delegation
    /// is not found (404); revoking a revoked delegation is a replay. Audited as
    /// `workflow_delegation_revoke`.
    pub async fn revoke_delegation(
        &self,
        application_id: Uuid,
        id: Uuid,
        actor: &Actor,
    ) -> Result<Delegation, WorkflowError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "select {DELEGATION_COLUMNS} from workflow_delegations
              where id = $1 and application_id = $2
                for update"
        )))
        .bind(id)
        .bind(application_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| WorkflowError::NotFound(format!("unknown delegation `{id}`")))?;
        let delegation = delegation_from_row(&row)?;
        if delegation.delegator != actor.username {
            return Err(WorkflowError::NotAllowed(
                "only the user who delegated may revoke a delegation".to_owned(),
            ));
        }
        if delegation.revoked_at.is_some() {
            tx.rollback().await?;
            return Ok(delegation);
        }
        let row = sqlx::query(AssertSqlSafe(format!(
            "update workflow_delegations set revoked_at = now() where id = $1
             returning {DELEGATION_COLUMNS}"
        )))
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        let revoked = delegation_from_row(&row)?;
        audit_delegation(&mut tx, "delegation_revoke", actor, &revoked).await?;
        tx.commit().await?;
        Ok(revoked)
    }

    /// The delegations of `username` in the application, given or received, that have not
    /// ended or been revoked, by start.
    pub async fn delegations(
        &self,
        application_id: Uuid,
        username: &str,
    ) -> Result<Vec<Delegation>, WorkflowError> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "select {DELEGATION_COLUMNS} from workflow_delegations
              where application_id = $1 and (delegator = $2 or delegate = $2)
                and revoked_at is null and ends_at > now()
              order by starts_at, id
              limit 200"
        )))
        .bind(application_id)
        .bind(username)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(delegation_from_row).collect()
    }

    /// The users who delegated their tasks of the application to `delegate` at `now`. Only
    /// direct delegations count: a delegate's own delegators are never passed on.
    pub async fn delegators_of(
        &self,
        application_id: Uuid,
        delegate: &str,
        now: OffsetDateTime,
    ) -> Result<Vec<String>, WorkflowError> {
        Ok(sqlx::query_scalar(
            "select distinct delegator from workflow_delegations
              where application_id = $1 and delegate = $2 and revoked_at is null
                and starts_at <= $3 and ends_at > $3
              order by delegator",
        )
        .bind(application_id)
        .bind(delegate)
        .bind(now)
        .fetch_all(&self.pool)
        .await?)
    }
}

const DELEGATION_COLUMNS: &str = "id, application_id, delegator, delegate, starts_at, ends_at, \
     comment, created_at, revoked_at";

fn delegation_from_row(r: &PgRow) -> Result<Delegation, WorkflowError> {
    Ok(Delegation {
        id: r.try_get("id")?,
        application_id: r.try_get("application_id")?,
        delegator: r.try_get("delegator")?,
        delegate: r.try_get("delegate")?,
        starts_at: r.try_get("starts_at")?,
        ends_at: r.try_get("ends_at")?,
        comment: r.try_get("comment")?,
        created_at: r.try_get("created_at")?,
        revoked_at: r.try_get("revoked_at")?,
    })
}

/// One `audit_logs` entry per delegation change, in its transaction (ADR-0010).
async fn audit_delegation(
    tx: &mut Transaction<'_, Postgres>,
    action: &str,
    actor: &Actor,
    d: &Delegation,
) -> Result<(), WorkflowError> {
    sqlx::query(
        "insert into audit_logs
            (id, workspace_id, application_id, actor, action, object_type, object_id, new_data,
             ip_address, correlation_id)
         select $1, a.workspace_id, a.id, $3, $4, 'workflow_delegation', $5, $6, $7::inet, $8
           from applications a where a.id = $2",
    )
    .bind(rustapex_core::new_id())
    .bind(d.application_id)
    .bind(&actor.username)
    .bind(format!("workflow_{action}"))
    .bind(d.id.to_string())
    .bind(serde_json::json!({
        "delegator": d.delegator,
        "delegate": d.delegate,
        "starts_at": rfc3339(d.starts_at),
        "ends_at": rfc3339(d.ends_at),
        "comment": d.comment,
        "revoked": d.revoked_at.is_some(),
    }))
    .bind(actor.ip.as_deref())
    .bind(actor.request_id.as_deref())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}
