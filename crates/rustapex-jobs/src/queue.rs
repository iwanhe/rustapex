//! The PostgreSQL queue: enqueue, claim, complete, fail, reap, prune and read.

use serde_json::Value as Json;
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::time::Duration;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Job, JobError, JobEvent, JobStatus};

/// Largest accepted payload (serialized JSON). Payloads are references and parameters, not
/// documents; never put credentials in them: they are stored and shown to platform users.
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

/// The actor jobs write to `audit_logs` as.
pub const SYSTEM_ACTOR: &str = "system";

/// Longest error text kept per attempt.
const MAX_ERROR_CHARS: usize = 2_000;

const JOB_COLUMNS: &str = "id, kind, payload, status, attempts, max_attempts, run_at, dedupe_key, \
     locked_by, locked_until, last_error, created_at, started_at, finished_at, application_id";

/// A job to add.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: String,
    pub payload: Json,
    /// When it may run; `None` is now.
    pub run_at: Option<OffsetDateTime>,
    /// One job per key: a second enqueue with the same key adds nothing.
    pub dedupe_key: Option<String>,
    pub max_attempts: i32,
    /// The application the job belongs to (ADR-0049); it goes with the application.
    pub application_id: Option<Uuid>,
}

impl NewJob {
    /// A job of `kind` with `payload`, due now, five attempts.
    #[must_use]
    pub fn new(kind: impl Into<String>, payload: Json) -> Self {
        Self {
            kind: kind.into(),
            payload,
            run_at: None,
            dedupe_key: None,
            max_attempts: 5,
            application_id: None,
        }
    }

    /// Marks the job as the application's.
    #[must_use]
    pub fn application(mut self, id: Uuid) -> Self {
        self.application_id = Some(id);
        self
    }

    #[must_use]
    pub fn at(mut self, run_at: OffsetDateTime) -> Self {
        self.run_at = Some(run_at);
        self
    }

    #[must_use]
    pub fn dedupe(mut self, key: impl Into<String>) -> Self {
        self.dedupe_key = Some(key.into());
        self
    }

    #[must_use]
    pub fn attempts(mut self, max: i32) -> Self {
        self.max_attempts = max;
        self
    }
}

/// Who queued a dead job again, for the audit trail.
#[derive(Debug, Clone, Copy, Default)]
pub struct RequeuedBy<'a> {
    pub actor: &'a str,
    pub ip_address: Option<&'a str>,
    pub correlation_id: Option<&'a str>,
}

/// Delay before retry `n` (the attempt that failed): `base · 2^(n-1)`, at most `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(10),
            max: Duration::from_secs(3_600),
        }
    }
}

impl Backoff {
    /// The delay after failed attempt `attempt` (1-based).
    #[must_use]
    pub fn after(&self, attempt: i32) -> Duration {
        let exp = u32::try_from(attempt.saturating_sub(1).clamp(0, 30)).unwrap_or(30);
        self.base
            .checked_mul(2u32.saturating_pow(exp))
            .map_or(self.max, |d| d.min(self.max))
    }
}

/// The queue over the platform database.
#[derive(Debug, Clone)]
pub struct JobQueue {
    pool: PgPool,
    backoff: Backoff,
}

fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= 100
        && kind.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn seconds(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn clip(error: &str) -> String {
    error.chars().take(MAX_ERROR_CHARS).collect()
}

impl JobQueue {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            backoff: Backoff::default(),
        }
    }

    /// The same queue retrying with `backoff`.
    #[must_use]
    pub fn with_backoff(mut self, backoff: Backoff) -> Self {
        self.backoff = backoff;
        self
    }

    #[must_use]
    pub fn backoff(&self) -> Backoff {
        self.backoff
    }

    /// Adds a job. Returns `None` when its `dedupe_key` already names a job (nothing added).
    /// Refused (`Invalid`): a kind that is not 1–100 of `a-z 0-9 . _ -`, a payload over
    /// [`MAX_PAYLOAD_BYTES`], `max_attempts` outside 1–100, an empty or over-long key.
    pub async fn enqueue(&self, job: NewJob) -> Result<Option<Job>, JobError> {
        let mut tx = self.pool.begin().await?;
        let added = enqueue_in(&mut tx, job).await?;
        tx.commit().await?;
        Ok(added)
    }

    /// Claims the next due job of one of `kinds` for `worker` under a lease of `lease`, or
    /// `None` when nothing is due. Jobs of other kinds are left for workers that run them.
    pub async fn claim(
        &self,
        worker: &str,
        kinds: &[String],
        lease: Duration,
    ) -> Result<Option<Job>, JobError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update jobs
                set status = 'running', attempts = attempts + 1, locked_by = $1,
                    locked_until = now() + make_interval(secs => $2), started_at = now()
              where id = (
                 select id from jobs
                  where status = 'queued' and run_at <= now() and kind = any($3)
                  order by run_at, id
                  limit 1
                    for update skip locked)
              returning {JOB_COLUMNS}"
        )))
        .bind(worker)
        .bind(seconds(lease))
        .bind(kinds)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(None);
        };
        let job = job_from_row(&row)?;
        event(&mut tx, job.id, job.attempts, "started", Some(worker), None).await?;
        tx.commit().await?;
        Ok(Some(job))
    }

    /// Marks the claimed `job` succeeded. `LeaseLost` when `worker` no longer holds this
    /// attempt (the result is discarded).
    pub async fn complete(&self, job: &Job, worker: &str) -> Result<Job, JobError> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update jobs
                set status = 'succeeded', finished_at = now(), locked_by = null,
                    locked_until = null, last_error = null
              where id = $1 and status = 'running' and locked_by = $2 and attempts = $3
              returning {JOB_COLUMNS}"
        )))
        .bind(job.id)
        .bind(worker)
        .bind(job.attempts)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(JobError::LeaseLost(job.id))?;
        let done = job_from_row(&row)?;
        event(
            &mut tx,
            job.id,
            job.attempts,
            "succeeded",
            Some(worker),
            None,
        )
        .await?;
        tx.commit().await?;
        Ok(done)
    }

    /// Gives the claimed `job` back to the queue, due at `until` (at the latest a day from now),
    /// without counting the attempt: the handler asked to run later (ADR-0050). Recorded as
    /// `deferred` with `reason` in the trail. `LeaseLost` as for `complete`.
    pub async fn defer(
        &self,
        job: &Job,
        worker: &str,
        until: OffsetDateTime,
        reason: &str,
    ) -> Result<Job, JobError> {
        let reason = clip(reason);
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update jobs
                set status = 'queued', attempts = attempts - 1,
                    run_at = least(greatest($4, now()), now() + interval '1 day'),
                    locked_by = null, locked_until = null
              where id = $1 and status = 'running' and locked_by = $2 and attempts = $3
              returning {JOB_COLUMNS}"
        )))
        .bind(job.id)
        .bind(worker)
        .bind(job.attempts)
        .bind(until)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(JobError::LeaseLost(job.id))?;
        let later = job_from_row(&row)?;
        event(
            &mut tx,
            job.id,
            job.attempts,
            "deferred",
            Some(worker),
            Some(&reason),
        )
        .await?;
        tx.commit().await?;
        Ok(later)
    }

    /// Records that the claimed `job` failed with `error`: queued again after the backoff, or
    /// `dead` (and audited) when it has used `max_attempts`. `LeaseLost` as for `complete`.
    pub async fn fail(&self, job: &Job, worker: &str, error: &str) -> Result<Job, JobError> {
        let error = clip(error);
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update jobs
                set status = case when attempts >= max_attempts then 'dead' else 'queued' end,
                    run_at = case when attempts >= max_attempts then run_at
                                  else now() + make_interval(secs => $4) end,
                    finished_at = case when attempts >= max_attempts then now() end,
                    locked_by = null, locked_until = null, last_error = $5
              where id = $1 and status = 'running' and locked_by = $2 and attempts = $3
              returning {JOB_COLUMNS}"
        )))
        .bind(job.id)
        .bind(worker)
        .bind(job.attempts)
        .bind(seconds(self.backoff.after(job.attempts)))
        .bind(&error)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(JobError::LeaseLost(job.id))?;
        let after = job_from_row(&row)?;
        settle(&mut tx, &after, Some(worker), &error, "retry").await?;
        tx.commit().await?;
        Ok(after)
    }

    /// Gives back jobs whose lease ended without a result (the worker stopped): each counts
    /// as a failed attempt, so it is retried after the backoff or ends `dead`. Returns how
    /// many it handled; safe on every replica at once.
    pub async fn reap_expired(&self) -> Result<usize, JobError> {
        let mut handled = 0;
        loop {
            let mut tx = self.pool.begin().await?;
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "update jobs
                    set status = case when attempts >= max_attempts then 'dead' else 'queued' end,
                        run_at = case when attempts >= max_attempts then run_at
                                      else now() + make_interval(secs => least(
                                           $2, $1 * power(2, greatest(attempts - 1, 0))))
                                 end,
                        finished_at = case when attempts >= max_attempts then now() end,
                        locked_by = null, locked_until = null,
                        last_error = 'the worker stopped before finishing (lease expired)'
                  where id = (
                     select id from jobs
                      where status = 'running' and locked_until < now()
                      order by locked_until
                      limit 1
                        for update skip locked)
                  returning {JOB_COLUMNS}"
            )))
            .bind(seconds(self.backoff.base))
            .bind(seconds(self.backoff.max))
            .fetch_optional(&mut *tx)
            .await?;
            let Some(row) = row else {
                tx.rollback().await?;
                return Ok(handled);
            };
            let job = job_from_row(&row)?;
            let error = job.last_error.clone().unwrap_or_default();
            settle(&mut tx, &job, None, &error, "expired").await?;
            tx.commit().await?;
            handled += 1;
        }
    }

    /// Deletes succeeded jobs that finished more than `older_than` ago, with their trail.
    /// Dead jobs are kept. Returns how many it deleted.
    pub async fn prune(&self, older_than: Duration) -> Result<u64, JobError> {
        Ok(sqlx::query(
            "delete from jobs
              where status = 'succeeded' and finished_at < now() - make_interval(secs => $1)",
        )
        .bind(seconds(older_than))
        .execute(&self.pool)
        .await?
        .rows_affected())
    }

    /// Queues a `dead` job again (ADR-0049): due now, its attempts counted afresh, with
    /// `max_attempts` if given (1–100) or its old budget. Recorded as `requeued` in the trail
    /// and as `job_requeued` in `audit_logs` under `by`. `NotFound` for an unknown job,
    /// `Conflict` for one that is not dead (only a dead job is ever queued again).
    pub async fn requeue(
        &self,
        id: Uuid,
        max_attempts: Option<i32>,
        by: &RequeuedBy<'_>,
    ) -> Result<Job, JobError> {
        if max_attempts.is_some_and(|n| !(1..=100).contains(&n)) {
            return Err(JobError::Invalid(
                "max_attempts must be between 1 and 100".to_owned(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {JOB_COLUMNS} from jobs where id = $1 for update"
        )))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| JobError::NotFound(format!("unknown job `{id}`")))?;
        let before = job_from_row(&row)?;
        if before.status != JobStatus::Dead {
            return Err(JobError::Conflict(format!(
                "job `{id}` is {}; only a dead job can be queued again",
                before.status.as_str()
            )));
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "update jobs
                set status = 'queued', attempts = 0, max_attempts = coalesce($2, max_attempts),
                    run_at = now(), finished_at = null, locked_by = null, locked_until = null
              where id = $1
              returning {JOB_COLUMNS}"
        )))
        .bind(id)
        .bind(max_attempts)
        .fetch_one(&mut *tx)
        .await?;
        let after = job_from_row(&row)?;
        event(&mut tx, id, before.attempts, "requeued", None, None).await?;
        sqlx::query(
            "insert into audit_logs
                (id, workspace_id, application_id, actor, action, object_type, object_id,
                 old_data, new_data, ip_address, correlation_id)
             values ($1, (select workspace_id from applications where id = $2), $2, $3,
                     'job_requeued', 'job', $4, $5, $6, $7::inet, $8)",
        )
        .bind(rustapex_core::new_id())
        .bind(before.application_id)
        .bind(by.actor)
        .bind(id.to_string())
        .bind(serde_json::json!({
            "kind": before.kind,
            "status": before.status.as_str(),
            "attempts": before.attempts,
            "error": before.last_error,
        }))
        .bind(serde_json::json!({
            "status": after.status.as_str(),
            "max_attempts": after.max_attempts,
        }))
        .bind(by.ip_address)
        .bind(by.correlation_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(after)
    }

    /// One job, or `NotFound`.
    pub async fn get(&self, id: Uuid) -> Result<Job, JobError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {JOB_COLUMNS} from jobs where id = $1"
        )))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| JobError::NotFound(format!("unknown job `{id}`")))?;
        job_from_row(&row)
    }

    /// The newest jobs, optionally of one status, kind and application, at most `limit`
    /// (1–500).
    pub async fn list(
        &self,
        status: Option<JobStatus>,
        kind: Option<&str>,
        application: Option<Uuid>,
        limit: i64,
    ) -> Result<Vec<Job>, JobError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "select {JOB_COLUMNS} from jobs
              where ($1::text is null or status = $1) and ($2::text is null or kind = $2)
                and ($3::uuid is null or application_id = $3)
              order by created_at desc, id desc
              limit $4"
        )))
        .bind(status.map(JobStatus::as_str))
        .bind(kind)
        .bind(application)
        .bind(limit.clamp(1, 500))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(job_from_row).collect()
    }

    /// A job's trail, oldest first.
    pub async fn events(&self, id: Uuid) -> Result<Vec<JobEvent>, JobError> {
        let rows = sqlx::query(
            "select id, job_id, attempt, event, worker, error, created_at
               from job_events where job_id = $1 order by id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(JobEvent {
                    id: r.try_get("id")?,
                    job_id: r.try_get("job_id")?,
                    attempt: r.try_get("attempt")?,
                    event: r.try_get("event")?,
                    worker: r.try_get("worker")?,
                    error: r.try_get("error")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }
}

/// Adds a job inside the caller's transaction, so it exists exactly when the caller's change
/// commits (an outbox): a workflow task and its notification, say. Same rules as
/// [`JobQueue::enqueue`].
pub async fn enqueue_in(
    tx: &mut Transaction<'_, Postgres>,
    job: NewJob,
) -> Result<Option<Job>, JobError> {
    if !valid_kind(&job.kind) {
        return Err(JobError::Invalid(format!(
            "job kind `{}` must be 1-100 of a-z, 0-9, `.`, `_`, `-`",
            job.kind
        )));
    }
    if serde_json::to_vec(&job.payload).map_or(usize::MAX, |v| v.len()) > MAX_PAYLOAD_BYTES {
        return Err(JobError::Invalid(format!(
            "a job payload is at most {MAX_PAYLOAD_BYTES} bytes"
        )));
    }
    if !(1..=100).contains(&job.max_attempts) {
        return Err(JobError::Invalid(
            "max_attempts must be between 1 and 100".to_owned(),
        ));
    }
    if job
        .dedupe_key
        .as_deref()
        .is_some_and(|k| k.is_empty() || k.len() > 200)
    {
        return Err(JobError::Invalid(
            "a dedupe key is 1-200 characters".to_owned(),
        ));
    }
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "insert into jobs (id, kind, payload, max_attempts, run_at, dedupe_key, application_id)
         values ($1, $2, $3, $4, coalesce($5, now()), $6, $7)
         on conflict (dedupe_key) where dedupe_key is not null do nothing
         returning {JOB_COLUMNS}"
    )))
    .bind(rustapex_core::new_id())
    .bind(&job.kind)
    .bind(&job.payload)
    .bind(job.max_attempts)
    .bind(job.run_at)
    .bind(&job.dedupe_key)
    .bind(job.application_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let job = job_from_row(&row)?;
    event(tx, job.id, 0, "enqueued", None, None).await?;
    Ok(Some(job))
}

/// The trail entry (and, for a dead job, the audit entry) after a failed attempt.
async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    job: &Job,
    worker: Option<&str>,
    error: &str,
    retry_event: &str,
) -> Result<(), JobError> {
    if job.status == JobStatus::Dead {
        event(tx, job.id, job.attempts, "dead", worker, Some(error)).await?;
        sqlx::query(
            "insert into audit_logs
                (id, application_id, actor, action, object_type, object_id, new_data)
             values ($1, $2, $3, 'job_dead', 'job', $4, $5)",
        )
        .bind(rustapex_core::new_id())
        .bind(job.application_id)
        .bind(SYSTEM_ACTOR)
        .bind(job.id.to_string())
        .bind(serde_json::json!({
            "kind": job.kind,
            "attempts": job.attempts,
            "error": error,
        }))
        .execute(&mut **tx)
        .await?;
    } else {
        event(tx, job.id, job.attempts, retry_event, worker, Some(error)).await?;
    }
    Ok(())
}

async fn event(
    tx: &mut Transaction<'_, Postgres>,
    job_id: Uuid,
    attempt: i32,
    event: &str,
    worker: Option<&str>,
    error: Option<&str>,
) -> Result<(), JobError> {
    sqlx::query(
        "insert into job_events (job_id, attempt, event, worker, error)
         values ($1, $2, $3, $4, $5)",
    )
    .bind(job_id)
    .bind(attempt)
    .bind(event)
    .bind(worker)
    .bind(error)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn job_from_row(r: &PgRow) -> Result<Job, JobError> {
    let status: String = r.try_get("status")?;
    Ok(Job {
        id: r.try_get("id")?,
        kind: r.try_get("kind")?,
        payload: r.try_get("payload")?,
        status: JobStatus::parse(&status)
            .ok_or_else(|| JobError::Invalid(format!("unknown job status `{status}`")))?,
        attempts: r.try_get("attempts")?,
        max_attempts: r.try_get("max_attempts")?,
        run_at: r.try_get("run_at")?,
        dedupe_key: r.try_get("dedupe_key")?,
        locked_by: r.try_get("locked_by")?,
        locked_until: r.try_get("locked_until")?,
        last_error: r.try_get("last_error")?,
        created_at: r.try_get("created_at")?,
        started_at: r.try_get("started_at")?,
        finished_at: r.try_get("finished_at")?,
        application_id: r.try_get("application_id")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let b = Backoff {
            base: Duration::from_secs(10),
            max: Duration::from_secs(60),
        };
        let delays: Vec<u64> = (1..=5).map(|n| b.after(n).as_secs()).collect();
        assert_eq!(delays, [10, 20, 40, 60, 60]);
        assert_eq!(b.after(0).as_secs(), 10);
        assert_eq!(b.after(i32::MAX).as_secs(), 60);
        let zero = Backoff {
            base: Duration::ZERO,
            max: Duration::ZERO,
        };
        assert_eq!(zero.after(3), Duration::ZERO);
    }

    #[test]
    fn kinds_are_plain_identifiers() {
        for ok in ["workflow.escalate_overdue", "jobs.prune", "mail-send", "a1"] {
            assert!(valid_kind(ok), "{ok}");
        }
        for bad in ["", "Workflow", "has space", "semi;colon", &"x".repeat(101)] {
            assert!(!valid_kind(bad), "{bad}");
        }
    }
}
