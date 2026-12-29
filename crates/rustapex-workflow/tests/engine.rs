//! Workflow engine against a real PostgreSQL (E09-002): the Purchase Request approval.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use async_trait::async_trait;
use rustapex_db::{DatabaseAdapter, Dialect, TableRef};
use rustapex_db_postgres::PostgresAdapter;
use rustapex_metadata::ApplicationDefinition;
use rustapex_metadata::model::Workflow;
use rustapex_workflow::{
    Actor, InstanceStatus, Outcome, Principal, SubjectAccess, SubjectResolver, TaskDecision,
    TaskStatus, WorkflowEngine, WorkflowError,
};
use serde_json::Value as Json;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const PURCHASE_REQUEST: &str = include_str!("../../../examples/purchase-request/app.yaml");
const SCHEMA: &str = include_str!("../../../examples/purchase-request/schema.sql");
const WF: &str = "purchase_approval";

/// The subject lives in the same test database; the server resolves it through its registry.
struct SameDatabase(Arc<PostgresAdapter>);

#[async_trait]
impl SubjectResolver for SameDatabase {
    async fn subject(
        &self,
        _definition: &ApplicationDefinition,
        workflow: &Workflow,
    ) -> Result<(Arc<dyn DatabaseAdapter>, SubjectAccess), WorkflowError> {
        let meta = self
            .0
            .describe_table(TableRef {
                schema: workflow.subject.schema.as_deref(),
                name: &workflow.subject.table,
            })
            .await?;
        let access = SubjectAccess::new(Dialect::Postgres, &workflow.subject, &meta)?;
        Ok((self.0.clone(), access))
    }
}

fn agus() -> Actor {
    Actor::new("agus", &["APP_USER"])
}
fn rina() -> Actor {
    Actor::new("rina", &["APPROVER"])
}
fn budi() -> Actor {
    Actor::new("budi", &["APPROVER"])
}
fn fina() -> Actor {
    Actor::new("fina", &["FINANCE"])
}

struct Fixture {
    pool: PgPool,
    engine: WorkflowEngine,
    app: Uuid,
}

/// The example definition as JSON, optionally edited.
fn definition(edit: impl FnOnce(&mut Json)) -> Json {
    let validated = rustapex_metadata::load(PURCHASE_REQUEST, rustapex_metadata::Format::Yaml)
        .expect("example is valid");
    let mut doc = validated.document;
    edit(&mut doc);
    rustapex_metadata::validate(&doc).expect("edited example is valid");
    doc
}

async fn publish_version(pool: &PgPool, app: Uuid, revision: i32, doc: &Json) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query("update application_versions set status = 'superseded' where application_id = $1 and status = 'published'")
        .bind(app)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "insert into application_versions
            (id, application_id, revision, version, schema_version, status, definition, checksum,
             created_by, published_at)
         values ($1, $2, $3, '1.7.0', '1.3', 'published', $4, repeat('0', 64), 'test', now())",
    )
    .bind(id)
    .bind(app)
    .bind(revision)
    .bind(doc)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "update applications set published_version_id = $2, status = 'published' where id = $1",
    )
    .bind(app)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn setup(pool: PgPool, doc: Json) -> Fixture {
    sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
    let app = Uuid::now_v7();
    sqlx::query(
        "insert into applications (id, workspace_id, app_key, name, slug)
         values ($1, '0193a000-0000-7000-8000-000000000001', 'app_purchase_request',
                 'Purchase Request', 'purchase-request')",
    )
    .bind(app)
    .execute(&pool)
    .await
    .unwrap();
    publish_version(&pool, app, 1, &doc).await;
    let engine = WorkflowEngine::new(
        pool.clone(),
        Arc::new(SameDatabase(Arc::new(PostgresAdapter::new(pool.clone())))),
    );
    Fixture { pool, engine, app }
}

impl Fixture {
    /// A new request of `amount`; returns its key.
    async fn request(&self, amount: i64) -> String {
        let id: i64 = sqlx::query_scalar(
            "insert into purchase_requests (department, description, amount)
             values ('IT', 'Laptops', $1) returning id",
        )
        .bind(amount)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        id.to_string()
    }

    async fn status(&self, key: &str) -> String {
        sqlx::query_scalar("select status from purchase_requests where id = $1::bigint")
            .bind(key)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn submit(&self, key: &str, actor: &Actor) -> Result<Outcome, WorkflowError> {
        self.engine.submit(self.app, WF, key, actor, None).await
    }

    async fn event_count(&self) -> i64 {
        sqlx::query_scalar("select count(*) from workflow_events")
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

fn task(o: &Outcome) -> Uuid {
    o.open_task.as_ref().expect("an open task").id
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn small_request_needs_department_approval_only(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(1_000_000).await;

    let started = f.submit(&key, &agus()).await.unwrap();
    assert_eq!(started.instance.status, InstanceStatus::Running);
    assert_eq!(started.instance.current_step, "department_approval");
    assert!(!started.replayed);
    let t = started.open_task.as_ref().unwrap();
    assert_eq!(t.assignee_role.as_deref(), Some("APPROVER"));
    assert_eq!(f.status(&key).await, "SUBMITTED");
    // The payload is the row as submitted.
    assert_eq!(started.instance.payload["amount"], "1000000");

    let done = f
        .engine
        .decide(
            t.id,
            TaskDecision::Approve,
            &rina(),
            Some("  Budget available  "),
        )
        .await
        .unwrap();
    assert_eq!(done.instance.status, InstanceStatus::Approved);
    assert_eq!(done.instance.current_step, "approved");
    assert_eq!(done.instance.ended_by.as_deref(), Some("rina"));
    assert!(done.open_task.is_none());
    assert_eq!(f.status(&key).await, "APPROVED");

    let events = f.engine.events(done.instance.id).await.unwrap();
    let trail: Vec<_> = events
        .iter()
        .map(|e| (e.action.as_str(), e.actor.as_str(), e.to_step.as_deref()))
        .collect();
    assert_eq!(
        trail,
        [
            ("submit", "agus", Some("department_approval")),
            ("approve", "rina", Some("approved"))
        ]
    );
    assert_eq!(events[1].comment.as_deref(), Some("Budget available"));
    let tasks = f.engine.tasks(done.instance.id).await.unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].status, TaskStatus::Completed);
    assert_eq!(tasks[0].decision, Some(TaskDecision::Approve));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn large_request_also_needs_finance(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(75_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();

    let at_finance = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert_eq!(at_finance.instance.status, InstanceStatus::Running);
    assert_eq!(at_finance.instance.current_step, "finance_review");
    assert_eq!(
        at_finance
            .open_task
            .as_ref()
            .unwrap()
            .assignee_role
            .as_deref(),
        Some("FINANCE")
    );
    assert_eq!(f.status(&key).await, "SUBMITTED");

    // The department approver cannot take the finance step.
    let err = f
        .engine
        .decide(task(&at_finance), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");

    let rejected = f
        .engine
        .decide(
            task(&at_finance),
            TaskDecision::Reject,
            &fina(),
            Some("Over budget"),
        )
        .await
        .unwrap();
    assert_eq!(rejected.instance.status, InstanceStatus::Rejected);
    assert_eq!(f.status(&key).await, "REJECTED");
    // Rejected is final.
    let err = f.submit(&key, &agus()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn routing_uses_the_threshold_and_the_row_as_submitted(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;

    // Exactly the threshold is not "greater than": department approval only.
    let at_limit = f.request(50_000_000).await;
    let started = f.submit(&at_limit, &agus()).await.unwrap();
    let done = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert_eq!(done.instance.status, InstanceStatus::Approved);
    assert_eq!(f.status(&at_limit).await, "APPROVED");

    // One rupiah more needs finance, in sequence: department first, then finance.
    let above = f.request(50_000_001).await;
    let started = f.submit(&above, &agus()).await.unwrap();
    assert_eq!(started.instance.current_step, "department_approval");
    // Finance cannot skip ahead and take the department step.
    let err = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &fina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");

    // Lowering the amount after submit does not change the route: conditions read the
    // payload snapshot, not the live row.
    sqlx::query("update purchase_requests set amount = 1000 where id = $1::bigint")
        .bind(&above)
        .execute(&f.pool)
        .await
        .unwrap();
    let at_finance = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert_eq!(at_finance.instance.current_step, "finance_review");
    assert_eq!(at_finance.instance.payload["amount"], "50000001");
    let done = f
        .engine
        .decide(task(&at_finance), TaskDecision::Approve, &fina(), None)
        .await
        .unwrap();
    assert_eq!(done.instance.status, InstanceStatus::Approved);
    assert_eq!(done.instance.ended_by.as_deref(), Some("fina"));
    let steps: Vec<_> = f
        .engine
        .events(done.instance.id)
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.actor, e.to_step))
        .collect();
    assert_eq!(
        steps,
        [
            ("agus".to_owned(), Some("department_approval".to_owned())),
            ("rina".to_owned(), Some("finance_review".to_owned())),
            ("fina".to_owned(), Some("approved".to_owned())),
        ]
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn invalid_transitions_are_refused_and_change_nothing(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(1_000_000).await;

    // Start roles, unknown workflow, unknown or malformed record.
    let err = f.submit(&key, &rina()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    let err = f
        .engine
        .submit(f.app, "no_such_workflow", &key, &agus(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotFound(_)), "{err}");
    let err = f.submit("999999", &agus()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::NotFound(_)), "{err}");
    let err = f.submit("not-a-number", &agus()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::Invalid(_)), "{err}");
    let err = f
        .engine
        .submit(Uuid::now_v7(), WF, &key, &agus(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotFound(_)), "{err}");
    assert_eq!(f.event_count().await, 0);

    let started = f.submit(&key, &agus()).await.unwrap();
    let t = task(&started);
    // Someone else cannot submit the same record again.
    let err = f
        .submit(&key, &Actor::new("dewi", &["APP_USER"]))
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::AlreadyRunning), "{err}");
    // The initiator cannot approve their own request; unknown tasks do not exist.
    let err = f
        .engine
        .decide(t, TaskDecision::Approve, &agus(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    let err = f
        .engine
        .decide(Uuid::now_v7(), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotFound(_)), "{err}");
    let long = "x".repeat(rustapex_workflow::MAX_COMMENT_CHARS + 1);
    let err = f
        .engine
        .decide(t, TaskDecision::Approve, &rina(), Some(&long))
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::Invalid(_)), "{err}");
    // Only the initiator cancels.
    let err = f
        .engine
        .cancel(started.instance.id, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    assert_eq!(f.event_count().await, 1, "only the submit");

    let approved = f
        .engine
        .decide(t, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    // Decided by someone else, a different decision by the same user, a finished request.
    let err = f
        .engine
        .decide(t, TaskDecision::Approve, &budi(), None)
        .await
        .unwrap_err();
    assert!(
        matches!(err, WorkflowError::AlreadyDecided { ref by, .. } if by == "rina"),
        "{err}"
    );
    let err = f
        .engine
        .decide(t, TaskDecision::Reject, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::AlreadyDecided { .. }), "{err}");
    let err = f
        .engine
        .cancel(approved.instance.id, &agus(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
    let err = f.submit(&key, &agus()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
    assert_eq!(f.event_count().await, 2);
    assert_eq!(f.status(&key).await, "APPROVED");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn repeated_actions_are_idempotent(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(75_000_000).await;

    let first = f.submit(&key, &agus()).await.unwrap();
    let again = f.submit(&key, &agus()).await.unwrap();
    assert!(again.replayed);
    assert_eq!(again.instance.id, first.instance.id);
    assert_eq!(again.open_task, first.open_task);

    let t = task(&first);
    let approved = f
        .engine
        .decide(t, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    let replay = f
        .engine
        .decide(t, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert!(replay.replayed && !approved.replayed);
    assert_eq!(replay.instance, approved.instance);
    assert_eq!(
        replay.open_task, approved.open_task,
        "no second finance task"
    );

    let cancelled = f
        .engine
        .cancel(first.instance.id, &agus(), Some("Not needed"))
        .await
        .unwrap();
    assert_eq!(cancelled.instance.status, InstanceStatus::Cancelled);
    let replay = f
        .engine
        .cancel(first.instance.id, &agus(), None)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(
        f.event_count().await,
        3,
        "submit, approve, cancel — once each"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn concurrent_decisions_on_one_task_apply_once(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    for round in 0..5 {
        let key = f.request(75_000_000).await;
        let started = f.submit(&key, &agus()).await.unwrap();
        let t = task(&started);
        let (r, b2) = (rina(), budi());
        let (a, b) = tokio::join!(
            f.engine.decide(t, TaskDecision::Approve, &r, None),
            f.engine.decide(t, TaskDecision::Reject, &b2, None),
        );
        let oks = [a.is_ok(), b.is_ok()].iter().filter(|x| **x).count();
        assert_eq!(
            oks, 1,
            "round {round}: exactly one decision wins: {a:?} / {b:?}"
        );
        let loser = if a.is_ok() { b } else { a };
        assert!(
            matches!(loser, Err(WorkflowError::AlreadyDecided { .. })),
            "round {round}: {loser:?}"
        );
        let decisions: i64 = sqlx::query_scalar(
            "select count(*) from workflow_events where instance_id = $1 and action <> 'submit'",
        )
        .bind(started.instance.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert_eq!(decisions, 1, "round {round}");
        let open: i64 = sqlx::query_scalar(
            "select count(*) from workflow_tasks where instance_id = $1 and status = 'open'",
        )
        .bind(started.instance.id)
        .fetch_one(&f.pool)
        .await
        .unwrap();
        assert!(open <= 1, "round {round}");
    }

    // Two users submitting the same record at once: one instance.
    let key = f.request(1_000_000).await;
    let dewi = Actor::new("dewi", &["APP_USER"]);
    let initiator = agus();
    let (a, b) = tokio::join!(f.submit(&key, &initiator), f.submit(&key, &dewi));
    assert_eq!([a.is_ok(), b.is_ok()].iter().filter(|x| **x).count(), 1);
    let running: i64 = sqlx::query_scalar(
        "select count(*) from workflow_instances where business_key = $1 and status = 'running'",
    )
    .bind(&key)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(running, 1);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn return_and_cancel_reopen_the_record(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(75_000_000).await;
    let first = f.submit(&key, &agus()).await.unwrap();

    let returned = f
        .engine
        .decide(
            task(&first),
            TaskDecision::Return,
            &rina(),
            Some("Attach the quote"),
        )
        .await
        .unwrap();
    assert_eq!(returned.instance.status, InstanceStatus::Returned);
    assert!(returned.open_task.is_none());
    assert_eq!(f.status(&key).await, "DRAFT");

    // The initiator fixes the amount and submits again: a new instance re-reads the row.
    sqlx::query("update purchase_requests set amount = 2000000 where id = $1::bigint")
        .bind(&key)
        .execute(&f.pool)
        .await
        .unwrap();
    let second = f.submit(&key, &agus()).await.unwrap();
    assert_ne!(second.instance.id, first.instance.id);
    assert_eq!(second.instance.payload["amount"], "2000000");
    // Now below the finance threshold: one approval ends it.
    let done = f
        .engine
        .decide(task(&second), TaskDecision::Approve, &budi(), None)
        .await
        .unwrap();
    assert_eq!(done.instance.status, InstanceStatus::Approved);

    // Cancel closes the open task.
    let other = f.request(5_000_000).await;
    let started = f.submit(&other, &agus()).await.unwrap();
    let cancelled = f
        .engine
        .cancel(started.instance.id, &agus(), None)
        .await
        .unwrap();
    assert_eq!(cancelled.instance.status, InstanceStatus::Cancelled);
    assert_eq!(f.status(&other).await, "DRAFT");
    let tasks = f.engine.tasks(started.instance.id).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Cancelled);
    let err = f
        .engine
        .decide(tasks[0].id, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
    let latest = f.engine.latest(f.app, WF, &other).await.unwrap().unwrap();
    assert_eq!(latest.id, started.instance.id);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_failed_status_write_rolls_the_transition_back(pool: PgPool) {
    // `RETURNED` violates the table's status check constraint.
    let doc = definition(|d| d["workflows"][0]["return_status"] = "RETURNED".into());
    let f = setup(pool, doc).await;
    let key = f.request(1_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();
    let t = task(&started);

    let err = f
        .engine
        .decide(t, TaskDecision::Return, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::Datasource(_)), "{err}");
    let instance = f.engine.instance(started.instance.id).await.unwrap();
    assert_eq!(instance.status, InstanceStatus::Running);
    let tasks = f.engine.tasks(instance.id).await.unwrap();
    assert_eq!(tasks[0].status, TaskStatus::Open);
    assert_eq!(f.event_count().await, 1);
    assert_eq!(f.status(&key).await, "SUBMITTED");
    // The task can still be decided.
    f.engine
        .decide(t, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn instances_keep_the_workflow_they_started_with(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(75_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();

    // A newer version drops the finance review.
    let v2 = definition(|d| {
        let wf = &mut d["workflows"][0];
        wf["steps"][0]["on_approve"] = "approved".into();
        let steps = wf["steps"].as_array_mut().unwrap();
        steps.retain(|s| s["id"] != "finance_review");
    });
    publish_version(&f.pool, f.app, 2, &v2).await;

    let next = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert_eq!(
        next.instance.current_step, "finance_review",
        "routes of the original version"
    );

    let key2 = f.request(75_000_000).await;
    let new = f.submit(&key2, &agus()).await.unwrap();
    let done = f
        .engine
        .decide(task(&new), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert_eq!(
        done.instance.status,
        InstanceStatus::Approved,
        "new instances use v2"
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn column_assignees_and_append_only_trail(pool: PgPool) {
    let doc = definition(|d| {
        d["workflows"][0]["steps"][0]["assignee"] = serde_json::json!({ "column": "approver" });
    });
    let f = setup(pool, doc).await;
    sqlx::query("alter table purchase_requests add column approver varchar(200)")
        .execute(&f.pool)
        .await
        .unwrap();

    // No approver named on the record: the request cannot start.
    let key = f.request(1_000_000).await;
    let err = f.submit(&key, &agus()).await.unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
    assert_eq!(f.status(&key).await, "DRAFT");

    sqlx::query("update purchase_requests set approver = 'Budi' where id = $1::bigint")
        .bind(&key)
        .execute(&f.pool)
        .await
        .unwrap();
    let started = f.submit(&key, &agus()).await.unwrap();
    let t = started.open_task.as_ref().unwrap();
    assert_eq!(t.assignee_role, None);
    assert_eq!(t.assignee_users, ["budi"]);
    // The inbox follows the assignment: budi (by name, without any role) sees it, rina
    // (approver role) does not.
    let budi_without_role = Actor::new("budi", &[]);
    let inbox = f.engine.inbox(f.app, &budi_without_role).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].task.id, t.id);
    assert!(f.engine.inbox(f.app, &rina()).await.unwrap().is_empty());
    assert!(
        f.engine
            .inbox(Uuid::now_v7(), &budi_without_role)
            .await
            .unwrap()
            .is_empty()
    );
    // Holding the approver role is not enough: the task is budi's.
    let err = f
        .engine
        .decide(t.id, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    f.engine
        .decide(t.id, TaskDecision::Approve, &budi_without_role, None)
        .await
        .unwrap();
    assert!(
        f.engine
            .inbox(f.app, &budi_without_role)
            .await
            .unwrap()
            .is_empty(),
        "decided tasks leave the inbox"
    );

    let err = sqlx::query("update workflow_events set actor = 'mallory'")
        .execute(&f.pool)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("append-only"), "{err}");
    let err = sqlx::query("delete from workflow_events")
        .execute(&f.pool)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("append-only"), "{err}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn every_transition_is_audited_with_actor_and_comment(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let with_request = |a: Actor| a.with_request(Some("203.0.113.9".into()), Some("req-42".into()));
    let key = f.request(75_000_000).await;

    let started = f
        .engine
        .submit(
            f.app,
            WF,
            &key,
            &with_request(agus()),
            Some("Urgent: server room"),
        )
        .await
        .unwrap();
    let approved = f
        .engine
        .decide(
            task(&started),
            TaskDecision::Approve,
            &with_request(rina()),
            Some("Fine by me"),
        )
        .await
        .unwrap();
    // A replay writes no second audit entry.
    f.engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    f.engine
        .decide(
            task(&approved),
            TaskDecision::Return,
            &fina(),
            Some("Attach the quote"),
        )
        .await
        .unwrap();
    let again = f.submit(&key, &agus()).await.unwrap();
    f.engine
        .cancel(again.instance.id, &agus(), Some("Bought elsewhere"))
        .await
        .unwrap();
    // A refused action writes nothing.
    let other = f.request(1_000).await;
    let run = f.submit(&other, &agus()).await.unwrap();
    f.engine
        .decide(
            task(&run),
            TaskDecision::Reject,
            &agus(),
            Some("self-reject"),
        )
        .await
        .unwrap_err();
    f.engine
        .decide(task(&run), TaskDecision::Reject, &budi(), Some("No budget"))
        .await
        .unwrap();

    type AuditRow = (
        String,
        String,
        String,
        Json,
        Option<String>,
        Option<String>,
        Option<Uuid>,
    );
    let rows: Vec<AuditRow> = sqlx::query_as(
        "select action, actor, object_type, new_data, host(ip_address), correlation_id,
                    application_id
               from audit_logs where action like 'workflow_%' order by created_at, id",
    )
    .fetch_all(&f.pool)
    .await
    .unwrap();
    let summary: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.0.as_str(),
                r.1.as_str(),
                r.3["comment"].as_str().unwrap_or(""),
                r.3["status"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("workflow_submit", "agus", "Urgent: server room", "running"),
            ("workflow_approve", "rina", "Fine by me", "running"),
            ("workflow_return", "fina", "Attach the quote", "returned"),
            ("workflow_submit", "agus", "", "running"),
            ("workflow_cancel", "agus", "Bought elsewhere", "cancelled"),
            ("workflow_submit", "agus", "", "running"),
            ("workflow_reject", "budi", "No budget", "rejected"),
        ]
    );
    let first = &rows[0];
    assert_eq!(first.2, "workflow_instance");
    assert_eq!(first.3["key"], key.as_str());
    assert_eq!(first.3["workflow"], WF);
    assert_eq!(first.3["to_step"], "department_approval");
    assert_eq!(first.4.as_deref(), Some("203.0.113.9"));
    assert_eq!(first.5.as_deref(), Some("req-42"));
    assert_eq!(first.6, Some(f.app));
    assert_eq!(rows[1].3["from_step"], "department_approval");
    assert_eq!(rows[1].3["to_step"], "finance_review");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn history_lists_every_round_of_one_record(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(1_000_000).await;
    let other = f.request(2_000_000).await;

    let first = f.submit(&key, &agus()).await.unwrap();
    f.engine
        .cancel(first.instance.id, &agus(), Some("Wrong department"))
        .await
        .unwrap();
    // Another record's trail stays out of this one's history.
    f.submit(&other, &agus()).await.unwrap();
    let second = f
        .engine
        .submit(f.app, WF, &key, &agus(), Some("Fixed"))
        .await
        .unwrap();
    f.engine
        .decide(task(&second), TaskDecision::Approve, &rina(), Some("OK"))
        .await
        .unwrap();

    let history = f.engine.history(f.app, WF, &key).await.unwrap();
    let trail: Vec<_> = history
        .iter()
        .map(|e| {
            (
                e.action.as_str(),
                e.actor.as_str(),
                e.comment.as_deref(),
                e.to_step.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        trail,
        [
            ("submit", "agus", None, Some("department_approval")),
            ("cancel", "agus", Some("Wrong department"), None),
            ("submit", "agus", Some("Fixed"), Some("department_approval")),
            ("approve", "rina", Some("OK"), Some("approved")),
        ]
    );
    // Two rounds, two instances, in time order.
    assert_eq!(history[0].instance_id, first.instance.id);
    assert_eq!(history[2].instance_id, second.instance.id);
    assert!(
        history
            .windows(2)
            .all(|w| w[0].created_at <= w[1].created_at)
    );

    // Nothing for a record that never went through the workflow, another workflow id or
    // another application.
    let fresh = f.request(3_000_000).await;
    assert!(
        f.engine
            .history(f.app, WF, &fresh)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        f.engine
            .history(f.app, "other", &key)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        f.engine
            .history(Uuid::now_v7(), WF, &key)
            .await
            .unwrap()
            .is_empty()
    );
}

// --- due dates, escalation and delegation (E09-009) --------------------------------------

/// The example with a service level on department approval.
fn with_sla(sla: Json) -> Json {
    definition(|d| {
        let steps = d["workflows"][0]["steps"].as_array_mut().unwrap();
        let dept = steps
            .iter_mut()
            .find(|s| s["id"] == "department_approval")
            .unwrap();
        dept["sla"] = sla;
    })
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn overdue_tasks_escalate_once_to_the_escalation_role(pool: PgPool) {
    let f = setup(
        pool,
        with_sla(serde_json::json!({ "due_in": "2d", "escalate_to": { "role": "FINANCE" } })),
    )
    .await;
    let key = f.request(1_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();
    let t = started.open_task.clone().unwrap();
    let due = t.due_at.expect("a due date from the sla");
    let expected = now() + Duration::days(2);
    assert!(
        (due - expected).abs() < Duration::minutes(1),
        "{due} vs {expected}"
    );
    assert!(t.escalated_at.is_none());

    // Not yet due: nothing happens.
    assert!(
        f.engine
            .escalate_overdue(now(), 100)
            .await
            .unwrap()
            .is_empty()
    );

    let later = now() + Duration::days(3);
    let done = f.engine.escalate_overdue(later, 100).await.unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].task_id, t.id);
    assert_eq!(
        done[0].reassigned_to,
        Some(serde_json::json!({ "role": "FINANCE" }))
    );
    // Exactly once: a second sweep finds nothing.
    assert!(
        f.engine
            .escalate_overdue(later, 100)
            .await
            .unwrap()
            .is_empty()
    );

    let task = f.engine.task(t.id).await.unwrap().task;
    assert_eq!(task.assignee_role.as_deref(), Some("FINANCE"));
    assert!(task.escalated_at.is_some());
    assert!(task.overdue_at(later));
    // The department approver lost it; finance decides it.
    let err = f
        .engine
        .decide(t.id, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    assert_eq!(f.engine.inbox(f.app, &fina()).await.unwrap().len(), 1);
    let approved = f
        .engine
        .decide(t.id, TaskDecision::Approve, &fina(), None)
        .await
        .unwrap();
    assert_eq!(approved.instance.status, InstanceStatus::Approved);

    let events = f.engine.events(approved.instance.id).await.unwrap();
    let trail: Vec<_> = events
        .iter()
        .map(|e| (e.action.as_str(), e.actor.as_str()))
        .collect();
    assert_eq!(
        trail,
        [
            ("submit", "agus"),
            ("escalate", "system"),
            ("approve", "fina")
        ]
    );
    let audit: Json = sqlx::query_scalar(
        "select new_data from audit_logs where action = 'workflow_escalate' and actor = 'system'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(
        audit["reassigned_to"],
        serde_json::json!({ "role": "FINANCE" })
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn without_escalate_to_an_overdue_task_is_only_marked(pool: PgPool) {
    let f = setup(pool, with_sla(serde_json::json!({ "due_in": "1h" }))).await;
    let key = f.request(1_000_000).await;
    let t = f.submit(&key, &agus()).await.unwrap().open_task.unwrap();
    let done = f
        .engine
        .escalate_overdue(now() + Duration::hours(2), 100)
        .await
        .unwrap();
    assert_eq!(done.len(), 1);
    assert!(done[0].reassigned_to.is_none());
    let marked = f.engine.task(t.id).await.unwrap().task;
    assert_eq!(marked.assignee_role.as_deref(), Some("APPROVER"));
    assert!(marked.escalated_at.is_some());
    // The approver still decides it.
    f.engine
        .decide(t.id, TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    // A step without an sla has no due date: a large request's finance task.
    let big = f.request(75_000_000).await;
    let started = f.submit(&big, &agus()).await.unwrap();
    let at_finance = f
        .engine
        .decide(task(&started), TaskDecision::Approve, &rina(), None)
        .await
        .unwrap();
    assert!(at_finance.open_task.unwrap().due_at.is_none());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn concurrent_sweeps_handle_each_task_once(pool: PgPool) {
    let f = setup(
        pool,
        with_sla(serde_json::json!({ "due_in": "1h", "escalate_to": { "users": ["fina"] } })),
    )
    .await;
    for amount in [1_000_000, 2_000_000, 3_000_000, 4_000_000, 5_000_000] {
        let key = f.request(amount).await;
        f.submit(&key, &agus()).await.unwrap();
    }
    let later = now() + Duration::hours(2);
    let (a, b, c) = tokio::join!(
        f.engine.escalate_overdue(later, 100),
        f.engine.escalate_overdue(later, 100),
        f.engine.escalate_overdue(later, 100),
    );
    let mut ids: Vec<Uuid> = [a.unwrap(), b.unwrap(), c.unwrap()]
        .into_iter()
        .flatten()
        .map(|e| e.task_id)
        .collect();
    assert_eq!(ids.len(), 5, "every task once");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 5, "no task twice");
    let escalations: i64 =
        sqlx::query_scalar("select count(*) from workflow_events where action = 'escalate'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(escalations, 5);
    // Reassigned to the named user; the limit bounds one sweep.
    assert_eq!(
        f.engine
            .inbox(f.app, &Actor::new("fina", &[]))
            .await
            .unwrap()
            .len(),
        5
    );
}

/// `actor` standing in for the delegators the engine finds for them now (what the server does).
async fn with_delegations(f: &Fixture, actor: Actor, roles: &[(&str, &[&str])]) -> Actor {
    let delegators = f
        .engine
        .delegators_of(f.app, &actor.username, now())
        .await
        .unwrap();
    let principals = delegators
        .iter()
        .map(|d| {
            let r = roles
                .iter()
                .find(|(u, _)| u == d)
                .map_or(&[][..], |(_, r)| r);
            Principal::new(d.clone(), r)
        })
        .collect();
    actor.with_delegators(principals)
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_delegate_sees_and_decides_the_delegators_tasks(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let key = f.request(1_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();
    let dewi = Actor::new("dewi", &["APP_USER"]);
    let rina_roles: &[(&str, &[&str])] = &[("rina", &["APPROVER"])];

    // Before any delegation dewi has nothing and may decide nothing.
    let plain = with_delegations(&f, dewi.clone(), rina_roles).await;
    assert!(plain.on_behalf.is_empty());
    assert!(f.engine.inbox(f.app, &plain).await.unwrap().is_empty());

    let d = f
        .engine
        .delegate(
            f.app,
            &rina(),
            "dewi",
            now() - Duration::hours(1),
            now() + Duration::days(7),
            Some("On leave"),
        )
        .await
        .unwrap();
    assert_eq!(
        (d.delegator.as_str(), d.delegate.as_str()),
        ("rina", "dewi")
    );
    assert!(d.active_at(now()));

    let dewi = with_delegations(&f, dewi, rina_roles).await;
    let inbox = f.engine.inbox(f.app, &dewi).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].on_behalf_of.as_deref(), Some("rina"));
    // rina still sees and may decide her own tasks.
    assert_eq!(
        f.engine.inbox(f.app, &rina()).await.unwrap()[0].on_behalf_of,
        None
    );

    let done = f
        .engine
        .decide(
            task(&started),
            TaskDecision::Approve,
            &dewi,
            Some("For rina"),
        )
        .await
        .unwrap();
    assert_eq!(done.instance.status, InstanceStatus::Approved);
    let events = f.engine.events(done.instance.id).await.unwrap();
    assert_eq!(events[1].actor, "dewi");
    assert_eq!(events[1].on_behalf_of.as_deref(), Some("rina"));
    let audit: Json =
        sqlx::query_scalar("select new_data from audit_logs where action = 'workflow_approve'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(audit["on_behalf_of"], "rina");
    let created: i64 =
        sqlx::query_scalar("select count(*) from audit_logs where action = 'workflow_delegate'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    assert_eq!(created, 1);

    // Revoked: dewi no longer stands in for rina.
    let other = f.request(2_000_000).await;
    f.submit(&other, &agus()).await.unwrap();
    let err = f
        .engine
        .revoke_delegation(f.app, d.id, &dewi)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
    let revoked = f
        .engine
        .revoke_delegation(f.app, d.id, &rina())
        .await
        .unwrap();
    assert!(revoked.revoked_at.is_some());
    // Revoking again is a replay (no second audit entry).
    f.engine
        .revoke_delegation(f.app, d.id, &rina())
        .await
        .unwrap();
    let revokes: i64 = sqlx::query_scalar(
        "select count(*) from audit_logs where action = 'workflow_delegation_revoke'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(revokes, 1);
    let dewi = with_delegations(&f, Actor::new("dewi", &["APP_USER"]), rina_roles).await;
    assert!(dewi.on_behalf.is_empty());
    assert!(f.engine.inbox(f.app, &dewi).await.unwrap().is_empty());
    let err = f
        .engine
        .revoke_delegation(Uuid::now_v7(), d.id, &rina())
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotFound(_)), "{err}");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn delegations_are_checked_and_never_transitive(pool: PgPool) {
    let f = setup(pool, definition(|_| {})).await;
    let at = now();
    let week = at + Duration::days(7);
    let refused = |r: Result<_, WorkflowError>| match r {
        Err(WorkflowError::Invalid(m)) => m,
        other => panic!("expected Invalid, got {other:?}"),
    };
    let e = &f.engine;
    assert!(refused(e.delegate(f.app, &rina(), "RINA", at, week, None).await).contains("yourself"));
    assert!(refused(e.delegate(f.app, &rina(), " ", at, week, None).await).contains("name"));
    assert!(
        refused(e.delegate(f.app, &rina(), "dewi", week, at, None).await).contains("end after")
    );
    assert!(
        refused(
            e.delegate(
                f.app,
                &rina(),
                "dewi",
                at - Duration::days(9),
                at - Duration::days(2),
                None
            )
            .await
        )
        .contains("already be over")
    );
    assert!(
        refused(
            e.delegate(f.app, &rina(), "dewi", at, at + Duration::days(400), None)
                .await
        )
        .contains("at most 366 days")
    );

    e.delegate(f.app, &rina(), "dewi", at, week, None)
        .await
        .unwrap();
    // Overlapping windows of the same delegator are refused; a later one is fine.
    let err = e
        .delegate(
            f.app,
            &rina(),
            "budi",
            at + Duration::days(3),
            at + Duration::days(10),
            None,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::InvalidTransition(_)), "{err}");
    e.delegate(f.app, &rina(), "budi", week, week + Duration::days(2), None)
        .await
        .unwrap();
    // A future delegation is listed but not active yet.
    assert_eq!(
        e.delegators_of(f.app, "budi", at).await.unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        e.delegators_of(f.app, "budi", week + Duration::hours(1))
            .await
            .unwrap(),
        ["rina"]
    );
    assert_eq!(e.delegations(f.app, "rina").await.unwrap().len(), 2);

    // dewi delegates onwards to agus: agus stands in for dewi only, never for rina.
    e.delegate(f.app, &Actor::new("dewi", &[]), "agus", at, week, None)
        .await
        .unwrap();
    assert_eq!(e.delegators_of(f.app, "agus", at).await.unwrap(), ["dewi"]);

    // A delegate does not decide their own request on behalf of the approver.
    let key = f.request(1_000_000).await;
    let own = f
        .submit(&key, &Actor::new("dewi", &["APP_USER"]))
        .await
        .unwrap();
    let dewi = with_delegations(
        &f,
        Actor::new("dewi", &["APP_USER"]),
        &[("rina", &["APPROVER"])],
    )
    .await;
    assert!(e.inbox(f.app, &dewi).await.unwrap().is_empty());
    let err = e
        .decide(task(&own), TaskDecision::Approve, &dewi, None)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkflowError::NotAllowed(_)), "{err}");
}

// --- notifications (E11-005) ---------------------------------------------------------------

async fn mail_jobs(pool: &PgPool) -> Vec<String> {
    sqlx::query_scalar(
        "select payload->>'reason' from jobs where kind = 'mail.approval_request' order by created_at",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn new_and_escalated_tasks_queue_one_notification_each(pool: PgPool) {
    let f = setup(
        pool,
        with_sla(serde_json::json!({ "due_in": "1h", "escalate_to": { "role": "FINANCE" } })),
    )
    .await;
    let key = f.request(1_000_000).await;
    let started = f.submit(&key, &agus()).await.unwrap();
    // A replayed submit adds no second job.
    f.submit(&key, &agus()).await.unwrap();
    assert_eq!(mail_jobs(&f.pool).await, ["assigned"]);
    f.engine
        .escalate_overdue(now() + Duration::hours(2), 100)
        .await
        .unwrap();
    assert_eq!(mail_jobs(&f.pool).await, ["assigned", "escalated"]);
    let payload: Json = sqlx::query_scalar(
        "select payload from jobs where kind = 'mail.approval_request' and payload->>'reason' = 'escalated'",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert_eq!(payload["task_id"], task(&started).to_string());
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn an_overdue_mark_without_escalate_to_tells_nobody_new(pool: PgPool) {
    let g = setup(pool, with_sla(serde_json::json!({ "due_in": "1h" }))).await;
    let other = g.request(2_000_000).await;
    g.submit(&other, &agus()).await.unwrap();
    let before = mail_jobs(&g.pool).await.len();
    g.engine
        .escalate_overdue(now() + Duration::hours(2), 100)
        .await
        .unwrap();
    assert_eq!(mail_jobs(&g.pool).await.len(), before);
}
