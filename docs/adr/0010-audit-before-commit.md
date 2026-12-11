# ADR-0010: Application data changes are audited before they are committed

- Status: Accepted
- Date: 2026-12-08

## Context

The audit trail (`audit_logs`) lives in the **platform** database. Application data lives in each
application's **datasource**, which may be a different database or server. A data change and its
audit record therefore cannot share one database transaction (short of two-phase commit, which we
do not want to require from every datasource).

Two orders are possible:

1. Commit data, then write audit — a crash or audit failure in between leaves a change with **no**
   audit record.
2. Write audit, then commit data — a failed commit leaves an audit record for a change that did
   **not** happen.

For enterprise use, an unaudited change is the worse outcome.

## Decision

The data engine (`rustapex-data`) runs every change as:

```text
begin (datasource) → lock + read old values → DML … returning new values
  → audit sink writes the record (platform DB)   ── fails → transaction dropped → rolled back
  → commit (datasource)                          ── fails → audit "commit_failed" (best effort)
```

- Old and new values are captured inside the same datasource transaction (`select … for update`).
- If the audit record cannot be written, the change is rolled back: **no unaudited data change**.
- If the commit fails after auditing, a compensating `commit_failed` audit record is written, so
  reviewers can tell the change did not take effect.
- Audit records use `object_type = 'record'`, `object_id = 'schema.table:primary-key'`, and carry
  actor, IP address and request id like every other audit record.

## Consequences

- The audit store's availability gates writes: if the platform DB is down, application writes
  fail. This is intended.
- A rare `commit_failed` (or, on a crash between the two steps, an audit record without a matching
  change) is possible; it is visible and explainable, unlike a silent unaudited change.
- If a datasource is the platform database itself, the guarantee is the same; a future
  optimisation may write both in one transaction in that case.
