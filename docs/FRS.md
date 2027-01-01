# Functional Requirements Specification

Priorities: **P0** MVP-blocking · **P1** V1 (post-MVP) · **P2** future.
Status: ✅ done · ◐ partial · ☐ not started. Status reflects `0.0.1` (WP-00).

## 1. Application management (FR-APP)

| ID | Requirement | Pri | Status |
|---|---|---|---|
| FR-APP-001 | Create application | P0 | ✅ API/CLI (Builder UI in Phase 2) |
| FR-APP-002 | Edit application properties | P0 | ◐ via new draft |
| FR-APP-003 | Application ID and slug | P0 | ✅ `application.id` + immutable slug |
| FR-APP-004 | Application versioning | P0 | ✅ revisions, checksum, diff of two revisions (E08-013) |
| FR-APP-005 | Export to YAML/JSON | P0 | ✅ |
| FR-APP-006 | Import | P0 | ✅ idempotent |
| FR-APP-007 | Clone | P1 | ☐ |
| FR-APP-008 | Environment management | P1 | ✅ one server per environment, promotion, approval for protected environments (E10-007) |
| FR-APP-009 | Lifecycle draft/published | P0 | ✅ draft → published → superseded, rollback |
| FR-APP-010 | Deployment | P0 | ✅ packages, deploy from Git, promotion and rollback (E10-006, E10-007, E10-009) |

Application structure: navigation · pages · shared components · data sources · security ·
workflows · REST APIs · settings · deployment.

## 2. Page management (FR-PAGE)

| ID | Requirement | Pri | Status |
|---|---|---|---|
| FR-PAGE-001 | Create page | P0 | ✅ metadata |
| FR-PAGE-002 | Page ID | P0 | ✅ |
| FR-PAGE-003 | Page name | P0 | ✅ |
| FR-PAGE-004 | URL/path | P0 | ✅ |
| FR-PAGE-005 | Page layout | P0 | ✅ single/two/three column |
| FR-PAGE-006 | Page access control | P0 | ✅ enforced server-side by application role (E07-006) |
| FR-PAGE-007 | Page navigation | P0 | ✅ side/top menu |
| FR-PAGE-008 | Page template | P1 | ☐ |
| FR-PAGE-009 | Responsive layout | P0 | ✅ |
| FR-PAGE-010 | Page lifecycle hooks | P1 | ☐ |

Page types: dashboard, report, form, detail, landing, blank, wizard, modal.

## 3. Components / regions (FR-COMP)

| Component | Description | Pri | Status |
|---|---|---|---|
| Container | Layout container | P0 | ✅ |
| Region | Component grouping / static text | P0 | ✅ |
| Form | Data entry | P0 | ✅ bound to a record (`?key=`), editable, validated, created/updated/deleted (E04-007/011/012, E06-008, [ADR-0013](adr/0013-page-submit-pipeline.md)) |
| Table / Report | Data display | P0 | ✅ rows with paging, sorting, search and row links to a form page (E06-009, [ADR-0014](adr/0014-runtime-data-regions-lov-status-pages.md)) |
| Interactive Report | Search/filter/sort | P0 | ✅ toolbar search, column filters, column selection and settings saved per user (E06-013, [ADR-0030](adr/0030-interactive-reports.md)) |
| Breadcrumb | Navigation | P0 | ✅ |
| Button | Action | P0 | ✅ navigate, save, submit, delete, cancel; authorized server-side on submit (E04-011). `save` and `submit` buttons behave the same; approval starts with *Submit for approval* on a workflow's form (E09-003, E09-004) |
| Alert | Notification | P0 | ✅ |
| Editable Grid | Inline editing | P1 | ✅ add, change and delete rows, one transaction, per-row validation (E06-010, ADR-0037) |
| File Upload | | P1 | ✅ local or S3/MinIO storage, content checks, size limit, virus scan hook, signed downloads (E06-015, ADR-0037) |
| Chart, KPI, Tabs, Cards, Modal | | P1 | ✅ bar, line and pie charts and KPIs from aggregate queries under row policies; cards; tabs and modals with the WAI-ARIA keyboard patterns (E06-011, E06-014, [ADR-0038](adr/0038-dashboards-layout-regions-and-themes.md)) |
| Rich Text, Calendar, Map | | P2 | ☐ |

## 4. Page items

| Item | Pri | Status | | Item | Pri | Status |
|---|---|---|---|---|---|---|
| Text | P0 | ✅ | | Radio | P1 | ☐ |
| Textarea | P0 | ✅ | | Switch | P1 | ☐ |
| Number | P0 | ✅ | | Password | P1 | ☐ |
| Date | P0 | ✅ | | File | P1 | ☐ |
| Checkbox | P0 | ✅ | | Multi-select | P1 | ☐ |
| Select | P0 | ✅ | | JSON | P2 | ☐ |
| Hidden | P0 | ✅ | | | | |
| Display only | P0 | ✅ | | | | |
| LOV | P0 | ✅ static, table and query lists, cascading lists, server search for long lists, submitted values checked (E06-012, #122, #124, ADR-0022) | | | | |

Item properties: name, label, type, source, default, required, read-only, hidden, format mask,
validation, LOV, value binding, authorization, CSS class, help text. Items are addressed in
APEX style as `P{page_number}_{NAME}` (e.g. `P10_AMOUNT`).

## 5. Data management (FR-DATA)

| ID | Requirement | Pri | Status |
|---|---|---|---|
| FR-DATA-001 | Data source definition | P0 | ✅ metadata (secret reference only) |
| FR-DATA-002 | Database connection | P0 | ✅ lazy pools per `RUSTAPEX_DB_*` secret, test-connection API (E05-011) |
| FR-DATA-003 | Table/column discovery | P0 | ✅ tables, views, columns, PKs via platform API (E05-005) |
| FR-DATA-004 | CRUD | P0 | ✅ `FormAccess` with audit; runtime create/update/delete through `POST …/page/submit` (E04-011) |
| FR-DATA-005 | SQL query source | P0 | ✅ schema 1.1, SQL validation, query builder; described on publish and run by report regions with paging, sorting and search (#123, ADR-0022) |
| FR-DATA-006 | Bind variables | P0 | ✅ `:P{page}_{ITEM}` binds from the page state, typed by the described statement, and `:APP_USER` (#123, ADR-0022) |
| FR-DATA-007 | Transaction management | P0 | ✅ adapter transactions with statement timeout (E05-008); each submit change is one transaction, audited before commit |
| FR-DATA-008/009/010 | Pagination / sorting / filtering | P0 | ✅ `ReportAccess` + `GET …/regions/{id}/rows` (allowlisted columns, bound values) |
| FR-DATA-011 | Data validation | P0 | ✅ required, min/max length, greater/less than, range, pattern (linear-time), email; enforced on submit (422 per item) and repeated in the browser (E04-012) |
| FR-DATA-012 | Optimistic locking | P1 | ✅ a page submit that would update or delete a record changed since it was opened is refused (409) and audited as `conflict` (#121, ADR-0021) |
| FR-DATA-013/014 | CSV / Excel export | P1 | ☐ |
| FR-DATA-015 | Multiple database connections | P1 | ☐ |

## 6. Dynamic actions (FR-ACT)

Declarative, event-driven behaviour without JavaScript. Events: click, change, submit, load,
before_save. Actions: show, hide, set_value, enable, disable, refresh, navigate, submit, alert,
execute_query, plugin. **Status:** schema + reference validation ✅; execution ✅ (E04-013, #49,
ADR-0021): the browser runs the actions and the server repeats the state rules on submit, so a
hidden or disabled item cannot be submitted and `set_value` results are applied on the server.
Publish refuses steps the runtime cannot run for an event; `execute_query` is not supported,
because a report reads its query again on page load, after a filter is applied, or on `refresh`
(ADR-0022). A `plugin` step (schema 1.7, E12-001, #69,
[ADR-0039](adr/0039-action-plugins-over-http.md)) calls an installed action plugin after a
successful submit, with the inputs the step binds or sets; the plugin receives only what its granted
permissions allow, and publish refuses a step the server could not run.

| Event | Steps it may run | Where |
|---|---|---|
| `change`, `load` | show, hide, enable, disable, set_value, alert | browser, repeated on the server for show/hide/enable/disable/set_value |
| `click` | alert, navigate, submit, refresh | browser |
| `submit` | set_value, plugin | server, on submit; plugin steps after the save, through the job queue |
| `before_save` | set_value | server, on submit |

```yaml
actions:
  - id: finance_threshold
    event: change
    target: amount
    condition: { operator: greater_than, value: 10000000 }
    execute:
      - { type: show, target: finance_approval }
      - { type: set_value, target: approval_level, value: FINANCE }
```

## 7. Validation

Types: required, min/max length, greater/less than, range, pattern, email (schema 1.0); unique,
SQL-based, custom server-side, cross-field and business rules follow. **Status:** declared and
reference-checked ✅, enforced on submit ✅ and repeated in the browser ✅ (E04-012); list membership
for select/LOV items ✅ (E06-012).

## 8. Authentication & authorization (FR-SEC)

Authentication MVP: local username/password, Argon2id hashing, session management, logout, expiry.
Authorization: RBAC at application, page, component and API level; row-level policies (P1).
Default roles: ADMIN, DEVELOPER, APP_USER, APPROVER, AUDITOR.

**Status:** platform users, Argon2id hashing and server-side sessions ✅ (E07-001/002/004: `rustapex user …`,
one-time bootstrap admin, `GET /api/v1/auth/session`, `POST /api/v1/auth/logout`); sign-in
(`POST /api/v1/auth/login`, web `/login` with redirect back), CSRF tokens, sign-in throttling, global
rate limit and security-event audit ✅ (E07-003/007/008/011). RBAC ✅ (E07-005/006/010,
[ADR-0012](adr/0012-rbac-and-personal-api-tokens.md)): platform roles ADMIN, DEVELOPER, AUDITOR on
the platform API and Builder; application roles (APP_USER, APPROVER, … as declared in metadata)
assigned per user and enforced on pages, regions, items and buttons; personal API tokens replace the
interim admin token, and the Builder uses sign-in instead of Basic auth. Buttons, items and their
regions are checked again on page submit (E04-011, [ADR-0013](adr/0013-page-submit-pipeline.md)):
changing an item the user may not change is refused and audited. Row-level policies ✅ (E07-012,
[ADR-0029](adr/0029-row-policies.md)): `row_policies` in the metadata limit a table's rows by user
attributes (e.g. `department`, set by an administrator) or user name, for reading and writing, in
reports, forms, lists of values, SQL sources and workflow actions; roles may bypass a policy, and a
user without a value sees no rows. Since schema 1.9 (E07-015, [ADR-0047](adr/0047-read-and-write-row-policies.md)) a
policy may limit only reading or only writing (`applies_to`), and conditions take `in`, `not_in`,
`is_null` or `is_not_null` and fixed values: a user may read rows they cannot change, and a write
outside the write policies is refused with 403 and audited as `row_denied`. The Builder's **Security** tab
edits policies and attribute names in the draft and sets users' values.

## 9. Workflow (FR-WF)

Submit, approve, reject, return, cancel; sequential and conditional approval; assignment;
delegation and SLA (P1). **Status:** workflow metadata ✅ (E09-001: schema 1.2 `workflows`, approval
and terminal steps, role/user/column assignees, conditional routes with a default, publish refuses
unknown, unreachable and looping steps; [ADR-0023](adr/0023-workflow-metadata.md)); state engine ✅
(E09-002: instances, tasks and an append-only trail; submit, approve, reject, return and cancel as
locked, idempotent transactions; concurrent decisions applied once; conditional routes on the
submitted row; status column kept in step; definitions pinned per instance; subjects checked
against the catalogue on publish; [ADR-0024](adr/0024-workflow-engine.md)); task assignment and
inbox ✅ (E09-003: tasks assigned by role, named users or a user-name column of the record; runtime
`/apps/{slug}/inbox` lists only the viewer's open tasks with the record as submitted and approve,
reject and return; deciding someone else's task is refused with 403; submit endpoint); actions and
audit ✅ (E09-004: submit and cancel from the record's form page with a comment, approve, reject and
return from the inbox; every transition writes an `audit_logs` entry `workflow_<action>` with the
actor, comment, steps, new status, IP and request ID in the same transaction; replays and refused
actions write none); conditional routing and sequential approval ✅ (E09-006: route conditions read
the row as submitted, so later edits do not change the route; the Purchase Request demo needs
department approval and, above Rp 50,000,000, finance review after it — exactly 50,000,000 needs
department approval only; a later step's approver cannot act before the earlier step is decided;
browser test `12-conditional-routing`); approval history ✅ (E09-007: `workflow_history` region
shows actor, action, time, steps and comment of every round of the open record, oldest first;
same access as the record's form plus the region's own authorization); delegation and SLA ✅
(E09-009: step `sla` due dates, overdue marking and escalation to a role or users by a sweep that
handles each task once across replicas; self-service delegation windows in the inbox — the
delegate sees and decides the delegator's tasks on their behalf, recorded in trail and audit; not
transitive, no overlap, never for one's own request; [ADR-0025](adr/0025-workflow-sla-delegation.md)).

## 10. REST APIs (FR-API)

Generated CRUD API, custom APIs, OpenAPI, authentication, authorization; rate limiting, webhooks and
versioning (P1). **Status:** platform and runtime APIs ✅; generated CRUD API with OpenAPI ✅
(E11-001, ADR-0031: resources declared in metadata schema 1.4, bearer token with `data:api` or
session, application roles and row policies, audited writes, OpenAPI 3.1 per application at
`/api/v1/rest/{app}/openapi.json`); custom endpoints ✅ (E11-002, ADR-0032: read-only queries
with typed parameters bound by name, versioned as `/v{n}/{name}`, deprecation, in the OpenAPI
document); writing and process endpoints ✅ (E11-007, ADR-0048: `post`, `put`, `delete` writing one
record or submitting or cancelling an approval, with roles, validations, row policies and audit like
a form submit). Background jobs ✅
(E11-004, ADR-0026). A PostgreSQL queue claimed with `skip locked` under a lease runs each job
exactly once across replicas while workers are up. It retries with exponential backoff and ends
failing jobs as `dead` (audited). Schedules enqueue one job per slot. The `job_events` trail is
readable at `GET /api/v1/jobs`. Workflow escalation runs as a scheduled job.
Email notifications ✅ (E11-005, ADR-0027). New and escalated workflow tasks enqueue an approval-request
job in the task's transaction. It sends plain text over SMTP to the task's users, its role's
holders and their delegates, and records each recipient once (`notification_deliveries`).
Webhooks and outbound HTTP ✅ (E11-003, ADR-0028). Administrators (`webhooks:manage`) register
per application a URL and the workflow events it receives (submitted, approved, rejected,
returned, cancelled, escalated). Each event is delivered through the job queue with a Standard
Webhooks signature (HMAC-SHA256), retried with backoff, and recorded in `webhook_deliveries`;
payloads carry workflow facts, never record data. Outbound requests accept https only, refuse
loopback, private, link-local (169.254.169.254) and other non-public addresses as literals and
after DNS, follow no redirects and time out; an optional host allowlist narrows them further.
Webhook retention and rate limits ✅ (E11-008, ADR-0050). A daily job deletes finished deliveries
after `RUSTAPEX_WEBHOOK_RETENTION_DAYS` (default 30); pending or retrying ones stay. Each webhook
receives at most its `rate_limit_per_minute` (1–600, default 60); a delivery over it waits for its
slot, without using an attempt, and is never dropped.

## 11. Audit

Must record: login, logout, application access, create, update, delete, approval, security events,
deployment, metadata modification. Data: user, timestamp, application, page, action, entity, record
ID, old values, new values, IP address, correlation ID. **Status:** metadata modification,
publish, rollback and archive audited with actor, IP and request ID in an append-only table ✅;
workflow submit, approve, reject, return and cancel audited with actor, comment and record key ✅
(E09-004); every background job transition in `job_events` and dead jobs in `audit_logs` ✅
(E11-004). Audit viewer ✅ (E07-013): the Builder's **Audit trail** page and
`GET /api/v1/audit` list the trail newest first for `audit:read` (ADMIN, AUDITOR), filtered by
application, user, action, object type and date (UTC days), 50 per page with a cursor; old and
new values are shown as text. **Export CSV** (`GET /api/v1/audit/export`) returns the filtered
rows, at most 10,000, with formula-like cells neutralised, and is audited as `audit_exported`.
DEVELOPER and application users get `403`.

## Non-functional requirements

| ID | Requirement | Target | Status |
|---|---|---|---|
| NFR-001 | Runtime performance | p95 < 300 ms excluding DB workload | ✅ measured (E01-010, [BENCHMARKS](BENCHMARKS.md)): metadata requests p95 ≈ 10 ms at 100 concurrent users over 100 apps × 100 pages; enforced in CI by a k6 smoke run, full run per release |
| NFR-002 | Metadata load | Cache application definitions | ✅ per-replica cache, notified on publish, TTL-bounded; benchmark in CI (E04-010, ADR-0016) |
| NFR-003 | Availability | 99.9 % deployment target | ☐ |
| NFR-004 | Security | OWASP ASVS-oriented controls | ◐ |
| NFR-005 | Encryption | TLS + encrypted secrets | ◐ secrets by reference |
| NFR-006 | Scalability | Horizontal replicas | ✅ stateless server |
| NFR-007 | Portability | Docker | ✅ |
| NFR-008 | Database support | PostgreSQL MVP | ✅ |
| NFR-009 | Oracle support | Adapter, future release | ◐ read-only datasources: reports, charts, KPIs, cards and lists of values (E05-010, ADR-0041, schema 1.8) |
| NFR-010 | Observability | Logs, metrics, tracing | ✅ structured logs, request IDs; Prometheus metrics on an internal port (latency per route template, pool, cache); OpenTelemetry traces over OTLP/HTTP with `traceparent`; Grafana dashboard (E02-007, ADR-0036) |
| NFR-011 | Testability | Unit, integration, E2E | ◐ unit + integration + compose smoke |
| NFR-012 | Accessibility | WCAG 2.1 AA | ◐ semantic markup |
| NFR-013 | API documentation | OpenAPI | ✅ OpenAPI 3.1 per application REST API (E11-001); platform and runtime API at `/api/v1/openapi.json` and `docs/api/openapi.json`, built from the handlers, checked complete in CI (E11-006, ADR-0036) |
| NFR-014 | Metadata portability | YAML/JSON | ✅ |
| NFR-015 | Upgradeability | Versioned metadata migrations | ✅ migration chain 1.0 → 1.4 with golden tests, `rustapex app migrate` (E03-010) |

Performance targets must be measured with benchmarks, not claimed.

## Product backlog

| Epic | Scope | WP-00 status |
|---|---|---|
| E01 Repository & DevOps | monorepo, Rust + Next.js workspaces, Compose, CI, security scanning, browser E2E tests (P0); release pipeline, SBOM (P1) | ✅ P0 done; Playwright suite in the compose job (E01-009); release pipeline with multi-arch images, CLI binaries, CycloneDX SBOMs and keyless signatures (E01-007/008, [ADR-0035](adr/0035-release-pipeline-and-helm-chart.md)); Helm chart installed on kind in CI (E01-011); k6 performance benchmark (E01-010) |
| E02 Platform core | config, shared errors, UUID identity, logging/tracing, health, readiness (P0); metrics (P1) | ✅ P0 done; metrics and trace export (E02-007); application jobs on a schedule or queued by an endpoint, and dead jobs queued again with `jobs:manage` from the API, the CLI and the Builder's Jobs screen (E02-008, [ADR-0049](adr/0049-application-jobs.md)) |
| E03 Metadata | app/page/region/component/item/action schemas, validation, versioning, YAML import/export (P0); schema migration (P1) | ✅ P0 done; schema migration chain and `rustapex app migrate` ✅ (E03-010) |
| E04 Runtime | app/page resolver, routing, layout + region renderer, component registry, navigation, error pages (P0); item binding (P0, Phase 1); cache (P1) | ◐ item binding, validation and submit pipeline ✅ (E04-007/011/012); status pages 401/403/404/5xx with request id ✅ (E04-009); metadata cache ✅ (E04-010); Purchase Request reference app ✅ (E04-014) |
| E05 Database | adapter trait, PostgreSQL adapter, pool, datasources (E05-011), typed query binding (E05-004), transactions (E05-008), schema discovery (E05-005), identifier quoting + catalogue verification (E05-009), CRUD engine (E05-006), paging/sorting/filtering (E05-007) ✅; read-only Oracle datasources for reports, charts, KPIs, cards and lists of values (E05-010, ADR-0041, schema 1.8) ◐ | ◐ |
| E06 Components | container, text/number/date/select/checkbox items, button, form, report (P0); interactive grid, charts (P1) | ◐ P0 forms, reports and table LOVs with data ✅ (E06-008/009/012); interactive report ✅ (E06-013); editable grid ✅ (E06-010), file items ✅ (E06-015); charts and KPIs ✅ (E06-011), cards, tabs and modals ✅ (E06-014, [ADR-0038](adr/0038-dashboards-layout-regions-and-themes.md)); other P1 ☐ |
| E07 Security | users, Argon2id, login/logout, sessions, RBAC, page authorization, CSRF, audit (P0); rate limiting (P1) | ✅ users, passwords, sessions, login, CSRF, security audit, rate limiting, RBAC, object authorization, API tokens |
| E08 Builder | app list ✅, app creation, page list, palette, canvas, tree, inspector, drag/drop, preview, save/publish (P0); undo/redo (P1) | ✅ app creation (E08-002), page list and page/menu management (E08-003), publish with confirmation, rollback, version history and read-only Metadata tab (E08-010) ✅, edits guarded by `If-Match` (ADR-0017); Page Designer palette from the schema enums (E08-004), canvas on the runtime renderer with selection (E08-005) and component tree with move/remove (E08-006) ✅ (ADR-0018); schema-driven property inspector with discovery pickers (E08-007), drag/drop with drop constraints and keyboard alternative (E08-008), draft preview at desktop/tablet/mobile width for `apps:read` roles only (E08-009) ✅ (ADR-0019); undo/redo with keyboard shortcuts (E08-011), CRUD pages generated from a table in the Builder and `rustapex app generate` (E08-012), structural and YAML diff of two revisions (E08-013) ✅ (ADR-0020); moving items and buttons between regions and renaming region, item and button ids with their references (#130), inspector row editors for report sort, query builder sources and dynamic action steps (#131) ✅ (ADR-0039); draft preview with data, read as the viewer would and never written (#132), undo/redo for the page list and menu (#133), master-detail pages from the generator (#134; composite keys still refused, forms open one key column) ✅ (ADR-0040); regions generated from a prompt in the Page Designer, previewed as a diff before they are saved (E08-014) ✅ (ADR-0043); Security tab for row policies, user attribute names and values (E07-015) ✅ (ADR-0047) |
| E09 Workflow | metadata, state engine, assignment, approve/reject, conditional routing, history (P1); designer (P2) | ◐ metadata, state engine, assignment and inbox ✅ |
| E10 CLI & Deployment | init, validate, export, import, publish (P0 ✅, `init` E10-001); package, promotion, rollback (P1, rollback ✅) | ◐ P0 done; deployment packages with data-model migrations and seed scripts, `rustapex app package` / `deploy` ✅ (E10-006, ADR-0033); environments, promotion and approval for production ✅ (E10-007), Git workflow template and sample ✅ (E10-009, ADR-0034) |
| E13 AI & Migration | AI metadata generation, drafts only (P1); APEX export analyzer, importer, migration report (P1) | ✅ AI drafts of new and changed applications through the API and `rustapex app ai`, validated and corrected against schema, semantic and catalogue issues, guarded, saved only as drafts, audited, behind `ai:generate` (E13-001 part 1, [ADR-0042](adr/0042-ai-drafts.md)); Builder "Generate with AI" dialog with a diff against the draft and approval before saving, and region generation in the Page Designer limited to the page (E13-001 part 2, E08-014, [ADR-0043](adr/0043-ai-review-in-the-builder.md)); APEX export analyzer with a migration report in five categories, `rustapex apex analyze` (E13-002, [ADR-0044](adr/0044-apex-export-analyzer.md), [APEX-MIGRATION.md](APEX-MIGRATION.md)); APEX importer to a draft that always validates, SQL rewritten to binds, queries on an Oracle datasource, `rustapex apex import` (E13-003, [ADR-0045](adr/0045-apex-importer.md)); versioned JSON contract of the migration report for APEX2NEXT with a JSON Schema, a generated example and `rustapex apex check` (E13-004, [ADR-0046](adr/0046-migration-report-contract.md)) |
| E12 Plugins & Extensibility | plugin manifest, permissions, HTTP/webhook action plugins (P1); WASM plugins (P2) | ◐ action plugins over signed HTTP with a manifest, granted permissions and `rustapex plugin` ✅ (E12-001, [ADR-0039](adr/0039-action-plugins-over-http.md)); themes ✅ (E12-002, ADR-0038) |

## MVP acceptance criteria (Definition of Done for 0.5)

| ID | Scenario | WP-00 coverage |
|---|---|---|
| AC-01 | Developer creates an application: unique ID and slug, stored, reopenable, valid, ≥ 1 page | ✅ via API/CLI (`pages` minItems 1) and the Builder (E08-002, Playwright `05-builder`) |
| AC-02 | Page Designer: add text item, appears on canvas and tree, editable, persists after reload | ✅ add from the palette or by drag and drop, canvas, tree, reload (Playwright `06-page-designer`, `07-inspector-dnd-preview`); label edited in the inspector persists after reload (`07-inspector-dnd-preview`) |
| AC-03 | CRUD on PostgreSQL with validation, transaction and audit | ✅ runtime forms (E04-007/011/012); Purchase Request demo in the browser (E04-014, E01-009) |
| AC-04 | Report with pagination, sorting, filtering, authorization | ✅ runtime reports (E06-009); no rows for unauthorized viewers; Purchase Request demo in the browser |
| AC-05 | Authentication: redirect to login, session, permission-based access, logout invalidates | ✅ redirect, session, logout (E07-003/004); role-based access (E07-005/006); Playwright sign-in/sign-out tests (E01-009) |
| AC-06 | Export/import: readable, version-controllable, equivalent on import, IDs consistent, validated first | ✅ (checksum-equal round trip) |
| AC-07 | Publish: immutable published version, runtime uses it, drafts do not affect runtime, rollback | ✅ (DB-enforced immutability) |
| AC-08 | Direct API call without permission is rejected and audited | ✅ rejected + `access_denied` audit with the user (E07-011, E07-006); Purchase Request API test |
| AC-09 | Docker Compose: runtime + DB start, migrations run, health passes, builder accessible, sample opens | ✅ CI smoke test; Purchase Request demo set up and tested in the browser in the same job |
| AC-10 | CI: fmt, clippy, Rust tests, frontend lint, typecheck, build, integration tests, security checks | ✅ |
