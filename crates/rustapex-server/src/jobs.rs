//! The platform's background jobs (E11-004, ADR-0026): which kinds this server runs and what
//! it schedules.
//!
//! - `workflow.escalate_overdue` (E09-009): marks overdue workflow tasks and reassigns them as
//!   their step's `sla` says. Scheduled every `RUSTAPEX_WORKFLOW_SWEEP_SECONDS`.
//! - `jobs.prune`: deletes succeeded jobs older than `RUSTAPEX_JOBS_RETENTION_DAYS`, daily.
//! - `mail.approval_request` (E11-005): emails the approvers of a new or escalated task;
//!   enqueued by the workflow engine.
//! - `webhook.event` and `webhook.deliver` (E11-003): fan a workflow event out to the
//!   subscribed webhooks and send each signed delivery.
//! - `plugin.invoke` (E12-001): sends one signed request to an action plugin; queued by the
//!   plugin steps of a successful page submit and by plugin jobs.
//! - `app.jobs.schedule` and `app.job` (E02-008, ADR-0049): queue the next slot of every
//!   scheduled application job, scheduled every `app_jobs_every`, and run one application job.

use async_trait::async_trait;
use rustapex_jobs::{Job, JobHandler, JobQueue, Schedule, Worker};
use rustapex_mail::Mailer;
use rustapex_workflow::{APPROVAL_REQUEST_JOB, WorkflowEngine};
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;

use crate::AppState;
use crate::notifications::ApprovalMail;
use crate::webhooks::{WebhookDeliver, WebhookEvent};

/// Escalates overdue workflow tasks.
pub const ESCALATE_OVERDUE: &str = "workflow.escalate_overdue";
/// Deletes old succeeded jobs.
pub const PRUNE: &str = "jobs.prune";
pub use crate::routes::app_jobs::{APP_JOB, APP_JOB_SCHEDULE, schedule_app_jobs};

/// Most overdue tasks one escalation job handles; the next slot continues.
const ESCALATION_BATCH: usize = 500;

struct EscalateOverdue(WorkflowEngine);

#[async_trait]
impl JobHandler for EscalateOverdue {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        let done = self
            .0
            .escalate_overdue(OffsetDateTime::now_utc(), ESCALATION_BATCH)
            .await
            .map_err(|e| format!("escalation failed: {e}"))?;
        if !done.is_empty() {
            tracing::info!(escalated = done.len(), "escalated overdue workflow tasks");
        }
        Ok(())
    }
}

struct Prune {
    queue: JobQueue,
    older_than: Duration,
}

#[async_trait]
impl JobHandler for Prune {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        let deleted = self
            .queue
            .prune(self.older_than)
            .await
            .map_err(|e| format!("prune failed: {e}"))?;
        tracing::info!(deleted, "pruned finished jobs");
        Ok(())
    }
}

/// This replica's id in the job trail: host name and process id.
fn worker_id() -> String {
    let host = std::env::var("HOSTNAME").unwrap_or_else(|_| "rustapex".to_owned());
    format!("{host}:{}", std::process::id())
}

/// What the server's worker needs besides the state.
#[derive(Debug, Clone)]
pub struct JobOptions {
    /// How often escalation is scheduled from this replica (zero: never).
    pub sweep_every: Duration,
    /// How long succeeded jobs are kept.
    pub retention: Duration,
    /// Sends email notifications; `None` when email is not configured.
    pub mailer: Option<Arc<dyn Mailer>>,
    /// The web app's public address, for links in emails.
    pub public_url: Option<String>,
    /// How often this replica queues the next slot of the applications' scheduled jobs (zero:
    /// never; another replica may).
    pub app_jobs_every: Duration,
}

impl Default for JobOptions {
    fn default() -> Self {
        Self {
            sweep_every: Duration::from_secs(60),
            retention: Duration::from_secs(30 * 86_400),
            mailer: None,
            public_url: None,
            app_jobs_every: Duration::from_secs(30),
        }
    }
}

/// The worker for this server: its handlers and schedules. A zero `sweep_every` schedules no
/// escalation from this replica (the job still runs when another replica schedules it).
#[must_use]
pub fn worker(state: &AppState, options: &JobOptions) -> Worker {
    let queue = state.jobs().clone();
    let mut worker = Worker::new(queue.clone(), worker_id())
        .handle(
            ESCALATE_OVERDUE,
            Arc::new(EscalateOverdue(state.workflows().clone())),
        )
        .handle(
            PRUNE,
            Arc::new(Prune {
                queue,
                older_than: options.retention,
            }),
        )
        .handle(
            APPROVAL_REQUEST_JOB,
            Arc::new(ApprovalMail {
                state: state.clone(),
                mailer: options.mailer.clone(),
                public_url: options.public_url.clone(),
            }),
        )
        .handle(
            rustapex_webhooks::EVENT_JOB,
            Arc::new(WebhookEvent(state.webhooks().clone())),
        )
        .handle(
            rustapex_webhooks::DELIVER_JOB,
            Arc::new(WebhookDeliver {
                store: state.webhooks().clone(),
                client: state.outbound().clone(),
            }),
        )
        .handle(
            rustapex_plugins::INVOKE_JOB,
            Arc::new(crate::plugins::PluginInvoke {
                store: state.plugins().clone(),
                client: state.plugin_client().clone(),
            }),
        )
        .schedule(Schedule::every(PRUNE, Duration::from_secs(86_400)));
    for (kind, handler) in crate::routes::app_jobs::handlers(state) {
        worker = worker.handle(kind, handler);
    }
    if !options.sweep_every.is_zero() {
        worker = worker.schedule(Schedule::every(ESCALATE_OVERDUE, options.sweep_every));
    }
    if !options.app_jobs_every.is_zero() {
        worker = worker.schedule(Schedule::every(
            crate::routes::app_jobs::APP_JOB_SCHEDULE,
            options.app_jobs_every,
        ));
    }
    worker
}
