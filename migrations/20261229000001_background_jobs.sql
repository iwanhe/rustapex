-- RustAPEX platform database — background jobs (E11-004, ADR-0026).
-- Conventions: lowercase SQL, 3-space indentation.

-- One row per job. A worker claims a due job with `for update skip locked` under a lease
-- (`locked_by`, `locked_until`); `attempts` counts claims and fences completion, so a worker
-- whose lease was taken over cannot finish the job.
create table jobs (
   id            uuid           primary key,
   kind          varchar(100)   not null,
   payload       jsonb          not null default '{}'::jsonb,
   status        varchar(20)    not null default 'queued',
   attempts      integer        not null default 0,
   max_attempts  integer        not null default 5,
   run_at        timestamptz    not null default now(),
   -- Unique while set: one job per key (a schedule slot, an idempotent request).
   dedupe_key    varchar(200),
   locked_by     varchar(200),
   locked_until  timestamptz,
   last_error    text,
   created_at    timestamptz    not null default now(),
   started_at    timestamptz,
   finished_at   timestamptz,
   constraint jobs_status_ck
      check (status in ('queued', 'running', 'succeeded', 'dead')),
   constraint jobs_attempts_ck
      check (attempts >= 0 and max_attempts between 1 and 100)
);

create unique index jobs_dedupe_ux on jobs (dedupe_key) where dedupe_key is not null;
create index jobs_due_ix on jobs (run_at) where status = 'queued';
create index jobs_lease_ix on jobs (locked_until) where status = 'running';
create index jobs_kind_ix on jobs (kind, created_at desc);
create index jobs_finished_ix on jobs (finished_at) where status = 'succeeded';

-- The trail of every job: enqueued, started, succeeded, retry, expired, dead. Rows are never
-- changed; they go only with their job when finished jobs are pruned after the retention
-- period (dead jobs are kept, and also written to audit_logs).
create table job_events (
   id          bigserial      primary key,
   job_id      uuid           not null references jobs (id) on delete cascade,
   attempt     integer        not null,
   event       varchar(20)    not null,
   worker      varchar(200),
   error       text,
   created_at  timestamptz    not null default now(),
   constraint job_events_event_ck
      check (event in ('enqueued', 'started', 'succeeded', 'retry', 'expired', 'dead'))
);

create index job_events_job_ix on job_events (job_id, id);

create function job_events_no_update() returns trigger
   language plpgsql
as $$
begin
   raise exception 'job_events rows are never changed'
      using errcode = 'insufficient_privilege';
end;
$$;

create trigger job_events_no_update_trg
   before update or truncate on job_events
   for each statement execute function job_events_no_update();
