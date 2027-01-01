//! Queue and worker behaviour against PostgreSQL (E11-004).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use async_trait::async_trait;
use rustapex_jobs::{
    Backoff, Job, JobError, JobHandler, JobQueue, JobStatus, NewJob, Outcome, Ran, RequeuedBy,
    Schedule, Worker,
};
use serde_json::json;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;
use uuid::Uuid;

fn immediate(pool: PgPool) -> JobQueue {
    JobQueue::new(pool).with_backoff(Backoff {
        base: Duration::ZERO,
        max: Duration::ZERO,
    })
}

fn kinds(k: &[&str]) -> Vec<String> {
    k.iter().map(|s| (*s).to_owned()).collect()
}

async fn trail(q: &JobQueue, id: Uuid) -> Vec<String> {
    q.events(id)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.event)
        .collect()
}

/// Counts runs per job id; fails a job while its count is below `fail_first`.
#[derive(Default)]
struct Counter {
    runs: Mutex<HashMap<Uuid, u32>>,
    fail_first: u32,
    sleep: Option<Duration>,
}

#[async_trait]
impl JobHandler for Counter {
    async fn run(&self, job: &Job) -> Result<(), String> {
        if let Some(d) = self.sleep {
            tokio::time::sleep(d).await;
        }
        let n = {
            let mut runs = self.runs.lock().unwrap();
            let n = runs.entry(job.id).or_default();
            *n += 1;
            *n
        };
        if n <= self.fail_first {
            Err(format!("boom {n}"))
        } else {
            Ok(())
        }
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_job_is_claimed_run_and_recorded(pool: PgPool) {
    let q = immediate(pool);
    let job = q
        .enqueue(NewJob::new("mail.send", json!({ "to": "rina" })))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.status, JobStatus::Queued);
    assert_eq!(job.attempts, 0);

    // A worker without a handler for the kind leaves it alone.
    assert!(
        q.claim("w0", &kinds(&["other"]), Duration::from_secs(60))
            .await
            .unwrap()
            .is_none()
    );

    let claimed = q
        .claim("w1", &kinds(&["mail.send"]), Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, job.id);
    assert_eq!(claimed.status, JobStatus::Running);
    assert_eq!(claimed.attempts, 1);
    assert_eq!(claimed.locked_by.as_deref(), Some("w1"));
    // Nothing else is due.
    assert!(
        q.claim("w2", &kinds(&["mail.send"]), Duration::from_secs(60))
            .await
            .unwrap()
            .is_none()
    );
    // Another worker cannot finish it.
    assert!(matches!(
        q.complete(&claimed, "w2").await,
        Err(JobError::LeaseLost(_))
    ));
    let done = q.complete(&claimed, "w1").await.unwrap();
    assert_eq!(done.status, JobStatus::Succeeded);
    assert!(done.finished_at.is_some());
    assert!(done.locked_by.is_none());
    // Finishing twice is refused: the job is no longer held.
    assert!(matches!(
        q.complete(&claimed, "w1").await,
        Err(JobError::LeaseLost(_))
    ));
    assert_eq!(
        trail(&q, job.id).await,
        ["enqueued", "started", "succeeded"]
    );
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn every_job_runs_exactly_once_across_concurrent_workers(pool: PgPool) {
    let q = immediate(pool.clone());
    let mut ids = Vec::new();
    for n in 0..60 {
        let job = q
            .enqueue(NewJob::new("count", json!({ "n": n })))
            .await
            .unwrap()
            .unwrap();
        ids.push(job.id);
    }
    let counter = Arc::new(Counter {
        sleep: Some(Duration::from_millis(5)),
        ..Counter::default()
    });
    // Eight "replicas", each its own worker over its own pool handle, racing for the jobs.
    let mut tasks = Vec::new();
    for r in 0..8 {
        let worker = Worker::new(immediate(pool.clone()), format!("replica-{r}"))
            .handle("count", counter.clone());
        tasks.push(tokio::spawn(async move {
            let mut done = 0;
            loop {
                match worker.run_once().await.unwrap() {
                    Ran::Idle => return done,
                    Ran::Succeeded(_) => done += 1,
                    other => panic!("unexpected {other:?}"),
                }
            }
        }));
    }
    let mut total = 0;
    for t in tasks {
        total += t.await.unwrap();
    }
    assert_eq!(total, 60);
    let runs = counter.runs.lock().unwrap().clone();
    assert_eq!(runs.len(), 60, "every job ran");
    assert!(runs.values().all(|n| *n == 1), "no job ran twice: {runs:?}");
    for id in ids {
        assert_eq!(q.get(id).await.unwrap().status, JobStatus::Succeeded);
    }
    let started: i64 =
        sqlx::query_scalar("select count(*) from job_events where event = 'started'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(started, 60);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_failing_job_is_retried_with_backoff_then_succeeds(pool: PgPool) {
    let q = immediate(pool.clone());
    let job = q
        .enqueue(NewJob::new("flaky", json!({})).attempts(5))
        .await
        .unwrap()
        .unwrap();
    let counter = Arc::new(Counter {
        fail_first: 2,
        ..Counter::default()
    });
    let w = Worker::new(q.clone(), "w").handle("flaky", counter.clone());
    let first = w.run_once().await.unwrap();
    let Ran::Failed(after) = first else {
        panic!("{first:?}")
    };
    assert_eq!(after.status, JobStatus::Queued);
    assert_eq!(after.last_error.as_deref(), Some("boom 1"));
    assert!(matches!(w.run_once().await.unwrap(), Ran::Failed(_)));
    let Ran::Succeeded(done) = w.run_once().await.unwrap() else {
        panic!("third attempt should succeed")
    };
    assert_eq!(done.attempts, 3);
    assert!(done.last_error.is_none());
    assert_eq!(
        trail(&q, job.id).await,
        [
            "enqueued",
            "started",
            "retry",
            "started",
            "retry",
            "started",
            "succeeded"
        ]
    );

    // With a real backoff the retry waits: not claimable right away.
    let slow = JobQueue::new(pool).with_backoff(Backoff {
        base: Duration::from_secs(30),
        max: Duration::from_secs(60),
    });
    let job = slow
        .enqueue(NewJob::new("flaky", json!({})))
        .await
        .unwrap()
        .unwrap();
    let claimed = slow
        .claim("w", &kinds(&["flaky"]), Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    let failed = slow.fail(&claimed, "w", "nope").await.unwrap();
    let wait = failed.run_at - OffsetDateTime::now_utc();
    assert!(
        wait > time::Duration::seconds(25) && wait <= time::Duration::seconds(30),
        "{wait}"
    );
    assert!(
        slow.claim("w", &kinds(&["flaky"]), Duration::from_secs(60))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(job.id, failed.id);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_job_out_of_attempts_is_dead_and_audited(pool: PgPool) {
    let q = immediate(pool.clone());
    let job = q
        .enqueue(NewJob::new("broken", json!({})).attempts(2))
        .await
        .unwrap()
        .unwrap();
    let counter = Arc::new(Counter {
        fail_first: 99,
        ..Counter::default()
    });
    let w = Worker::new(q.clone(), "w").handle("broken", counter);
    assert!(matches!(w.run_once().await.unwrap(), Ran::Failed(j) if j.status == JobStatus::Queued));
    let Ran::Failed(dead) = w.run_once().await.unwrap() else {
        panic!("second failure")
    };
    assert_eq!(dead.status, JobStatus::Dead);
    assert_eq!(dead.attempts, 2);
    assert!(dead.finished_at.is_some());
    // Dead jobs are never claimed again.
    assert_eq!(w.run_once().await.unwrap(), Ran::Idle);
    assert_eq!(
        trail(&q, job.id).await,
        ["enqueued", "started", "retry", "started", "dead"]
    );
    let (actor, data): (String, serde_json::Value) = sqlx::query_as(
        "select actor, new_data from audit_logs where action = 'job_dead' and object_id = $1",
    )
    .bind(job.id.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(actor, "system");
    assert_eq!(data["kind"], "broken");
    assert_eq!(data["error"], "boom 2");
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn an_expired_lease_is_given_back_and_the_old_worker_cannot_finish(pool: PgPool) {
    let q = immediate(pool.clone());
    let job = q
        .enqueue(NewJob::new("slow", json!({})).attempts(3))
        .await
        .unwrap()
        .unwrap();
    let stale = q
        .claim("crashed", &kinds(&["slow"]), Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    // Nothing to reap while the lease holds.
    assert_eq!(q.reap_expired().await.unwrap(), 0);
    sqlx::query("update jobs set locked_until = now() - interval '1 second' where id = $1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(q.reap_expired().await.unwrap(), 1);
    let back = q.get(job.id).await.unwrap();
    assert_eq!(back.status, JobStatus::Queued);
    assert!(back.last_error.unwrap().contains("lease expired"));
    let fresh = q
        .claim("healthy", &kinds(&["slow"]), Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fresh.attempts, 2);
    // The crashed worker comes back: its result is refused, the new claim's stands.
    assert!(matches!(
        q.complete(&stale, "crashed").await,
        Err(JobError::LeaseLost(_))
    ));
    assert!(matches!(
        q.fail(&stale, "crashed", "late").await,
        Err(JobError::LeaseLost(_))
    ));
    q.complete(&fresh, "healthy").await.unwrap();
    assert_eq!(
        trail(&q, job.id).await,
        ["enqueued", "started", "expired", "started", "succeeded"]
    );

    // A lease that expires on the last attempt ends the job dead.
    let last = q
        .enqueue(NewJob::new("slow", json!({})).attempts(1))
        .await
        .unwrap()
        .unwrap();
    q.claim("crashed", &kinds(&["slow"]), Duration::from_secs(60))
        .await
        .unwrap();
    sqlx::query("update jobs set locked_until = now() - interval '1 second' where id = $1")
        .bind(last.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(q.reap_expired().await.unwrap(), 1);
    assert_eq!(q.get(last.id).await.unwrap().status, JobStatus::Dead);
}

/// Sleeps past any reasonable lease.
struct Hang;

#[async_trait]
impl JobHandler for Hang {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        tokio::time::sleep(Duration::from_secs(30)).await;
        Ok(())
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_handler_that_outlives_its_lease_fails(pool: PgPool) {
    let q = immediate(pool);
    let job = q
        .enqueue(NewJob::new("hang", json!({})).attempts(1))
        .await
        .unwrap()
        .unwrap();
    let w = Worker::new(q.clone(), "w")
        .handle("hang", Arc::new(Hang))
        .lease(Duration::from_secs(1));
    let Ran::Failed(dead) = w.run_once().await.unwrap() else {
        panic!("should time out")
    };
    assert_eq!(dead.id, job.id);
    assert_eq!(dead.status, JobStatus::Dead);
    assert_eq!(dead.last_error.as_deref(), Some("timed out after 1s"));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn schedules_and_dedupe_keys_enqueue_once(pool: PgPool) {
    let q = immediate(pool.clone());
    let first = q
        .enqueue(NewJob::new("mail.send", json!({})).dedupe("order-42"))
        .await
        .unwrap();
    assert!(first.is_some());
    assert!(
        q.enqueue(NewJob::new("mail.send", json!({ "other": true })).dedupe("order-42"))
            .await
            .unwrap()
            .is_none()
    );

    // Five replicas tick the same schedule in the same minute: one job.
    let every = Schedule::every("workflow.escalate_overdue", Duration::from_secs(60));
    let now = OffsetDateTime::from_unix_timestamp(1_767_000_030).unwrap();
    let (slot, start) = every.slot(now);
    assert_eq!(start.unix_timestamp(), 1_767_000_000);
    let ticks: Vec<_> = (0..5)
        .map(|_| {
            let (s, q) = (every.clone(), q.clone());
            tokio::spawn(async move { s.tick(&q, now).await.unwrap() })
        })
        .collect();
    let mut added = 0;
    for t in ticks {
        added += usize::from(t.await.unwrap().is_some());
    }
    assert_eq!(added, 1);
    // The next slot is another job; ticking again in the same slot adds nothing.
    assert!(
        every
            .tick(&q, now + time::Duration::seconds(10))
            .await
            .unwrap()
            .is_none()
    );
    let next = every
        .tick(&q, now + time::Duration::seconds(60))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        next.dedupe_key.unwrap(),
        format!("workflow.escalate_overdue@60s#{}", slot + 1)
    );
    assert_eq!(next.max_attempts, 1);

    // A worker's tick enqueues its schedules.
    let w = Worker::new(q.clone(), "w")
        .schedule(Schedule::every("jobs.prune", Duration::from_secs(86_400)));
    assert_eq!(w.tick_schedules(now).await.unwrap(), 1);
    assert_eq!(w.tick_schedules(now).await.unwrap(), 0);
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn bad_jobs_are_refused(pool: PgPool) {
    let q = immediate(pool.clone());
    let refused = |r: Result<Option<Job>, JobError>| matches!(r, Err(JobError::Invalid(_)));
    assert!(refused(q.enqueue(NewJob::new("", json!({}))).await));
    assert!(refused(q.enqueue(NewJob::new("Bad Kind", json!({}))).await));
    assert!(refused(
        q.enqueue(NewJob::new("x".repeat(101), json!({}))).await
    ));
    assert!(refused(
        q.enqueue(NewJob::new("big", json!({ "blob": "x".repeat(70_000) })))
            .await
    ));
    assert!(refused(
        q.enqueue(NewJob::new("a", json!({})).attempts(0)).await
    ));
    assert!(refused(
        q.enqueue(NewJob::new("a", json!({})).attempts(101)).await
    ));
    assert!(refused(
        q.enqueue(NewJob::new("a", json!({})).dedupe("")).await
    ));
    let none: i64 = sqlx::query_scalar("select count(*) from jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(none, 0);
    // A future job is not claimed early.
    q.enqueue(
        NewJob::new("later", json!({})).at(OffsetDateTime::now_utc() + time::Duration::hours(1)),
    )
    .await
    .unwrap();
    assert!(
        q.claim("w", &kinds(&["later"]), Duration::from_secs(60))
            .await
            .unwrap()
            .is_none()
    );
    // The trail cannot be rewritten.
    let err = sqlx::query("update job_events set event = 'succeeded'")
        .execute(&pool)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("never changed"), "{err}");
    assert!(matches!(
        q.get(Uuid::now_v7()).await,
        Err(JobError::NotFound(_))
    ));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn pruning_removes_old_succeeded_jobs_only(pool: PgPool) {
    let q = immediate(pool.clone());
    let w = Worker::new(q.clone(), "w")
        .handle("ok", Arc::new(Counter::default()))
        .handle(
            "bad",
            Arc::new(Counter {
                fail_first: 99,
                ..Counter::default()
            }),
        );
    let old = q
        .enqueue(NewJob::new("ok", json!({})))
        .await
        .unwrap()
        .unwrap();
    let dead = q
        .enqueue(NewJob::new("bad", json!({})).attempts(1))
        .await
        .unwrap()
        .unwrap();
    while w.run_once().await.unwrap() != Ran::Idle {}
    let recent = q
        .enqueue(NewJob::new("ok", json!({})))
        .await
        .unwrap()
        .unwrap();
    while w.run_once().await.unwrap() != Ran::Idle {}
    let queued = q
        .enqueue(
            NewJob::new("ok", json!({})).at(OffsetDateTime::now_utc() + time::Duration::days(1)),
        )
        .await
        .unwrap()
        .unwrap();
    sqlx::query("update jobs set finished_at = now() - interval '40 days' where id = any($1)")
        .bind(vec![old.id, dead.id])
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(q.prune(Duration::from_secs(30 * 86_400)).await.unwrap(), 1);
    assert!(matches!(q.get(old.id).await, Err(JobError::NotFound(_))));
    assert!(q.events(old.id).await.unwrap().is_empty());
    for kept in [dead.id, recent.id, queued.id] {
        q.get(kept).await.unwrap();
    }
    // Listing filters by status and kind, newest first.
    let deads = q.list(Some(JobStatus::Dead), None, None, 50).await.unwrap();
    assert_eq!(deads.iter().map(|j| j.id).collect::<Vec<_>>(), [dead.id]);
    let oks = q.list(None, Some("ok"), None, 50).await.unwrap();
    assert_eq!(
        oks.iter().map(|j| j.id).collect::<Vec<_>>(),
        [queued.id, recent.id]
    );
}

const ADMIN: RequeuedBy<'static> = RequeuedBy {
    actor: "admin",
    ip_address: Some("10.0.0.9"),
    correlation_id: Some("req-1"),
};

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_dead_job_is_queued_again_and_audited(pool: PgPool) {
    let q = immediate(pool.clone());
    let counter = Arc::new(Counter {
        fail_first: 2,
        ..Counter::default()
    });
    let w = Worker::new(q.clone(), "w").handle("flaky", counter.clone());
    let job = q
        .enqueue(NewJob::new("flaky", json!({})).attempts(2))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(job.application_id, None);
    while w.run_once().await.unwrap() != Ran::Idle {}
    assert_eq!(q.get(job.id).await.unwrap().status, JobStatus::Dead);

    // Only a dead job can be queued again, and the budget stays in range.
    let live = q
        .enqueue(NewJob::new("other", json!({})))
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        q.requeue(live.id, None, &ADMIN).await,
        Err(JobError::Conflict(_))
    ));
    assert!(matches!(
        q.requeue(Uuid::nil(), None, &ADMIN).await,
        Err(JobError::NotFound(_))
    ));
    assert!(matches!(
        q.requeue(job.id, Some(0), &ADMIN).await,
        Err(JobError::Invalid(_))
    ));

    let again = q.requeue(job.id, Some(3), &ADMIN).await.unwrap();
    assert_eq!(again.status, JobStatus::Queued);
    assert_eq!((again.attempts, again.max_attempts), (0, 3));
    // A second requeue of the same job is refused while it is queued.
    assert!(matches!(
        q.requeue(job.id, None, &ADMIN).await,
        Err(JobError::Conflict(_))
    ));
    assert!(matches!(w.run_once().await.unwrap(), Ran::Succeeded(_)));
    assert_eq!(
        trail(&q, job.id).await,
        [
            "enqueued",
            "started",
            "retry",
            "started",
            "dead",
            "requeued",
            "started",
            "succeeded"
        ]
    );
    let audit: (String, serde_json::Value) = sqlx::query_as(
        "select actor, old_data from audit_logs where action = 'job_requeued' and object_id = $1",
    )
    .bind(job.id.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit.0, "admin");
    assert_eq!(audit.1["attempts"], 2);
    assert_eq!(audit.1["error"], "boom 2");
}

/// Defers each job to `until` while its run count is below `defer_first`.
struct Deferring {
    runs: Mutex<u32>,
    defer_first: u32,
    until: OffsetDateTime,
}

#[async_trait]
impl JobHandler for Deferring {
    async fn run(&self, _job: &Job) -> Result<(), String> {
        Err("run is not called when attempt is overridden".to_owned())
    }

    async fn attempt(&self, _job: &Job) -> Result<Outcome, String> {
        let n = {
            let mut runs = self.runs.lock().unwrap();
            *runs += 1;
            *runs
        };
        if n <= self.defer_first {
            Ok(Outcome::Deferred {
                until: self.until,
                reason: format!("not yet {n}"),
            })
        } else {
            Ok(Outcome::Done)
        }
    }
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_deferred_job_waits_without_using_an_attempt(pool: PgPool) {
    let q = immediate(pool.clone());
    let job = q
        .enqueue(NewJob::new("limited", json!({})).attempts(1))
        .await
        .unwrap()
        .unwrap();
    let until = OffsetDateTime::now_utc() + time::Duration::minutes(5);
    let w = Worker::new(q.clone(), "w").handle(
        "limited",
        Arc::new(Deferring {
            runs: Mutex::new(0),
            defer_first: 3,
            until,
        }),
    );
    let Ran::Deferred(later) = w.run_once().await.unwrap() else {
        panic!("the first run defers")
    };
    assert_eq!(later.status, JobStatus::Queued);
    assert_eq!(later.attempts, 0, "a deferral is not an attempt");
    assert!((later.run_at - until).abs() < time::Duration::seconds(1));
    assert!(later.locked_by.is_none());
    assert_eq!(
        w.run_once().await.unwrap(),
        Ran::Idle,
        "not due before `until`"
    );

    // Deferred again and again, a job with one attempt never dies of it.
    for _ in 0..2 {
        sqlx::query("update jobs set run_at = now() where id = $1")
            .bind(job.id)
            .execute(&pool)
            .await
            .unwrap();
        assert!(matches!(w.run_once().await.unwrap(), Ran::Deferred(_)));
    }
    sqlx::query("update jobs set run_at = now() where id = $1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let Ran::Succeeded(done) = w.run_once().await.unwrap() else {
        panic!("the fourth run succeeds")
    };
    assert_eq!(done.attempts, 1);
    let events = q.events(job.id).await.unwrap();
    let names: Vec<&str> = events.iter().map(|e| e.event.as_str()).collect();
    assert_eq!(
        names,
        [
            "enqueued",
            "started",
            "deferred",
            "started",
            "deferred",
            "started",
            "deferred",
            "started",
            "succeeded"
        ]
    );
    assert_eq!(events[2].error.as_deref(), Some("not yet 1"));
}

#[sqlx::test(migrator = "rustapex_db_postgres::MIGRATOR")]
async fn a_deferral_is_fenced_and_bounded(pool: PgPool) {
    let q = immediate(pool);
    q.enqueue(NewJob::new("limited", json!({})))
        .await
        .unwrap()
        .unwrap();
    let claimed = q
        .claim("w1", &kinds(&["limited"]), Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    let far = OffsetDateTime::now_utc() + time::Duration::days(30);
    // Another worker cannot defer a job it does not hold.
    assert!(matches!(
        q.defer(&claimed, "w2", far, "x").await,
        Err(JobError::LeaseLost(_))
    ));
    let later = q.defer(&claimed, "w1", far, "x").await.unwrap();
    assert!(
        later.run_at <= OffsetDateTime::now_utc() + time::Duration::days(1),
        "a deferral is at most a day"
    );
    // Deferring twice with the same claim is refused: the job is no longer running.
    assert!(matches!(
        q.defer(&claimed, "w1", far, "x").await,
        Err(JobError::LeaseLost(_))
    ));
    let past = q
        .claim("w1", &kinds(&["limited"]), Duration::from_secs(60))
        .await
        .unwrap();
    assert!(past.is_none(), "not due yet");
}
