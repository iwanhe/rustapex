//! Workers: claim jobs of the kinds they have handlers for and run them.

use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use tokio::task::JoinHandle;

use crate::{Job, JobError, JobQueue, JobStatus, Schedule};

/// Runs one kind of job. Errors are stored in the job trail and shown to platform users, so
/// they must not carry secrets. Handlers must be idempotent: a job whose worker stopped runs
/// again after its lease.
#[async_trait]
pub trait JobHandler: Send + Sync {
    async fn run(&self, job: &Job) -> Result<(), String>;

    /// Runs the job, or asks for it to run again later ([`Outcome::Deferred`]) without
    /// counting the attempt, as a rate-limited delivery does. The worker calls this; the
    /// default runs [`Self::run`].
    async fn attempt(&self, job: &Job) -> Result<Outcome, String> {
        self.run(job).await.map(|()| Outcome::Done)
    }
}

/// What a handler's [`JobHandler::attempt`] ended with, when it did not fail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The job is done.
    Done,
    /// Not yet: run it again at `until`; the attempt does not count (ADR-0050).
    Deferred {
        until: OffsetDateTime,
        /// Why, for the job trail (no secrets).
        reason: String,
    },
}

/// What one [`Worker::run_once`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Ran {
    /// Nothing was due.
    Idle,
    Succeeded(Job),
    /// Failed; queued again or dead (see the job's status).
    Failed(Job),
    /// The handler asked for a later run; the job is queued again for then.
    Deferred(Job),
    /// The lease was lost before the result could be recorded; another claim owns the job.
    LeaseLost(Job),
}

/// A worker: an id, the handlers it runs, a lease per job and the schedules it ticks.
#[derive(Clone)]
pub struct Worker {
    queue: JobQueue,
    id: String,
    handlers: BTreeMap<String, Arc<dyn JobHandler>>,
    schedules: Vec<Schedule>,
    lease: Duration,
    poll: Duration,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker")
            .field("id", &self.id)
            .field("kinds", &self.handlers.keys().collect::<Vec<_>>())
            .field("schedules", &self.schedules)
            .field("lease", &self.lease)
            .finish_non_exhaustive()
    }
}

impl Worker {
    /// A worker named `id` (unique per process, e.g. host and pid) with a 5-minute lease.
    #[must_use]
    pub fn new(queue: JobQueue, id: impl Into<String>) -> Self {
        Self {
            queue,
            id: id.into(),
            handlers: BTreeMap::new(),
            schedules: Vec::new(),
            lease: Duration::from_secs(300),
            poll: Duration::from_secs(1),
        }
    }

    /// Runs jobs of `kind` with `handler`.
    #[must_use]
    pub fn handle(mut self, kind: impl Into<String>, handler: Arc<dyn JobHandler>) -> Self {
        self.handlers.insert(kind.into(), handler);
        self
    }

    /// Also enqueues `schedule`'s slots.
    #[must_use]
    pub fn schedule(mut self, schedule: Schedule) -> Self {
        self.schedules.push(schedule);
        self
    }

    /// How long a job may run: the lease, and the timeout of the handler.
    #[must_use]
    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease = lease.max(Duration::from_secs(1));
        self
    }

    /// How long an idle worker waits before looking again.
    #[must_use]
    pub fn poll(mut self, poll: Duration) -> Self {
        self.poll = poll;
        self
    }

    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    #[must_use]
    pub fn kinds(&self) -> Vec<String> {
        self.handlers.keys().cloned().collect()
    }

    /// Enqueues the current slot of every schedule (idempotent across replicas).
    pub async fn tick_schedules(&self, now: OffsetDateTime) -> Result<usize, JobError> {
        let mut added = 0;
        for s in &self.schedules {
            if s.tick(&self.queue, now).await?.is_some() {
                added += 1;
            }
        }
        Ok(added)
    }

    /// Gives back expired leases, then claims and runs at most one due job. The handler runs
    /// for at most the lease; running out counts as a failure.
    pub async fn run_once(&self) -> Result<Ran, JobError> {
        self.queue.reap_expired().await?;
        let kinds = self.kinds();
        let Some(job) = self.queue.claim(&self.id, &kinds, self.lease).await? else {
            return Ok(Ran::Idle);
        };
        let Some(handler) = self.handlers.get(&job.kind).cloned() else {
            // Not reachable: claim only takes registered kinds.
            let failed = self
                .queue
                .fail(&job, &self.id, "no handler for this job kind")
                .await?;
            return Ok(Ran::Failed(failed));
        };
        let outcome = match tokio::time::timeout(self.lease, handler.attempt(&job)).await {
            Ok(Ok(Outcome::Done)) => self.queue.complete(&job, &self.id).await,
            Ok(Ok(Outcome::Deferred { until, reason })) => {
                return match self.queue.defer(&job, &self.id, until, &reason).await {
                    Ok(later) => Ok(Ran::Deferred(later)),
                    Err(JobError::LeaseLost(_)) => {
                        tracing::warn!(job = %job.id, kind = %job.kind, "job lease lost; deferral discarded");
                        Ok(Ran::LeaseLost(job))
                    }
                    Err(e) => Err(e),
                };
            }
            Ok(Err(e)) => self.queue.fail(&job, &self.id, &e).await,
            Err(_) => {
                self.queue
                    .fail(
                        &job,
                        &self.id,
                        &format!("timed out after {}s", self.lease.as_secs()),
                    )
                    .await
            }
        };
        match outcome {
            Ok(done) if done.status == JobStatus::Succeeded => Ok(Ran::Succeeded(done)),
            Ok(done) => {
                tracing::warn!(
                    job = %done.id, kind = %done.kind, status = done.status.as_str(),
                    error = done.last_error.as_deref().unwrap_or_default(),
                    "job failed"
                );
                Ok(Ran::Failed(done))
            }
            Err(JobError::LeaseLost(_)) => {
                tracing::warn!(job = %job.id, kind = %job.kind, "job lease lost; result discarded");
                Ok(Ran::LeaseLost(job))
            }
            Err(e) => Err(e),
        }
    }

    /// Runs `concurrency` loops of [`Self::run_once`] and one schedule ticker until the
    /// process ends. Errors are logged and retried after the poll interval.
    #[must_use]
    pub fn spawn(self, concurrency: usize) -> Vec<JoinHandle<()>> {
        let mut handles = Vec::new();
        if !self.schedules.is_empty() {
            let me = self.clone();
            let every = me
                .schedules
                .iter()
                .map(|s| s.every)
                .min()
                .unwrap_or(Duration::from_secs(60))
                .div_f32(2.0)
                .clamp(Duration::from_secs(1), Duration::from_secs(30));
            handles.push(tokio::spawn(async move {
                let mut ticker = tokio::time::interval(every);
                ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    ticker.tick().await;
                    if let Err(e) = me.tick_schedules(OffsetDateTime::now_utc()).await {
                        tracing::warn!(error = %e, "job schedule tick failed");
                    }
                }
            }));
        }
        for n in 0..concurrency.max(1) {
            let me = Self {
                id: format!("{}#{n}", self.id),
                ..self.clone()
            };
            handles.push(tokio::spawn(async move {
                loop {
                    match me.run_once().await {
                        Ok(Ran::Idle) => tokio::time::sleep(me.poll).await,
                        Ok(_) => {}
                        Err(e) => {
                            tracing::warn!(error = %e, "job worker error");
                            tokio::time::sleep(me.poll).await;
                        }
                    }
                }
            }));
        }
        handles
    }
}
