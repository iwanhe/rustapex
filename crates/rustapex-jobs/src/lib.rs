//! RustAPEX background jobs (E11-004, ADR-0026).
//!
//! A PostgreSQL queue for work that runs outside a request: workflow escalation, notifications,
//! housekeeping.
//!
//! - [`JobQueue::enqueue`] adds a job; a `dedupe_key` makes the enqueue idempotent (one job per
//!   key), which is how a schedule slot is enqueued once by every replica together.
//! - [`JobQueue::claim`] takes one due job with `for update skip locked` and holds it under a
//!   lease. Several replicas claim side by side and never get the same job.
//! - [`JobQueue::complete`] and [`JobQueue::fail`] are fenced by the claim's attempt number: a
//!   worker whose lease expired and was taken over cannot finish the job any more.
//! - A failed job is retried with exponential backoff until `max_attempts`, then it is `dead`
//!   (also written to `audit_logs`). [`JobQueue::reap_expired`] gives back jobs whose worker
//!   vanished.
//! - A handler may defer its job ([`Outcome::Deferred`]): it is queued again for a later time
//!   and the attempt does not count (ADR-0050).
//! - Every transition is in the `job_events` trail. [`JobQueue::requeue`] gives a dead job
//!   back to the queue, audited (ADR-0049).
//! - [`Worker`] runs registered [`JobHandler`]s; [`Schedule`] enqueues recurring jobs.
//!
//! Delivery is exactly once while workers stay up. A crashed worker's job runs again after its
//! lease ends, so handlers must be idempotent.

mod queue;
mod schedule;
mod worker;

use serde::Serialize;
use serde_json::Value as Json;
use time::OffsetDateTime;
use uuid::Uuid;

pub use queue::{
    Backoff, JobQueue, MAX_PAYLOAD_BYTES, NewJob, RequeuedBy, SYSTEM_ACTOR, enqueue_in,
};
pub use schedule::Schedule;
pub use worker::{JobHandler, Outcome, Ran, Worker};

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Waiting for `run_at`, or for a retry.
    Queued,
    /// Claimed by a worker under a lease.
    Running,
    Succeeded,
    /// Failed `max_attempts` times; kept for the audit, never retried by itself.
    Dead,
}

impl JobStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Dead => "dead",
        }
    }

    /// Parses a stored or requested status.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "succeeded" => Some(Self::Succeeded),
            "dead" => Some(Self::Dead),
            _ => None,
        }
    }
}

/// One job.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Job {
    pub id: Uuid,
    pub kind: String,
    pub payload: Json,
    pub status: JobStatus,
    /// Claims so far; the claim being run is `attempts`.
    pub attempts: i32,
    pub max_attempts: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub run_at: OffsetDateTime,
    pub dedupe_key: Option<String>,
    pub locked_by: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub locked_until: Option<OffsetDateTime>,
    pub last_error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// The application the job belongs to, if any (ADR-0049).
    pub application_id: Option<Uuid>,
}

/// One entry of a job's trail.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobEvent {
    pub id: i64,
    pub job_id: Uuid,
    pub attempt: i32,
    /// `enqueued`, `started`, `succeeded`, `retry`, `expired`, `dead`, `requeued` or
    /// `deferred` (the handler asked for a later run; the attempt did not count).
    pub event: String,
    pub worker: Option<String>,
    pub error: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// The job request is not acceptable (kind, payload size, attempts).
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    /// The job is not in a state that allows the request (queueing a live job again).
    #[error("{0}")]
    Conflict(String),
    /// The worker no longer holds the job: its lease expired and another claim took over, or
    /// the job already finished. The result is discarded.
    #[error("job {0} is no longer held by this worker")]
    LeaseLost(Uuid),
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}
