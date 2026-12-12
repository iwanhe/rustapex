# ADR-0021: Dynamic actions as shared state rules, re-checked on submit; optimistic locking

- Status: Accepted
- Date: 2026-12-12

## Context

Session 14 opens Phase 3 (milestone 0.4.0) with dynamic action execution (E04-013, #49),
optimistic locking on page submit (#121) and two publish checks carried over from Phase 2 (#129).

Dynamic actions have been part of the metadata schema since 0.0.1 (`event`, `target`, optional
`condition`, `execute` steps) and were checked only for references. The page submit pipeline
(ADR-0013) keeps the page state on the server, refuses changes to items that are hidden or read
only, and runs every validation. If the browser alone ran the actions, a user could submit an item
an action hides, skip a `set_value`, or hit a validation on an item they cannot see. Metadata is
never executed (ADR-0005): there is no JavaScript or SQL in an action, only declared steps.

The last save used to win when two people edited the same record.

## Decision

1. **Actions are state rules, evaluated the same way in Rust and TypeScript.**
   `rustapex_metadata::actions` and `apps/web/src/lib/dynamic-actions.ts` implement one
   evaluator. A condition is tested on the value of the action's `target` item; no condition means
   it holds. `show`/`enable` set shown/enabled to *holds*, `hide`/`disable` to *not holds*;
   `set_value` writes its value only while the condition holds and holds the item (not editable).
   Actions run in page order, so a later condition sees an earlier `set_value`. Because the result
   depends only on the values and never on the order of events, the server can recompute it.
   Comparisons: a blank value matches nothing (`is_null` and `not_equals` hold, other comparisons do not); two numbers (JSON numbers, or text that is a plain
   decimal number) compare numerically; anything else compares as text by code point.
   `schema/metadata/v1/dynamic-actions.cases.json` holds the conformance cases both test suites run.
2. **Where each event runs.** `change` and `load` run in the browser on open and on every change
   (display phase). On submit the server evaluates the display phase on the submitted values (the
   raw text for values that failed to parse, as the browser saw them), refuses with 403 any
   submitted item that is hidden or disabled (audited as `access_denied`), then runs the submit
   phase (`submit`, `before_save`: `set_value` only), and skips the validations of items an action
   hides. A statically hidden item that a `change`/`load` action may show can be submitted while it
   is shown. `click` actions, `alert`, `navigate`, `refresh` and `submit` steps run in the browser
   only; they cannot widen what the server accepts.
3. **Publish refuses actions the runtime cannot run**: steps not allowed for the event, wrong target
   kinds, missing or superfluous values, a `submit` step naming a navigate/cancel button, and
   `execute_query` until runtime query sources exist (#123). `refresh` may only run on `click`,
   because it reloads the form and would loop on `change`/`load`.
4. **Optimistic locking compares the values the user opened.** The submit pipeline passes the
   page state's values (what the server sent when the page opened) to `FormAccess::update` and
   `delete`. After `SELECT … FOR UPDATE`, every readable item in that snapshot is compared with the
   current row; any difference rolls back, writes a `conflict` audit entry (old = current row,
   new = attempted values) and answers `409 conflict`. No version column is required, so it works on
   existing tables.
5. **Publish checks (#129).** A table report may only sort by columns in its `columns` list, and
   `settings.timezone` must be an IANA zone name exactly as the bundled tz database spells it
   (`jiff` with its embedded database, so the check does not depend on the host).

## Consequences

- One behaviour in the browser and the server, pinned by shared cases; a browser that skips the
  actions cannot store what the rules forbid.
- Breaking for metadata: publish now refuses action shapes that were accepted but never ran
  (`refresh` on change/load, `execute_query`, steps on the wrong event or target), report sorts
  outside `columns`, and time zones that are not exact IANA names.
- Actions only affect items of the page's bound form; showing and hiding regions applies page-wide.
  The Builder preview and canvas do not run actions. Date-masked values are compared as the text
  the user typed in the browser and as the canonical date on the server, so date conditions should
  use `is_null`/`is_not_null` until masked dates are canonicalised in the browser.
- Comparing the opened values means a change to a column the page does not show is not a conflict;
  a version column can be added later without changing the API.
