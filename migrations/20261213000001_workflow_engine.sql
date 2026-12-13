-- RustAPEX platform database — workflow engine (E09-002, ADR-0024). Conventions: lowercase SQL,
-- 3-space indentation.

-- One row per run of a workflow over one subject row. The definition is pinned to the
-- application version that was published when the instance started; `payload` is the subject
-- row as submitted, which conditions and column assignees read.
create table workflow_instances (
   id              uuid           primary key,
   application_id  uuid           not null references applications (id),
   version_id      uuid           not null references application_versions (id),
   workflow_id     varchar(63)    not null,
   business_key    varchar(200)   not null,
   status          varchar(20)    not null,
   current_step    varchar(63)    not null,
   payload         jsonb          not null,
   started_by      varchar(200)   not null,
   started_at      timestamptz    not null default now(),
   ended_by        varchar(200),
   ended_at        timestamptz,
   constraint workflow_instances_status_ck
      check (status in ('running', 'approved', 'rejected', 'returned', 'cancelled')),
   constraint workflow_instances_end_ck
      check ((status = 'running') = (ended_at is null))
);

-- At most one running instance per subject row: concurrent submits collide here.
create unique index workflow_instances_running_uk
   on workflow_instances (application_id, workflow_id, business_key)
   where status = 'running';
create index workflow_instances_subject_ix
   on workflow_instances (application_id, workflow_id, business_key, started_at desc);

-- One row per approval step an instance entered. Exactly one task of a running instance is
-- open; the assignee is resolved when the task is created (role, or user names).
create table workflow_tasks (
   id              uuid           primary key,
   instance_id     uuid           not null references workflow_instances (id),
   step_id         varchar(63)    not null,
   assignee_role   varchar(63),
   assignee_users  text[]         not null default '{}',
   status          varchar(20)    not null default 'open',
   decision        varchar(20),
   decided_by      varchar(200),
   comment         text,
   created_at      timestamptz    not null default now(),
   completed_at    timestamptz,
   constraint workflow_tasks_status_ck
      check (status in ('open', 'completed', 'cancelled')),
   constraint workflow_tasks_decision_ck
      check (decision in ('approve', 'reject', 'return')),
   constraint workflow_tasks_assignee_ck
      check (assignee_role is not null or cardinality(assignee_users) > 0),
   constraint workflow_tasks_done_ck
      check ((status = 'open') = (completed_at is null)),
   constraint workflow_tasks_decided_ck
      check ((status = 'completed') = (decision is not null and decided_by is not null))
);

create unique index workflow_tasks_open_uk
   on workflow_tasks (instance_id)
   where status = 'open';
create index workflow_tasks_open_role_ix
   on workflow_tasks (assignee_role)
   where status = 'open';
create index workflow_tasks_open_users_ix
   on workflow_tasks using gin (assignee_users)
   where status = 'open';

-- The trail of every transition (approval history, E09-007). Append-only.
create table workflow_events (
   id              bigint         generated always as identity primary key,
   instance_id     uuid           not null references workflow_instances (id),
   task_id         uuid           references workflow_tasks (id),
   action          varchar(20)    not null,
   actor           varchar(200)   not null,
   comment         text,
   from_step       varchar(63),
   to_step         varchar(63),
   created_at      timestamptz    not null default now(),
   constraint workflow_events_action_ck
      check (action in ('submit', 'approve', 'reject', 'return', 'cancel'))
);

create index workflow_events_instance_ix on workflow_events (instance_id, id);

create function workflow_events_append_only() returns trigger
   language plpgsql
as $$
begin
   raise exception 'workflow_events is append-only'
      using errcode = 'insufficient_privilege';
end;
$$;

create trigger workflow_events_append_only_trg
   before update or delete or truncate on workflow_events
   for each statement execute function workflow_events_append_only();
