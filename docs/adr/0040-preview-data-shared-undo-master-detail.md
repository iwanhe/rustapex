# ADR-0040: The preview reads data as its viewer would, undo covers the whole Builder, and the generator lists detail rows

- Status: Accepted
- Date: 2026-12-30

## Context

Session 28 of Phase 4 closes the Builder follow-ups carried out of Phase 2: draft preview with data
(#132), undo and redo for the page list and the menu (#133), and composite keys and master-detail
pages in the CRUD generator (#134).

The preview (ADR-0019) rendered the draft without data, because the runtime only serves published
versions and its data endpoints read the published definition. Undo (ADR-0020) kept snapshots per
browser tab but only the Page Designer recorded them. The generator (ADR-0020) refused tables with
a composite key and made one report and one form per table.

## Decision

### Preview with data (#132)

1. **Preview endpoints on the platform API.** `GET /api/v1/applications/{slug}/preview/regions/{region}/rows`
   (the runtime's query: page, size, sort, filters, search, columns) and
   `GET …/preview/pages/{page}/state[?key=]` read the version the Builder edits (the open draft,
   else the live version). They sit behind `require_platform`, so they need `apps:read`; a runtime
   user gets 403, audited as `access_denied`.
2. **Read as the viewer would.** The data is read with the caller's own application roles,
   attributes and user name: region authorization, row policies and `:APP_USER` binds hold as in
   the runtime. A developer never sees more rows in the preview than the runtime would show them;
   a region they may not see shows its own 403 message in place of rows.
3. **Never writes.** The preview keeps no page state and no report settings, searches no lists
   and uploads no files. Its form submits to `POST …/preview/pages/{page}/submit`, which always
   answers `403 preview_read_only` (and is audited like any refused call); the runtime's submit is
   never reached. Editable grids show no rows in the preview.
4. Because nothing is kept, a report that reads page items (a filter form's values, a
   master-detail page's record key) sees their defaults in the preview.

### Undo across the Builder (#133)

5. **One history per application and tab.** The page list and the menu editor record their edits
   in the same snapshot history as the Page Designer (`sessionStorage`, `rustapex.undo.<slug>`),
   with the same Undo and Redo buttons (`restore_definition`). A page deleted on the page list comes
   back whole, with its regions and ids; a menu change is undone and redone; an undo against a
   draft changed elsewhere is refused with the existing 412 message.
6. **Not shared between tabs.** Each tab keeps its own history, as before: a change one tab did
   not make clears that tab's stacks, so an undo never writes over another tab's or user's work.

### Generator (#134)

7. **Composite primary keys stay refused**, with the reason in the message: forms open a row by
   one key column (`FormAccess`, the page state and row links all carry one key). Supporting them
   needs a runtime key of several columns first; until then a view with a single-column key is the
   way. A foreign key of several columns is not offered as a list of values (a list binds one value);
   its columns become plain items (schema discovery reports single-column references only).
8. **Master-detail.** `detail` (API, `--detail` in the CLI, *Detail table* in the Builder) names a
   table in the same schema whose single-column foreign key points to the table's key. The form
   page then also holds a hidden item bound to the key and a report of the detail rows whose query
   builder filters the link column by that item (`equals`, bound, never SQL text), ordered by the
   detail's key. A detail table without such a link, or with several, is refused with a message
   that says so.
9. **The runtime binds the form first.** A page's form state is read (and kept for the session)
   before its reports, so a detail report reads the record just opened.

## Consequences

- No schema or migration change. The platform API gains three documented operations and the error
  code `preview_read_only`.
- Detail rows are listed, not edited, on the form page; editing them in place is what editable grids
  (ADR-0037) are for, and the generator does not create grids yet.
- Anonymous viewers keep no page state, so in an application without sign-in a detail report
  shows no rows.
