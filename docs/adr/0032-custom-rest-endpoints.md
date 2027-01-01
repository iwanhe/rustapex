# ADR-0032: Custom REST endpoints are versioned queries with bound parameters

- Status: Accepted
- Date: 2026-12-29

## Context

E11-002 (#58) asks for declarative custom endpoints mapped to queries or processes, with a schema
and versioning, documented in OpenAPI. Generated resources (ADR-0031) expose one table each; callers
also need aggregates, joins and filtered views, which query sources (ADR-0022) already describe for
reports, with row policies applied by rewriting (ADR-0029).

## Decision

1. **An endpoint is a read-only query.** `rest_api.endpoints` (schema 1.4) declares `name`,
   `version`, a query `source` (SQL or query builder, as for reports), `parameters` and
   `authorization`. Processes (workflow actions, jobs) are not endpoints yet.
2. **Versions live in the path.** `GET /api/v1/rest/{app}/v{version}/{name}`. Several versions of
   one name are published side by side; `deprecated: true` keeps a version running, marks it in the
   OpenAPI document and adds the response header `Deprecation: true`. Resource names may not look
   like a version (`v1`, `v2`), so the two kinds of path never meet.
3. **Parameters are bound by name.** A parameter `customer` is `:customer` in the statement (any
   case) or `bind: customer` in a query-builder filter; `:APP_USER` is the caller. Values come from
   the query string, are checked against the declared type (`string`, `integer`, `number`,
   `boolean`, `date`), coerced to the database's type of the placeholder and always bound
   (ADR-0008). An empty value is "not given" and binds `null`; a `required` parameter must be given.
   A parameter may not take a list parameter's name (`page`, `page_size`, `sort`, `filter`, `q`,
   `columns`, `total`) or `app_user`, and any other unknown query-string name is refused.
4. **Rows like a report.** The rest of the query string pages, sorts, filters and searches the rows
   through `ReportAccess::for_query`, as for report regions over a query.
5. **Same checks as everything else.** A caller (token with `data:api`, or session), one of the
   endpoint's roles, row policies rewritten into the statement, `access_denied` audit. Publish checks
   the binds, renders and describes the query (also as a limited viewer), and refuses output columns
   a report could not use.
6. **OpenAPI.** Each version is one `GET` operation with its parameters (types and `required`), the
   list parameters, and a row schema from the described output columns (nullable, since the database
   does not say).

## Consequences

- The binder learned a second scope: query rendering takes a resolver, so page items and endpoint
  parameters share one implementation (`render_query_with`).
- Endpoints never write. Writing endpoints and process endpoints came with schema 1.10
  ([ADR-0048](0048-writing-and-process-endpoints.md)).
