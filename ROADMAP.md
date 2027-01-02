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
| 0.5.0 | Developer ecosystem, feature-complete MVP (Phase 4) ✅ |
| 0.6.0 | AI & migration (Phase 5) ✅ |
| 0.7.0 | Security, integration & jobs (items carried forward from Phase 3) ✅ |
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

- an OpenAPI document for the platform API (NFR-013 covers application REST APIs only; #162);
- writing and process endpoints (ADR-0032, #163; done in schema 1.10, ADR-0048), application-defined
  jobs and re-enqueueing dead jobs (ADR-0026, #164; jobs, the `enqueue` endpoint process and
  `jobs:manage` done in schema 1.11, ADR-0049), separate read and write row policies with a Builder screen (ADR-0029,
  #165 done: read and write policies and operators in schema 1.9, ADR-0047, and the Builder's
  Security tab), webhook retention and rate limits (ADR-0028, #166; done: delivery retention and
  per-webhook rate limits with deferred delivery, ADR-0050).

## Phase 4 — Developer Ecosystem ✅ `0.5.0`

CLI completeness · Git-based metadata workflow · CI deployment · application packaging · plugins
(HTTP/webhook first, WASM later) · themes · multiple environments · test automation. Carried in
from Phase 3: editable grid (#51), charts and KPI regions (#52), tabs, cards and modals (#53), file
upload and storage (#54), and the Builder follow-ups #130 to #134.

Acceptance: an application deploys from Git, CI validates metadata, QA and production support
versioned deployment, rollback works. The sample repository of Session 22 covers all four in CI.

Plan (milestone `0.5.0 — Phase 4: Developer Ecosystem`), one pull request per session:

| Session | Issues | Scope |
| --- | --- | --- |
| 21 | #65, #66 | metadata schema migration chain and `rustapex app migrate`; deployment package (manifest, checksum, application data-model migrations, seed data) with `rustapex app package` and `rustapex app deploy` |
| 22 | #67, #68 | environment registry, promotion DEV → QA → UAT → PROD with an approval gate for production, rollback; reusable Git workflow and a sample repository that deploys from Git |
| 23 | #62, #63, #72 | release pipeline (GHCR images, CLI binaries, GitHub releases from the changelog); SBOM and signed artifacts; Helm chart installed on kind in CI |
| 24 | #64, #71, #162 | metrics and tracing; performance benchmark suite; OpenAPI document for the platform API |
| 25 | #51, #54 | editable grid; file upload and storage |
| 26 | #52, #53, #70 | charts and KPI regions; tabs, cards and modal regions; theme definitions |
| 27 | #69, #130, #131 | HTTP/webhook plugins; move components between regions and rename ids; inspector editors |
| 28 | #132, #133, #134 | draft preview with data; undo for the page list and menu; CRUD generator composite keys and master-detail |

Deployment comes first (Sessions 21 to 24) so the acceptance criteria are met early; components and
the Builder follow.

Decisions taken when planning (Dec 29, 2026):

- Phase 4 is release 0.5.0;
- a rollback restores metadata only; application data-model migrations are plain SQL, forward-only
  (no down migrations) and written expand/contract so the previous version keeps working;
- one RustAPEX server and platform database per environment; the same package is deployed to each;
  a deployment to production stays pending until another user with the approval right approves it,
  enforced by the server; GitHub Environments are an extra layer in the workflow template;
- uploaded files live in a storage backend (local disk by default, S3-compatible optional); an
  application table keeps a reference, downloads use signed URLs;
- of the items carried forward from Phase 3, the platform OpenAPI document is #162 (Session 24);
  writing and process endpoints (#163), application-defined jobs and re-enqueueing dead jobs
  (#164), separate read and write row policies (#165) and webhook retention and rate limits (#166)
  are in the backlog.

Delivered in 0.5.0 (milestone closed with 23 issues): the metadata schema migration chain and
deployment packages, environments with promotion, a production approval gate and rollback, a
reusable Git workflow, the tag-triggered release pipeline with SBOMs, signatures and a Helm chart,
metrics, tracing and a benchmark suite, the platform OpenAPI document, editable grids, file upload
and storage, charts and KPIs, tabs, cards and modals, themes, action plugins over HTTP, and the
Builder follow-ups (moving components and renaming ids, inspector row editors, draft preview with
data, undo for the page list and menu, master-detail generation) (ADR-0033 to ADR-0040). The
acceptance criteria are covered by tests that run in CI:

| Criterion | Covered by |
| --- | --- |
| An application deploys from Git | CI step *Deploy from Git, promote with approval, roll back* (`tests/deploy/git-deploy.sh` on `examples/git-deploy`, packaged as the reusable workflow `rustapex-app.yml` does); server `deployments` tests |
| CI validates metadata | `rustapex app validate` and `app migrate --check` in `rustapex-app.yml` and in the same CI step; `rustapex-metadata` golden migration tests |
| QA and production support versioned deployment | the same CI step: a second server plays production with `RUSTAPEX_DEPLOY_APPROVAL=required`, versions 1.0.0 and 1.1.0 are promoted, self-approval is refused; server `deployments` tests |
| Rollback works | the same CI step rolls production back to r1 (metadata only, approved) and checks the data model is untouched; server `deployments` tests |

Carried forward:

- removing uploaded files that no record references, and streaming uploads larger than 5 MB
  (ADR-0037, #183);
- WASM plugins (#80) and plugins that answer with values for the page (ADR-0039, #184);
- signing deployment packages (ADR-0035, #185);
- inspector editors for grid, file, chart, KPI, cards and modal options, and a theme editor
  (ADR-0037, ADR-0038, #186).

## Phase 5 — AI & Migration ✅ `0.6.0`

AI application/page generation (schema- and security-validated) · Oracle adapter (POC first) ·
APEX metadata analysis and importer · migration assistant (with PANDAWA / APEX2NEXT).

Acceptance: AI generates valid metadata, APEX import produces a migration report, Oracle connection
works, migration defects are categorised. In CI this means: with a fake provider, generated
metadata always passes validation and is never published; a sample APEX export produces a
migration report with categorised defects; a read-only report runs over a table in Oracle Database
Free; the application imported from the sample export validates and its pages open.

Plan (milestone `0.6.0 — Phase 5: AI & Migration`), one pull request per session:

| Session | Issues | Scope |
| --- | --- | --- |
| 29 | #73 (part 1) | Oracle driver evaluation and ADR; `rustapex-db-oracle` adapter behind a cargo feature (connection, queries with binds, schema discovery, NUMBER/DATE/TIMESTAMP/CLOB); Oracle Database Free in CI |
| 30 | #73 (part 2) | `oracle` datasource type and SQL dialect in the metadata schema; reports, LOVs, charts and KPIs over Oracle tables, read-only; forms and grids that write to Oracle are refused by validation; separate `-oracle` server image |
| 31 | #74 (part 1) | AI draft generation: provider trait with a fake provider, Anthropic and OpenAI-compatible adapters; output constrained by the JSON Schema; self-correction from issue paths; API and CLI; drafts only, audited |
| 32 | #74 (part 2), #81 | Builder "Generate with AI" dialog with diff preview and approval; region generation in the page designer |
| 33 | #75 | APEX export analyzer (SQL export, single file or split) and a migration report in five categories |
| 34 | #76 | APEX importer to RustAPEX drafts; SQL rewritten to binds; queries run on an Oracle datasource |
| 35 | #77 | versioned JSON contract of the migration report for APEX2NEXT, with docs and an example; Phase 5 acceptance in CI |

Decisions taken when planning (Dec 31, 2026):

- Phase 5 is release 0.6.0;
- the Oracle driver is chosen in Session 29 (front-runner: the `oracle` crate on ODPI-C, which needs
  Oracle Instant Client); it is built only with a cargo feature and shipped in a separate `-oracle`
  server image, so the default image needs no Instant Client; CI uses Oracle Database Free, 19c is
  tested manually;
- Oracle datasources are read-only in Phase 5: data in an ERP such as Oracle EBS is written
  through the ERP's own APIs, not into its tables;
- AI is off by default; providers are adapters behind a trait (Anthropic and OpenAI-compatible
  APIs, which covers local models such as Ollama); CI uses a fake provider and needs no API key;
- AI sees the schema, the application metadata and table structure, never row data; generating
  needs its own permission; AI saves drafts only and never publishes;
- the APEX input is the SQL export (single file or split); readable YAML exports and APEXlang come
  later; test fixtures in the repository are synthetic, real exports are only tested locally and
  never committed;
- the analyzer lives in this repository and writes a versioned JSON report, the contract APEX2NEXT
  reads; PL/SQL is not converted and is reported as manual conversion;
- the items carried forward from Phase 4 (#183 to #186) are in the backlog; AI component
  generation in the Builder (#81) moves into Phase 5.

Progress:

- Session 29 (#187): the driver is `oracledb`, Oracle's own pure-Rust driver, so the planned
  cargo feature and `-oracle` image are not needed (ADR-0041).
- Session 30: schema 1.8 adds `type: oracle` datasources and the `oracle` SQL dialect; reports,
  interactive reports, charts, KPIs, cards and lists of values run over Oracle tables and
  queries; forms, editable grids, workflows, REST, the generator and package scripts refuse an
  Oracle datasource; metadata names stay lower case and map to Oracle's upper-case names. CI runs
  it end to end on 23ai Free and 21c XE. The adapter is in the default build. Phase 5's Oracle
  acceptance (a read-only report over an Oracle table) is met.
- Session 31: AI drafts through the API and `rustapex app ai` (ADR-0042). New crate
  `rustapex-ai` with a provider trait: Anthropic through its official Rust SDK (default
  `claude-opus-5-6`), any OpenAI-compatible API, and a fake provider for CI. Replies pass
  schema, semantic and catalogue validation and guards on what AI may not change; issues go back
  with their paths, three attempts at most. Results are proposals, saved only as drafts on
  request, never published; `ai:generate` permission; every request audited. AI is off by
  default (`RUSTAPEX_AI_PROVIDER`). Workspace MSRV 1.94.1 (the SDK needs it).
- Session 32: "Generate with AI" in the Builder (ADR-0043): describe a change, review it as a
  component list and a document diff against the draft, then save exactly that document to the
  draft or discard it. The Page Designer's "Generate regions with AI" limits the change to its
  page, enforced by a server guard (`page`, also `rustapex app ai --page`). `GET /api/v1/ai`
  tells the Builder whether AI is on and whether the user may ask. Closes #74 and #81.
- Session 33: `rustapex apex analyze` (ADR-0044, new crate `rustapex-apex`) reads an APEX SQL
  export, one file or split, without running it, maps each component and writes the migration
  report in five categories (JSON `rustapex-apex-analysis` v1 and Markdown); PL/SQL is reported
  as manual. The synthetic `examples/apex/f100.sql` gets findings in all five categories in CI,
  which meets Phase 5's "migration defects are categorised". Closes #75.
- Session 34: `rustapex apex import` (ADR-0045) turns an APEX export into a draft that always
  validates: pages, reports, charts, static text, forms (PostgreSQL only), items, lists of
  values, buttons, required and pattern validations, simple dynamic actions, the menu, and
  authorization schemes as roles; SQL rewritten to binds and run on an Oracle datasource; what
  did not make it is listed. CI imports the synthetic sample, publishes it against Oracle 23ai
  Free and 21c XE and opens its pages, which meets Phase 5's "the application imported from the
  sample export validates and its pages open". Closes #76.
- Session 35: the JSON report is the contract APEX2NEXT reads (ADR-0046): a JSON Schema
  (`schema/apex-analysis/v1`), the generated example `examples/apex/f100.report.json`, and
  `rustapex apex check`, which also checks that counts add up. Closes #77. Phase 5's acceptance
  in CI, criterion by criterion:

  | Criterion | Check in CI |
  | --- | --- |
  | AI generates valid metadata, never published (fake provider) | `rustapex-ai` tests `draft.rs`; `rustapex-server` test `ai.rs` (Rust job) |
  | A sample APEX export produces a migration report with categorised defects | `rustapex-apex` tests `sample.rs` and `contract.rs`; steps "Phase 5 acceptance: APEX migration report" (Rust job) |
  | A read-only report runs over a table in Oracle Database Free | test `oracle_datasource` (Oracle job, 23ai Free and 21c XE) |
  | The application imported from the sample validates and its pages open | step "Phase 5 acceptance: import the APEX sample" (Rust job); test `oracle_import` (Oracle job) |

Delivered in 0.6.0 (milestone closed with 10 issues, Sessions 29 to 35, ADR-0041 to ADR-0046):
read-only Oracle datasources on Oracle's pure-Rust driver, AI drafts through the API, the CLI and
the Builder with a diff to review, the APEX export analyzer and its migration report, the APEX
importer, and the versioned JSON contract of the report for APEX2NEXT. Each acceptance criterion
has its check in CI, listed above.

Carried forward:

- writing to Oracle datasources (forms and editable grids), and Oracle 19c in CI (tested by hand,
  ADR-0041);
- readable YAML exports and APEXlang as importer input; converting PL/SQL stays manual
  (ADR-0044, ADR-0045);
- the Phase 4 items in the backlog (#183 to #186).

## Security, Integration & Jobs ✅ `0.7.0`

The items carried forward from Phase 3: read and write row policies with the Builder's Security tab
(#165, ADR-0047), writing and process REST endpoints (#163, ADR-0048), application jobs, queueing
dead jobs again and the Jobs screen (#164, ADR-0049), webhook delivery retention and rate limits
(#166, ADR-0050). Metadata schema 1.9 to 1.11.

Still in the backlog: the Phase 4 items (#183 to #186), the visual workflow designer (#78), rich
text, calendar and map components (#79), the WASM plugin sandbox (#80) and OIDC / SSO (#82).

## MVP scope guard (release 0.5)

Install with Docker Compose · login · create application · create page · drag/drop component ·
configure datasource · generate form · generate report · CRUD on PostgreSQL · validation · RBAC ·
publish · export/import · automated E2E test. **Do not widen this list before 0.5.**
