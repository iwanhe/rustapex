# ADR-0014: Report and form data, table LOVs and runtime status codes

- Status: Accepted
- Date: 2026-12-11

## Context

After ADR-0013 a form could save a record, but the runtime still lacked what a user needs to
work with data (E06-008, E06-009, E06-012) and answered errors with the wrong HTTP status
(E04-009):

1. Report regions showed column headers only. Users need rows, paging, sorting, a simple search
   and a way to open a row in its form.
2. `lov: {datasource, table, value_column, label_column}` was declared and checked at publish,
   but never loaded. Lists can be long (thousands of rows), so they cannot all be sent, and a
   value posted from a select is only as trustworthy as the server's check of it.
3. Runtime pages stream (Cache Components). Once the shell is sent the status is 200, so a
   missing app rendered a not-found UI with 200 and an anonymous visitor of a protected app was
   redirected from inside the stream. Next.js only lets a request-time status be set before
   rendering, in the proxy, and `NextResponse.rewrite(…, { status })` does not carry the status
   for app routes (checked in Next.js 16.4 `resolve-routes`), so the proxy has to answer itself.

## Decision

1. **Report rows.** `GET …/regions/{id}/rows` gains `q` (case-insensitive literal search across
   the region's returned columns, `ILIKE … ESCAPE`, at most 200 characters, `%` and `_` are
   literal) and, for regions with a `row_link`, `keys` (each row's single-column primary key as
   text; the key column is selected but never returned as a column). The web app keeps each
   report's state in the page URL as `{region}_page`, `{region}_sort` and `{region}_q`, so state
   survives reloads, can be shared and several reports on one page do not interfere. The server
   checks every value again (allowlisted sort columns, bounds); the web app drops malformed
   values before calling.
2. **Row links.** A report region may declare `row_link: {page, label?}`. Publish checks that only
   report regions have one, that the page exists and that it has a form region with a source.
   The web app links each row to that page with `?key=`; opening the form binds the record
   through the page state endpoint (ADR-0013), which still checks page authorization and that
   the record exists.
3. **Table LOVs** (`rustapex_data::LovAccess`): `select value, label::text … where value is not
   null [and label::text ilike $1 escape '\'] order by label, value limit $n` with static SQL and
   quoted catalogue identifiers only (ADR-0008). Pages hold at most 500 entries (100 by default)
   and say `has_more`.
   - `GET …/page/state` answers `lovs: {P2_ITEM: {entries, has_more}}` for the visible table-LOV
     items, plus the current value's entry when it is not on the first page, so the form shows
     its label. Lists are loaded once per request (a per-request cache shared by items with the
     same list).
   - `GET …/page/lov?path&item&search&limit` searches one item's list. The item is named by its
     qualified name; page and item authorization apply as for the page (401/403/404). Static
     lists are searched too, so the client needs one code path.
   - **Submit refuses values that are not in the list** (422, validation `lov`, message
     "{label} harus dipilih dari daftar." / "must be a value from the list."), for table and
     static lists, after the item's other rules. A table value is checked with a parameterised
     lookup on the value column, so the check is exact whatever the list's size.
4. **Status codes before streaming.** The web app's proxy (`apps/web/src/proxy.ts`) checks every
   runtime document request (GET/HEAD; not client navigations, prefetches or Server Actions)
   with `GET /api/v1/runtime/apps/{slug}/access?path=…`, which runs the same app/page lookup and
   authorization as the page endpoint and answers 204, 401, 403 or 404. The proxy answers
   401/403/404 and server errors (500, or 503 when the server cannot be reached within five
   seconds) with a small self-contained HTML page: escaped text only, `no-store`, a CSP that
   allows no scripts, the request id, and for 401 a sign-in link and a refresh to
   `/login?next=…`. Authorization stays on the Rust server; the proxy only reads its answer and
   forwards only our session cookie.
5. **One request id.** The proxy takes a UUID `x-request-id` from the request or makes one, passes
   it to the Rust server (which keeps an incoming id) and to the page render, and returns it on
   the response. Error pages and in-page error panels show it, so a user's report can be matched
   with the server logs.

## Consequences

- Every runtime document load makes one extra, cheap call to the Rust server. Client-side
  navigations do not, so their errors are shown by the page itself (200, as before).
- A row link opens records by primary key in the URL. That is not a secret: the form's page
  state check decides whether the viewer may open it, as for a typed URL.
- A table LOV costs one indexed lookup per listed item on submit. Lists whose label column is
  not indexed are searched with a sequential scan; large lists should index the label.
- Values that left the list since a record was saved (a department that was deleted) can no
  longer be saved unchanged; the user has to pick a current value. That matches APEX.
- Not covered yet: cascading LOVs (a list filtered by another item), LOVs over SQL queries,
  multi-column search syntax and per-column filters in the UI (the rows endpoint already has
  `filter=`).
