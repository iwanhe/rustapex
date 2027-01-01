# ADR-0049: Application jobs run a declared process on a schedule or from an endpoint

- Status: Accepted
- Date: 2027-01-01

## Context

E02-008 (#164) carries two follow-ups of ADR-0026: the job queue runs platform jobs only, and a
dead job stays dead. Applications need background work of their own (a nightly record, a call to
an external system every hour, work a caller starts and does not wait for), declared in metadata
and checked on publish like everything else. ADR-0048 left "queue a job from an endpoint" to this
decision. Acceptance: an application job runs on its schedule and stops when the version that
declares it is rolled back; queueing a dead job again needs a permission and is audited.

## Decision

1. **Jobs are metadata.** Schema 1.11 adds `jobs`: each has an `id`, an optional `schedule`
   (`every` 60 s to 30 days, an optional `offset` so a daily job can run at 02:00 in Jakarta),
   `roles`, `parameters` and `validations` like a writing endpoint's, `max_attempts` (1–10;
   default 1 for a scheduled run, 3 for a queued one) and a `process`. Publish checks every
   reference, as for endpoints, and the plugin a `plugin` process names.
2. **Three declarative processes, no code.** `write` writes one record like a writing endpoint
   (`operation: create | update | delete`); `workflow` submits or cancels a record's approval;
   `plugin` calls an installed action plugin (ADR-0039) with inputs from job parameters (which
   need `item_values`) or constants, as one invocation with the plugin's retries. Set-based
   updates and SQL stay out (ADR-0008): nothing could check their row policies or audit them.
3. **Who a run is.** A scheduled run holds the job's `roles` and no user attributes, under the
   user name `job:<id>`; row policies apply as to such a user, and `username: true` writes that
   name. Naming roles instead of a user keeps the same package valid in every environment
   (ADR-0034). A queued run is the caller of the endpoint: they need one of the job's roles when
   they queue it and when it runs; their roles and attributes are read again then, so a role taken
   away in between stops the run.
4. **Endpoints queue jobs.** An endpoint whose process is `enqueue` (a `post`) passes its
   parameters to the job by name; publish checks that their types match and that the job's
   required parameters are required by the endpoint. The call checks the endpoint's roles, its own
   and the job's validations (`422`), then writes the job and the audit record (`job_enqueued`) in
   one transaction and answers `202` with the job's id.
5. **Only the published version runs.** A platform schedule, `app.jobs.schedule` (every 30 s on each
   replica), queues the *next* slot of every scheduled job of every published application, under a
   dedupe key per application, job, schedule and slot, so replicas queue it once. An `app.job` run
   reads the published version again and skips (succeeds without acting) when that version no
   longer declares the job or schedules it differently. Rolling back to a version without the job
   therefore stops it: no new slot is queued and a queued slot runs nothing. Jobs name their
   application (`jobs.application_id`) and go with it.
6. **Dead jobs can be queued again.** `POST /api/v1/jobs/{id}/requeue`, `rustapex jobs requeue` and
   the Builder's *Jobs* screen (a list of jobs, dead ones first, with each job's trail) give a dead
   job a new run: due now, attempts counted afresh,
   optionally another budget. Only a dead job qualifies (`409` otherwise). It needs the new
   platform permission `jobs:manage` (ADMIN; with `apps:write`, as every platform write) and is
   recorded as `requeued` in the job's trail and `job_requeued` in the audit trail with the old
   status, attempts and error. Any job may be queued again, platform or application.

## Alternatives

- **A user to run scheduled jobs as** (`run_as: batch-user`). Users differ between environments, so
  a package promoted from QA to production would run as nobody, or as the wrong person; and a job
  would borrow a person's attributes.
- **Enqueue the current slot**, as platform schedules do. A daily job published in the afternoon
  would then run at once; the next slot is what an application author expects.
- **Cron expressions.** More expressive, but another syntax and time-zone rules to validate;
  `every` with `offset` covers hourly, daily and weekly work, and cron can be added later.
- **Retrying dead jobs automatically.** A job is dead because it failed repeatedly; another run is
  a decision someone should take and answer for.

## Consequences

- A scheduled job has no parameters of its own (the schedule gives none), so a required parameter
  is refused on a scheduled job; parameters serve queued runs and plugin inputs.
- A skipped run is a succeeded job; the server log says why. The job's trail shows no attempt of
  the process.
- The job payload carries the caller's user id and name and the parameters, shown to platform
  users like every payload (ADR-0026): endpoints should not pass secrets as parameters.
- Work on many rows waits for a set-based process that can honour row policies and audit each row.

| Criterion | Covered by |
| --- | --- |
| An application job runs on its schedule and stops when the version that declares it is rolled back | server `app_jobs` tests: a scheduled write runs on its slot with its roles, the rolled-back job queues no slot and its queued slot writes nothing; `plugins` test: a scheduled plugin job calls its action |
| Re-enqueueing needs a permission and is audited | server `app_jobs` test (developer and token without `jobs:manage` refused, `job_requeued` audited, trail `requeued`); `rustapex-jobs` queue test; Playwright `25-builder-jobs` (an ADMIN queues a dead job again from the Builder, an AUDITOR reads jobs without the button) |
| Tests added (positive and negative); CI green | metadata `job_tests` (schema, semantic and enqueue checks), queue, server and CLI tests |
