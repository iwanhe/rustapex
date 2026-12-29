# ADR-0025: Workflow due dates, escalation and delegation

- Status: Accepted
- Date: 2026-12-13

## Context

E09-009 (#48) asks for approver delegation windows, due dates and overdue escalation "via
jobs". The background job queue (E11-004, #60) does not exist yet. Approvers must be able to
hand their tasks to someone while away, and a task left too long must not block a request
silently.

## Decision

1. **Service level in metadata.** An approval step may declare
   `sla: { due_in: 2d | 48h, escalate_to?: { role } | { users } }` (schema 1.2, at most 365
   days). The engine sets `workflow_tasks.due_at` when it creates the task; a column of the
   row is not allowed as an escalation target.
2. **Escalation is a sweep in the engine.** `WorkflowEngine::escalate_overdue(now, limit)`
   takes one overdue, not yet escalated task at a time with `for update skip locked`, marks it
   (`escalated_at`), reassigns it when the step has `escalate_to`, and writes an `escalate`
   event (actor `system`) and a `workflow_escalate` audit entry in the same transaction. Each
   task escalates **once**: several replicas can sweep together without handling a task twice.
   Until the job queue exists every replica runs the sweep on a timer
   (`RUSTAPEX_WORKFLOW_SWEEP_SECONDS`, default 60, `0` disables it); #60 will move the call
   into a scheduled job without changing the engine. *Update (E11-004, ADR-0026): the sweep is
   now the scheduled job `workflow.escalate_overdue`, enqueued once per slot and run by the
   job workers.*
3. **Escalation reassigns.** With `escalate_to` the original assignee loses the task; without
   it the task is only marked overdue and stays where it is. The inbox shows `overdue` from
   `due_at` even before the sweep runs.
4. **Delegation is a time window, not a reassignment.** `workflow_delegations` records
   delegator, delegate, window and comment per application. Tasks keep their assignee; while a
   delegation is active the server adds the delegator (with their current application roles)
   to the actor, so the delegate's inbox lists the delegator's tasks (`on_behalf_of`) and the
   engine lets the delegate decide them. Events and audit record both names. The delegator
   keeps their tasks too.
5. **Rules.** Delegations are created and revoked by the delegator only (self-service in the
   inbox), audited (`workflow_delegate`, `workflow_delegation_revoke`). They are never
   transitive, never to oneself, at most 366 days, may not end in the past, and may not overlap
   another delegation of the same delegator in the application (serialised with an advisory
   lock). The delegate must be an active user; a disabled delegator lends nothing. A delegate
   never decides their own request on behalf of someone else.

## Consequences

- Escalation latency is bounded by the sweep interval, not exact to the second.
- Moving the sweep to the job queue (#60) is a scheduling change only.
- Notifications about due, overdue or delegated tasks wait for E11-005 (#61, email).
- Delegation does not grant the delegator's other permissions (pages, regions): only their
  workflow tasks.
