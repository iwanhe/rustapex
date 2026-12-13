# ADR-0023: Workflow metadata — a loop-free step graph over one table row

- Status: Accepted
- Date: 2026-12-13

## Context

E09 (Phase 3) adds approval workflows: submit, approve, reject, return, cancel, sequential and
conditional approval, assignment, history, delegation and SLA (FR-WF). E09-001 (#42) defines how
they are declared; the engine (#43), inbox (#44), actions (#45), routing (#46), history (#47) and
SLA (#48) build on that. Metadata stays declarative (ADR-0005): no scripts, and everything the
engine needs must be checkable at publish.

## Decision

1. **Schema 1.2 adds `workflows`.** Additive, like 1.1 (ADR-0015): every older document is a
   valid 1.2 document, `upgrade` only rewrites `schema_version`, workflows require 1.2, new Builder
   applications start at 1.2.
2. **The subject is one table row** (`datasource`, `table`, `primary_key`), so an instance is
   keyed by `(workflow, primary key)` and conditions read that row. An optional `status_column`
   receives each step's `status`, which lets existing reports show progress without joins.
3. **Two step types.** `approval` steps have an `assignee` and the routes of the two decisions,
   `on_approve` and `on_reject`; `terminal` steps have an `outcome` (`approved` or `rejected`) and
   nothing else. Return-to-initiator and cancel are engine actions on a running instance, not
   graph edges, so they cannot create loops.
4. **Assignee = exactly one of** a declared application `role`, named platform `users`, or a
   `column` of the subject row holding a user name. Delegation and SLA (#48) extend this later.
5. **Routes, first match wins, mandatory default.** A decision leads to a step id or to a list of
   `{when, next}` routes tried in order; every route but the last has a condition and the last has
   none. Conditions compare a subject column with a constant using the dynamic-action operators
   (ADR-0021), so a decision always leads somewhere.
6. **No loops.** Publish refuses a step graph with a cycle and any step unreachable from the start
   step. Every instance therefore ends after at most `steps.len()` decisions. A rework loop is
   expressed with "return" (#45), which restarts the workflow from its start step.
7. **Not sent to browsers.** The runtime API never includes workflow definitions; the inbox and
   actions (#44, #45) will expose only what a user may act on.

## Consequences

- Graph checks live in `rustapex_metadata::workflow` (`reachable`, `find_cycle`, `routes`) and are
  reused by the engine.
- Column names in `subject` and `when` are syntax-checked only; checking them against the live
  catalogue at publish (as for pages, ADR-0014) arrives with the engine (#43), which also needs the
  `workflow_instances` / `workflow_tasks` tables (docs/ERD.md).
- Parallel approval (all of / any of several steps) is not expressible; it would need a new step
  type in a later minor version.
