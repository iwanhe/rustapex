//! The platform's background jobs (E11-004, ADR-0026): which kinds this server runs and what
//! it schedules.
//!
//! - `workflow.escalate_overdue` (E09-009): marks overdue workflow tasks and reassigns them as
//!   their step's `sla` says. Scheduled every `RUSTAPEX_WORKFLOW_SWEEP_SECONDS`.
//! - `jobs.prune`: deletes succeeded jobs older than `RUSTAPEX_JOBS_RETENTION_DAYS`, daily.

use async_trait::async_trait;
use rustapex_jobs::{Job, JobHandler, JobQueue, Schedule, Worker};
use rustapex_workflow::WorkflowEngine;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;

use crate::AppState;

/// Escalates overdue workflow tasks.
pub const ESCALATE_OVERDUE: &str = "workflow.escalate_overdue";
/// Deletes old succeeded jobs.
pub const PRUNE: &str = "jobs.prune";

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

/// The worker for this server: its handlers and schedules. A zero `sweep_every` schedules no
/// escalation from this replica (the job still runs when another replica schedules it).
#[must_use]
pub fn worker(state: &AppState, sweep_every: Duration, retention: Duration) -> Worker {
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
                older_than: retention,
            }),
        )
        .schedule(Schedule::every(PRUNE, Duration::from_secs(86_400)));
    if !sweep_every.is_zero() {
        worker = worker.schedule(Schedule::every(ESCALATE_OVERDUE, sweep_every));
    }
    worker
}
