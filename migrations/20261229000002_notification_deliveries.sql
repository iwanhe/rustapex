-- RustAPEX platform database — notification deliveries (E11-005, ADR-0027).
-- Conventions: lowercase SQL, 3-space indentation.

-- One row per message sent (or deliberately not sent) about a workflow task: the audit of who
-- was told what, and what makes a retried notification job skip the people already reached.
create table notification_deliveries (
   id          uuid           primary key,
   kind        varchar(100)   not null,
   task_id     uuid           not null references workflow_tasks (id),
   reason      varchar(20)    not null,
   username    varchar(200)   not null,
   email       varchar(320),
   status      varchar(20)    not null,
   detail      text,
   job_id      uuid,
   created_at  timestamptz    not null default now(),
   constraint notification_deliveries_status_ck
      check (status in ('sent', 'skipped')),
   constraint notification_deliveries_once_ux
      unique (kind, task_id, reason, username)
);

create index notification_deliveries_task_ix on notification_deliveries (task_id);
