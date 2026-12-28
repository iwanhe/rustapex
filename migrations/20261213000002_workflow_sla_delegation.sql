-- RustAPEX platform database — workflow due dates, escalation and delegation (E09-009).
-- Conventions: lowercase SQL, 3-space indentation.

-- A task of a step with an `sla` is due at `due_at`; the escalation sweep marks it once
-- (`escalated_at`) and, with `escalate_to`, reassigns it.
alter table workflow_tasks
   add column due_at        timestamptz,
   add column escalated_at  timestamptz;

create index workflow_tasks_due_ix
   on workflow_tasks (due_at)
   where status = 'open' and escalated_at is null and due_at is not null;

-- A delegate deciding a task records whom they acted for; `escalate` is written by the sweep.
alter table workflow_events
   add column on_behalf_of  varchar(200);

alter table workflow_events
   drop constraint workflow_events_action_ck;

alter table workflow_events
   add constraint workflow_events_action_ck
      check (action in ('submit', 'approve', 'reject', 'return', 'cancel', 'escalate'));

-- An approver hands their tasks of one application to another user for a time window. A
-- delegation is never transitive: only the delegator's own tasks are shared.
create table workflow_delegations (
   id              uuid           primary key,
   application_id  uuid           not null references applications (id),
   delegator       varchar(200)   not null,
   delegate        varchar(200)   not null,
   starts_at       timestamptz    not null,
   ends_at         timestamptz    not null,
   comment         text,
   created_at      timestamptz    not null default now(),
   revoked_at      timestamptz,
   constraint workflow_delegations_self_ck
      check (delegator <> delegate),
   constraint workflow_delegations_window_ck
      check (ends_at > starts_at)
);

create index workflow_delegations_delegate_ix
   on workflow_delegations (application_id, delegate, ends_at)
   where revoked_at is null;
create index workflow_delegations_delegator_ix
   on workflow_delegations (application_id, delegator, ends_at)
   where revoked_at is null;
