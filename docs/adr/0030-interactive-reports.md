# ADR-0030: Interactive reports keep their view in the URL and save it per user

- Status: Accepted
- Date: 2026-12-29

## Context

E06-013 (#50) asks for the interactive report features: toolbar search, column filters, column
selection, and settings that persist per user. Until now `interactive_report` rendered exactly like
`report`: paging, sorting and a search across the returned columns, kept in the page URL
(ADR-0014). The rows endpoint already accepted column filters (`filter=column:op:value`), but no
screen offered them.

## Decision

1. **The view stays in the URL.** An interactive report adds repeated `{region}_f=column:op:value`
   filters and `{region}_col=column` shown columns to `{region}_page`, `_sort` and `_q`. The filter
   and column forms are plain GET forms, so they work without script and a view can be shared as a
   link. Operators: equals, contains, at least, at most; at most 10 filters in the web app (20 in
   the API).
2. **The server chooses the columns.** The rows endpoint takes `columns=a,b`, a subset of the
   source's columns (the same allowlist as sorting and filtering), returned in the source's order.
   The search looks only at the shown columns; filters and sorting may still use any source column.
   The response lists every column as `available`, for the chooser and the filter form.
3. **Settings are saved per user, application and region** in the platform table
   `report_settings` (search, sort, filters, shown columns; not the page number), through
   `GET/PUT/DELETE /api/v1/runtime/apps/{slug}/regions/{region}/settings`. Region ids are unique in
   an application, so the key survives page renames. Only `interactive_report` regions have them.
4. **A save is a run.** Before storing, the server runs the report once with the settings, for that
   viewer and with page size 1. Unknown columns, operators and ill-typed values are refused with
   `400` exactly as the rows endpoint refuses them, and nothing is stored.
5. **Same access as the rows.** The viewer must be signed in, and allowed to open the region's page
   and see the region and every region around it. Anonymous viewers of a public application have
   nothing saved and cannot save. Writes need the session's CSRF token.
6. **Saved settings apply only when the URL does not state the view.** Opening the page without any
   `{region}_…` parameter uses the user's saved settings. Every link and form of an interactive
   report states its view, with the marker `{region}_v=1` when nothing else is set, so a user who
   clears a filter sees the defaults and not their saved view again. *Reset* deletes the saved
   settings.
7. **Stale settings fall back.** A republish can remove a column a user saved. The settings stay
   stored; when the rows refuse them, the web app shows the report's defaults with a notice.
8. **Not audited.** Saved settings change neither data nor the application, only how one user views
   a report. They are deleted with the user or the application.

## Consequences

- Plain `report` regions are unchanged (their URLs carry no marker).
- One more request per interactive report when its page opens without view parameters.
- Saved settings can hold search text and filter values a user typed; they are visible only to that
  user through the API, and to whoever can read the platform database.
- Named saved views, sharing views with other users, column order and width, aggregates and
  highlighting are not part of this decision; they can extend the same settings document.
