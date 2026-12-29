# Roadmap

Milestones are defined by **capability**, not feature count. Each phase has acceptance criteria
that must pass in CI before the next phase starts. Epic and story IDs (E01…E10) refer to the
backlog in [`docs/FRS.md`](docs/FRS.md#product-backlog).

| Release | Meaning |
|---|---|
| 0.0.1 | Hello Application — WP-00 foundation ✅ |
| 0.1.0 | Architecture prototype (folded into 0.2.0) |
| 0.2.0 | Runtime alpha (Phase 1) ✅ |
| 0.3.0 | Builder alpha (Phase 2) ✅ |
| 0.4.0 | Enterprise essentials (Phase 3) ✅ |
| 0.5.0 | Feature-complete MVP |
| 0.8.0 | Beta |
| 1.0.0 | Stable platform |

## Phase 0 — Foundation & Architecture (WP-00) ✅ `0.0.1`

Target: architecture validated and repository ready.

- [x] Product vision, FRS, architecture, ADRs, security baseline, contributor guide
- [x] Rust Cargo workspace (core, metadata, db, db-postgres, server, cli)
- [x] Next.js workspace (`apps/web`: Builder dashboard + Runtime UI)
- [x] Metadata schema v1 (JSON Schema) + semantic validation + TypeScript types generated from it
- [x] PostgreSQL platform schema + migrations (immutable versions, append-only audit)
- [x] `rustapex-server` with `/health`, `/ready`, application metadata API, runtime API
- [x] Draft / publish / rollback lifecycle, idempotent import, YAML/JSON export
- [x] Metadata-driven rendering via an allowlisted component registry
- [x] Docker Compose stack with health checks, migrations at start-up and sample seed
- [x] GitHub Actions: fmt, clippy, tests against PostgreSQL, web lint/typecheck/test/build,
      cargo-deny, npm audit, Docker Compose end-to-end smoke test

Milestone demo — **RustAPEX 0.0.1 “Hello Application”**: Rust server running, PostgreSQL connected,
application metadata stored, browser opens `/apps/hello`, the page is rendered from metadata with
no hardcoded application page, Docker Compose runs on a laptop/server, CI green.

> Deviation from the original blueprint: *user login* moved from the 0.0.1 demo to Phase 1 (E07),
> where it belongs with sessions and RBAC. Until then the platform API used an admin bearer token and
> the Builder HTTP Basic auth ([ADR-0009](docs/adr/0009-interim-admin-authentication.md)), replaced
> in Phase 1 by sign-in, roles and personal API tokens ([ADR-0012](docs/adr/0012-rbac-and-personal-api-tokens.md)).

## Phase 1 — Runtime MVP ✅ `0.2.0`

Target: build and run basic metadata-driven applications with real data.

Application/page management · container/region · form · report · items · CRUD · PostgreSQL adapter
(query/execute/transactions, typed binds, SQL validation) · authentication (local users, Argon2id,
sessions, CSRF) · authorization (RBAC: application, page, component, API) · navigation ·
validations · metadata export/import · runtime metadata cache.

Acceptance: user can create an application, define a page, create a form and a report from a table,
the application runs dynamically, export/import works, CRUD authorization is verified.

Delivered in 0.2.0 (milestone closed with 40 issues). The acceptance criteria are covered by the
Purchase Request reference application (`examples/purchase-request`), its API acceptance test and
the Playwright browser tests in CI. Carried forward:

- dynamic actions (#49), approval workflow (#42–#48), row-level access (#55) and per-column report
  filters (#50) are Phase 3; `save` and `submit` stay identical until the workflow engine exists;
- optimistic locking (#121), cascading LOVs (#122), runtime execution of query sources (#123,
  ADR-0015) and SQL-query LOVs (#124) are follow-up issues in Phase 3.

## Phase 2 — Visual Builder MVP ✅ `0.3.0`

Target: build an application without editing YAML by hand.

Component palette · canvas · drag/drop · component tree · property inspector · preview ·
save/publish metadata · basic responsive design. See [`docs/PAGE-DESIGNER.md`](docs/PAGE-DESIGNER.md).

Acceptance: drag a component to the canvas, edit properties, preview, save, reload and restore,
publish.

Delivered in 0.3.0 (milestone closed with 16 issues): application creation, page and menu
management, Page Designer with palette, canvas, component tree, schema-driven inspector, drag and
drop with a keyboard alternative, draft preview at three widths, undo/redo with shortcuts, CRUD
pages generated from a table, revision diff, and publish/rollback from the Builder (ADR-0017 to
ADR-0020). The acceptance criteria are covered by the Playwright tests `05-builder` to
`08-generator-undo-diff` in CI. Carried forward to Phase 3:

- stricter publish checks for report sort columns and time zones (#129);
- moving components between regions and renaming ids (#130), inspector editors for report sort,
  query builder sources and dynamic action steps (#131), draft preview with data (#132), undo for
  the page list and menu (#133), and composite keys and master-detail in the CRUD generator (#134);
- theme choices beyond `default` arrive with theme definitions (#70), AI component generation
  stays in the backlog (#81).

## Phase 3 — Enterprise Essentials ✅ `0.4.0`

RBAC hardening · audit viewer · workflow engine (sequential + conditional approval) ·
interactive report · dynamic actions · REST API with OpenAPI · background jobs · notifications.

Acceptance: approval workflow runs end-to-end, audit is generated, permissions are tested, OpenAPI
is published, dynamic actions execute.

Plan (milestone `0.4.0 — Phase 3: Enterprise Essentials`), one pull request per session:

| Session | Issues | Scope |
| --- | --- | --- |
| 14 | #49, #121, #129 | dynamic actions run in the browser and are re-checked on submit (ADR-0021); optimistic locking (409); stricter publish checks |
| 15 | #123, #124, #122 | query sources described on publish and run by reports, binds from the page state and `:APP_USER`, filter regions; query LOVs; cascading LOVs (ADR-0022) |
| 16 | #55, #50, #56 | row-level access policies; interactive report features; audit viewer |
| 17 | #42, #43, #44 | workflow metadata, state engine, task inbox |
| 18 | #45, #46, #47 | approve/reject/return/cancel; conditional routing and sequential approval; approval history |
| 19 | #60, #61, #48 | background jobs; email notifications; delegation and SLA |
| 20 | #57, #58, #59 | generated CRUD REST API with OpenAPI; custom REST APIs; webhooks with SSRF protection |

Decisions taken when planning (Dec 12, 2026):

- approval conditions are structured JSON (`all` / `any` groups over item comparisons), the same
  shape as dynamic action conditions and query-builder filters; an expression language (CEL) only
  if that proves too narrow;
- background jobs run in the same binary: in-process by default, or in a separate
  `rustapex worker` process; the queue is a PostgreSQL table read with `FOR UPDATE SKIP LOCKED`;
  Mailpit receives mail in development and CI;
- publish keeps failing when an application datasource cannot be reached; application datasources
  are PostgreSQL only until the Oracle adapter (#73, Phase 5).

Editable grid, charts and KPIs, tabs/cards/modals and file upload (#51 to #54) and the Builder
follow-ups #130 to #134 moved to Phase 4.

Delivered in 0.4.0 (milestone closed with 36 issues): dynamic actions and optimistic locking,
query sources at runtime with query and cascading LOVs, the workflow engine (metadata, state
engine, task inbox, approve/reject/return/cancel, conditional and sequential routing, approval
history, delegation and SLA), background jobs, approval emails, webhooks with SSRF protection,
the audit viewer, row policies, interactive reports, and the REST API with generated resources,
custom versioned endpoints and an OpenAPI 3.1 document per application (ADR-0021 to ADR-0032).
The acceptance criteria are covered by tests that run in CI:

| Criterion | Covered by |
| --- | --- |
| Approval workflow runs end-to-end | Playwright `11-approval` to `15-email-notification`; `rustapex-workflow` engine tests and server `workflow_inbox` tests |
| Audit is generated | Playwright `16-audit-viewer`; audit assertions in the server tests (data, workflow, denials, tokens) |
| Permissions are tested | Playwright `04-roles`, `17-row-policies`, `19-rest-api`; server `rbac`, `row_policies`, `rest_api` tests |
| OpenAPI is published | `GET /api/v1/rest/{app}/openapi.json`, validated against the OpenAPI 3.1 JSON Schema in `rest_api` tests; Playwright `19-rest-api` |
| Dynamic actions execute | Playwright `09-dynamic-actions`; server `submit` tests re-check them on submit |

Carried forward:

- an OpenAPI document for the platform API (NFR-013 covers application REST APIs only);
- writing and process endpoints (ADR-0032), application-defined jobs and re-enqueueing dead jobs
  (ADR-0026), separate read and write row policies with a Builder screen (ADR-0029), webhook
  retention and rate limits (ADR-0028).

## Phase 4 — Developer Ecosystem

CLI completeness · Git-based metadata workflow · CI deployment · application packaging · plugins
(HTTP/webhook first, WASM later) · themes · multiple environments · test automation. Carried in
from Phase 3: editable grid (#51), charts and KPI regions (#52), tabs, cards and modals (#53), file
upload and storage (#54), and the Builder follow-ups #130 to #134.

Acceptance: an application deploys from Git, CI validates metadata, QA and production support
versioned deployment, rollback works.

## Phase 5 — AI & Migration

AI application/page generation (schema- and security-validated) · Oracle adapter (POC first) ·
APEX metadata analysis and importer · migration assistant (with PANDAWA / APEX2NEXT).

Acceptance: AI generates valid metadata, APEX import produces a migration report, Oracle connection
works, migration defects are categorised.

## MVP scope guard (release 0.5)

Install with Docker Compose · login · create application · create page · drag/drop component ·
configure datasource · generate form · generate report · CRUD on PostgreSQL · validation · RBAC ·
publish · export/import · automated E2E test. **Do not widen this list before 0.5.**
