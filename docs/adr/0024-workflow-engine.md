# ADR-0024: Workflow engine — locked, idempotent transitions over a pinned definition

- Status: Accepted
- Date: 2026-12-13

## Context

E09-002 (#43) runs the workflows declared in metadata (ADR-0023). Acceptance: an invalid
transition is rejected, concurrent approval of the same task is applied once, actions are
idempotent, and every transition is transactional. The subject row usually lives in an
application datasource, a different database from the platform database that holds the engine's
state, so one transaction cannot span both.

## Decision

1. **Three platform tables.** `workflow_instances` (one run over one record), `workflow_tasks`
   (the approval steps it entered; at most one open per instance) and `workflow_events` (the
   append-only trail, guarded by a trigger like `audit_logs`). A partial unique index allows one
   *running* instance per record.
2. **Pinned definition.** An instance stores the application version published when it started
   and always follows that version's workflow; publishing a new version only affects new
   instances.
3. **Payload snapshot.** Submit reads the subject row once and stores it as `payload`. Route
   conditions and column assignees read the snapshot, so editing the record during approval
   cannot change who approves it or which route it takes. Resubmitting after a return re-reads
   the row.
4. **Locking.** A submit takes a transaction-scoped advisory lock on the record key; a decision
   locks the task and its instance (`for update`); a cancel locks the instance. A concurrent second
   decision waits, then finds the task decided: `AlreadyDecided`.
5. **Idempotency.** Repeating the same action by the same user (submit of a record they already
   submitted, the same decision on the same task, cancelling twice) returns the current state with
   `replayed: true` and writes nothing. A different user or a different decision is a conflict.
6. **Who may act.** Starting needs one of `start.roles` (if any). A task is decided only by its
   assignee: holders of its role or its named users (column assignees are resolved to a user name
   when the task is created). Only the initiator may cancel. Approved and rejected are final;
   returned and cancelled records may be submitted again as a new instance.
7. **Status write inside the platform transaction.** Order: lock, check, write platform rows,
   write the subject's status column, commit. A failing status write rolls the transition back.
   If the platform commit fails after the status write, the row shows a status the engine does
   not have until the next transition; the engine's tables are the source of truth.
8. **Publish checks the subject** against the live catalogue: table, primary key, status column,
   column assignees and route condition columns (`catalog` issues, ADR-0014).
9. **Library first.** `rustapex-workflow` exposes `WorkflowEngine::{submit, decide, cancel,
   instance, latest, tasks, events}`; the server owns one and resolves subjects through its
   datasource registry. HTTP endpoints and the inbox came with E09-003. Since E09-004 every applied transition also writes
   an `audit_logs` row (`workflow_submit|approve|reject|return|cancel`, object `workflow_instance`)
   inside the same transaction, carrying the actor, comment, from/to step, new status, IP and
   request ID; idempotent replays write nothing.

## Consequences

- No distributed transaction; the one inconsistency window (commit failure after a successful
  status write) is visible only in the status column and heals on the next transition.
- Approval does not lock the business record; preventing edits while a request is in approval
  is a page rule (E09-004/E07-012).
- Return does not reopen the old instance; history is per instance, and the record's history is
  all its instances in order.
