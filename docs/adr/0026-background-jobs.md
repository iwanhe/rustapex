# ADR-0026: Background jobs on a PostgreSQL queue

- Status: Accepted
- Date: 2026-12-29

## Context

E11-004 (#60) needs scheduled and queued work outside requests: workflow escalation
(ADR-0025 ran it on a per-replica timer as a stopgap), notifications (E11-005) and
housekeeping. The platform already depends on PostgreSQL, runs several stateless replicas
(NFR-006), and must not add an infrastructure component just for a queue.

## Decision

1. **The queue is a table.** A new crate, `rustapex-jobs`, keeps jobs in `jobs` (kind, JSON
   payload, status, attempts, `run_at`, lease) in the platform database. A worker claims the
   next due job of a kind it handles with `for update skip locked`. It holds the job under a
   lease (`locked_by`, `locked_until`). Replicas claim side by side and never get the same job.
2. **Completion is fenced.** `complete` and `fail` succeed only for the worker holding the
   claim's attempt number. A worker whose lease expired, and whose job was claimed again,
   cannot record a result (`LeaseLost`).
3. **Retries back off, then stop.** A failure queues the job again after
   `base · 2^(attempt-1)` (default 10 s, capped at 1 h) until `max_attempts` (default 5). Then
   it is `dead`, kept and audited (`audit_logs` `job_dead`). Expired leases (a worker that
   stopped) count as failed attempts and are given back by any worker.
4. **Handlers run within the lease.** A handler that outlives it fails ("timed out").
5. **Delivery is exactly once while workers stay up, at least once across crashes.** A job
   whose worker died runs again after its lease, so handlers are idempotent. Escalation
   already is: each task escalates once.
6. **Schedules are slots.** A schedule (`kind` every `n` seconds) is ticked by every replica.
   Each tick enqueues the current slot's job with the dedupe key `kind@ns#slot`. The partial
   unique index keeps one job per slot, however many replicas tick. A scheduled job has one
   attempt: the next slot follows instead of a retry.
7. **Job audit.** `job_events` records every transition per attempt: enqueued, started,
   succeeded, retry, expired, dead, with worker and error. Its rows are never updated. A daily
   `jobs.prune` job deletes succeeded jobs, with their trail, after
   `RUSTAPEX_JOBS_RETENTION_DAYS` (default 30). Dead jobs are kept. Platform users read jobs
   and trails through `GET /api/v1/jobs` and `GET /api/v1/jobs/{id}` (`apps:read`).
8. **The server runs the platform's jobs.** `RUSTAPEX_JOB_WORKERS` (default 2; `0` for a
   web-only replica) workers per replica run:
   - `workflow.escalate_overdue`, scheduled every `RUSTAPEX_WORKFLOW_SWEEP_SECONDS`; this
     replaces ADR-0025's timer;
   - `jobs.prune`, daily.
9. **Payloads are references, not secrets.** Payloads are at most 64 KiB. Payloads and errors
   are shown to platform users, so they never carry credentials.

## Consequences

- No new infrastructure. Throughput is bounded by the platform database, which is enough for
  platform work (escalation, notifications); bulk data pipelines are out of scope.
- E11-005 notifications enqueue `mail.*` jobs and get retries, backoff and the trail for free.
- Job kinds are code, not metadata. Application-defined jobs (Phase 4) will need an
  authorization model of their own: done in ADR-0049 (`app.job`, runs with declared roles or as
  the caller).
- No admin "retry dead job" action yet: re-enqueue is a follow-up, done in ADR-0049
  (`POST /api/v1/jobs/{id}/requeue`, `jobs:manage`).
