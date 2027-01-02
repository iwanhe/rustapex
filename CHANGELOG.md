# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.7.0] — 2027-01-02 — Security, Integration & Jobs

### Added

- Webhook delivery retention and rate limits (E11-008, #166, ADR-0050); no metadata schema change:
  - **Retention.** The daily job `webhook.prune` deletes finished deliveries (delivered, skipped or
    failed) not changed for `RUSTAPEX_WEBHOOK_RETENTION_DAYS` (default 30). Pending deliveries and
    deliveries whose job is still queued or running are kept.
  - **Rate limit per webhook.** `rate_limit_per_minute` (1–600) on create and change, through the
    API, `rustapex webhook create --rate-limit` and `rustapex webhook rate-limit`; `null` uses
    `RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE` (default 60). A burst of up to the limit goes at once,
    then one request every `60/n` seconds; `ping` is not limited.
  - **Delivered later, not dropped.** A delivery over the limit records `deferred_until` and its job
    is deferred to its slot without using one of its 8 attempts.
  - **Deferred jobs.** A job handler may defer its job (`Outcome::Deferred`): it is queued again for
    a later time (at most a day ahead), the attempt is not counted, and the trail records
    `deferred`.

- Application jobs and queueing dead jobs again (E02-008, #164, ADR-0049), metadata schema 1.11:
  - **`jobs`.** An application declares background jobs: a `schedule` (`every` 60 s to 30 days,
    optional `offset`), the `roles` a scheduled run holds, `parameters`, `validations`,
    `max_attempts` and a `process`: `write` one record (create, update, delete, with row policies
    and audit), a `workflow` action, or a `plugin` action. Checked on publish.
  - **Only the published version runs.** The server queues the next slot of every scheduled job of
    the published applications once across replicas; a run reads the published version again and
    does nothing when it no longer declares the job, so a rollback stops it.
  - **From endpoints.** A `post` endpoint with `process: { type: enqueue, job }` queues a run as the
    caller (`202` with the job id, audited `job_enqueued`); the caller needs one of the job's roles
    then and when it runs, and the job's validations run first (`422`).
  - **Dead jobs run again.** `POST /api/v1/jobs/{id}/requeue` and `rustapex jobs requeue` queue a
    dead job again with the new permission `jobs:manage` (ADMIN), audited `job_requeued` and
    `requeued` in the trail. `GET /api/v1/jobs?application=<slug>` and `rustapex jobs list|show`.
- Builder **Jobs** screen (E02-008, #164 part 2): every platform role lists background jobs (dead
  ones by default, filtered by status, application and kind) and opens a job's payload and trail;
  an ADMIN queues a dead job again in two steps, optionally with another number of attempts.

- Writing and process REST endpoints (E11-007, #163, ADR-0048), metadata schema 1.10:
  - **Methods.** A custom endpoint takes `method: post`, `put` or `delete` and a `process` instead
    of a query; `get` stays read-only.
  - **`write`** creates, updates or deletes one record from a JSON body of typed parameters:
    columns come from a parameter, a fixed value or the caller's user name. Roles, required
    parameters and `validations` (`422`), then one transaction with row policies for reading and
    writing (`404` / `403` + `row_denied` audit) and the audit record, like a form submit.
  - **`workflow`** submits a record for approval or cancels it, with the workflow panel's checks.
  - OpenAPI operations with request body schemas; publish checks the table and written columns.
    Endpoints queue application jobs too (#164, above).

- Read and write row policies (E07-015, #165 part 1, ADR-0047), metadata schema 1.9:
  - **`applies_to`.** A row policy limits `read`, `write` or both (the default, as before). Users
    read rows every read policy admits and change only those every read and write policy admits.
  - **Refused and audited.** A create, update, delete, grid batch, workflow submit or cancel on a
    row the user can read but not change answers `403` and is audited as `row_denied` with the row
    and the attempted values; the stored row is checked again after the write and rolled back if it
    left the user's rows. Hidden rows stay `404`.
  - **Operators and fixed values.** Conditions take `operator` (`in`, `not_in`, `is_null`,
    `is_not_null`) and fixed `values` besides `attribute` and `username`. `not_in` without values
    admits no rows; SQL sources are rewritten with the same operators.
- Builder **Security** tab (E07-015, #165 part 2): row policies listed in words (what each limits,
  its conditions, the roles it does not limit), added, edited and removed with a form per
  condition; user attribute names declared and removed (not while a policy uses one); users' values
  of the live version listed and set (`roles:manage`, audited, applied at the next request). Policy
  edits are draft edits with undo; a policy that needs schema 1.9 moves the draft there.

### Changed

- Metadata schema 1.11 is the latest version. `app migrate` produces it; documents of 1.0 to 1.8
  stay valid, and a row policy without `applies_to` limits reading and writing as before.
- Upgrading deletes old webhook history: finished deliveries not changed for 30 days are removed
  by the first daily clean-up. Set `RUSTAPEX_WEBHOOK_RETENTION_DAYS` before the upgrade to keep
  them longer.
- Existing webhooks get the default limit of 60 requests per minute. Set `rate_limit_per_minute`
  on a webhook, or `RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE`, when a receiver needs more.

### Security

- New permission and token scope `jobs:manage` (ADMIN only) to queue a dead job again. Tokens
  created before this release do not have it.

## [0.6.0] — 2026-12-31 — AI & Migration (Phase 5)

### Added

- Oracle adapter, read-only proof of concept (E05-010, #73, ADR-0041):
  - **Driver.** New crate `rustapex-db-oracle` on `oracledb`, Oracle's pure-Rust driver (pinned
    `=26.0.0-beta.7`): no Oracle Client libraries are needed. Blocking calls run on Tokio's
    blocking pool with the adapter's own pool (acquire timeout, idle connections pinged).
  - **Read-only.** Only queries reach the database; `execute` and scripts are refused;
    transactions run as `set transaction read only`. The datasource user should hold `READ`
    grants only.
  - **Types.** NUMBER, BINARY_DOUBLE, VARCHAR2, CLOB, DATE, TIMESTAMP, TIMESTAMP WITH TIME ZONE,
    BOOLEAN and RAW map to RustAPEX values; other types are refused with the column's name.
  - **Discovery.** Tables, views, columns, primary keys and single-column foreign keys from the
    `ALL_*` views; `describe_query` parses without running.
  - **Dialect.** `Dialect::Oracle` (`:n` placeholders, 128-byte identifiers, names with a double
    quote refused).
  - **CI** runs the adapter tests against Oracle Database 23ai Free and 21c XE (`ORACLE_URL`).

- AI drafts of application metadata (E13-001, #74 part 1, ADR-0042):
  - **Off by default.** `RUSTAPEX_AI_PROVIDER=anthropic` (Claude through Anthropic's official
    Rust SDK; credential from `ANTHROPIC_API_KEY`; default model `claude-opus-5-6`, streaming,
    cached instructions, server-side refusal fallbacks) or `openai` (any OpenAI-compatible API,
    including Ollama and vLLM), with `RUSTAPEX_AI_MODEL`, `_EFFORT`, `_BASE_URL`, `_API_KEY` and
    `_TIMEOUT_SECONDS`.
  - **API and CLI.** `POST /api/v1/ai/applications` drafts a new application,
    `POST /api/v1/applications/{slug}/ai` changes one; `rustapex app ai "<prompt>"`. The result
    is a proposal; `save` stores it as a draft. Nothing is ever published by AI.
  - **Validated and corrected.** Every reply passes schema, semantic and catalogue validation;
    issues go back to the model with their paths, three attempts at most. A result that stays
    invalid answers 422 `ai_draft_invalid` and is not saved.
  - **Guards.** AI may not change datasources, the application's id and slug, sign-in, row
    policies, the REST API or plugin steps.
  - **Data.** The provider sees the JSON Schema, the metadata and the structure of the tables
    named; never rows.
  - **Access.** New permission and scope `ai:generate` (ADMIN, DEVELOPER; migration
    `20261231000001_ai_generate.sql`); every request audited as `ai_draft`; four drafts at once
    per replica.
  - **Build.** New crate `rustapex-ai`; minimum Rust version 1.94.1. The SDK turns on
    `serde_json`'s `preserve_order`, so JSON objects in API answers keep their written order
    (the committed OpenAPI document was regenerated).

- Migration report contract for APEX2NEXT (E13-004, #77, ADR-0046):
  - **JSON Schema** `schema/apex-analysis/v1/report.schema.json` for the `rustapex-apex-analysis`
    v1 report; fields may be added within version 1, never removed or changed in meaning.
  - **Example** `examples/apex/f100.report.json`, generated from the sample export and kept
    current by a test.
  - **`rustapex apex check <report.json>`** checks a report against the schema and that its
    counts and files add up; `rustapex apex schema` prints the schema.
  - **CI** runs Phase 5's APEX acceptance as steps of their own: analyze, check, import,
    validate.

- APEX importer (E13-003, #76, ADR-0045):
  - **`rustapex apex import <export>`** writes a RustAPEX application draft (YAML or JSON) that
    always validates; `rustapex app import` creates it. What is left out or changed is listed,
    and written as JSON with `--notes`.
  - **Imported:** pages, interactive and classic reports, charts, static text, help text,
    breadcrumbs, forms over a table (PostgreSQL only), items with labels, defaults and required
    flags, lists of values, buttons, required and pattern validations, show/hide/enable/
    disable/refresh/submit/alert dynamic actions, the navigation menu, and authorization schemes
    and ACL roles as roles.
  - **SQL to binds:** `&ITEM.`, `v('ITEM')` and `:ITEM` become RustAPEX binds, `#OWNER#.` is
    dropped; SQL that reads other pages' or application items, or calls the APEX API, is left
    out. PL/SQL is never converted.
  - **Oracle by default:** queries run on a read-only `oracle` datasource
    (`RUSTAPEX_DB_APEX`); `--datasource-type postgres` keeps forms. CI publishes the imported
    sample on Oracle Database 23ai Free and 21c XE and opens its pages.

- APEX export analyzer (E13-002, #75, ADR-0044, [APEX-MIGRATION.md](docs/APEX-MIGRATION.md)):
  - **`rustapex apex analyze <file-or-directory>`** reads an Oracle APEX SQL export, one file
    (`f100.sql`) or split, and writes a migration report: Markdown, or JSON
    (`rustapex-apex-analysis` v1) with `--format json`; `--fail-on <category>` for CI.
  - **Five categories** per component: fully supported, supported with changes, manual
    conversion (PL/SQL is never converted), unsupported, and security review (public pages,
    unescaped output, substitution strings in SQL, dynamic SQL, authorization and authentication
    schemes), each with the RustAPEX component it becomes and the file and line.
  - **Safe to run on any export**: nothing in it is executed; new crate `rustapex-apex` with no
    database dependency. Synthetic sample in `examples/apex/`.

- "Generate with AI" in the Builder (E13-001 part 2, E08-014, #74, #81, ADR-0043):
  - **Review first.** Describe a change; the dialog shows what AI proposes as a list of changed
    components and a document diff against the draft. **Save to draft** saves exactly that
    document through the ordinary, validated draft save (412 when the draft changed);
    **Discard** drops it. Nothing is published.
  - **Regions in the Page Designer.** "Generate regions with AI" limits the change to the page:
    the server refuses any change outside it (`page` in `POST /api/v1/applications/{slug}/ai`,
    `rustapex app ai --app S --page P`).
  - **Status.** `GET /api/v1/ai` (`apps:read`) says whether AI is on, which provider and model,
    and whether the caller may ask; the dialog is hidden without `ai:generate` and `apps:write`.

- Oracle datasources in the runtime (E05-010, #73, ADR-0041), schema **1.8**:
  - **Metadata.** `datasources.<name>.type: oracle` and the `oracle` SQL dialect. `app migrate`
    takes 1.7 to 1.8 without changes.
  - **Read-only.** Report, interactive report, chart, KPI and cards regions and lists of values
    work over Oracle tables, `query_builder` queries and `dialect: oracle` SQL. Validation refuses
    an Oracle datasource for forms, editable grids, workflows, REST resources and REST endpoints;
    the generator and package scripts refuse it.
  - **Names.** Metadata stays lower case: `ap_invoices_all` means `AP_INVOICES_ALL`, and Oracle
    column names come back in lower case. Mixed-case quoted Oracle names need a view.
  - **SQL.** Paging, search, contains filters, list limits and row-policy lists are generated per
    dialect; a page item used twice in Oracle SQL is bound twice. The SQL checker parses Oracle
    and refuses `DBMS_`, `UTL_`, `V$`, `DBA_`/`ALL_`/`CDB_` and other system objects, locks and
    writes.
  - **Build.** The adapter is in the default build (no feature, no separate image); the minimum
    Rust version is 1.89.
  - **CI** runs the data-layer and end-to-end Oracle tests on 23ai Free and 21c XE.

- CI calls the reusable application workflow (`rustapex-app.yml`) on `examples/git-deploy` and
  checks the package artifact it uploads, so changes to that workflow are tested before an
  application repository uses them.

### Fixed

- Release pipeline (ADR-0035): a build that GitHub cancels, such as a macOS build without a free
  runner, now stops the release like a failed one. Before, v0.5.0 was first published without its
  macOS arm64 binary. Images are tagged only after every build succeeded.

## [0.5.0] — 2026-12-30 — Developer Ecosystem (Phase 4)

### Added

- Metadata schema migrations (E03-010, #65, ADR-0033):
  - **Chain.** `rustapex_metadata::migrate` upgrades a document step by step (1.0 → 1.1 → … →
    1.7) after checking it in its own version, keeps every object `id` (a chain that changes one is
    refused) and reports the applied steps and their breaking changes (none so far).
    `upgrade` uses it. A newer `schema_version` is refused, never downgraded.
  - **CLI.** `rustapex app migrate <files…>` prints the upgraded document; `--write` rewrites the
    files (IDs kept; comments and key order are not); `--check` exits 1 when a file is not current,
    for CI.
  - **Golden tests** upgrade a document of every older version (`crates/rustapex-metadata/tests/golden`).

- Deployment packages (E10-006, #66, ADR-0033):
  - **Package.** `rustapex app package [dir]` builds `dist/<slug>-<version>.rpx.json` from the
    metadata file and the SQL scripts in `migrations/` and `seed/` (one subdirectory per
    datasource when there are several): every file with its SHA-256 and a digest over all of them.
  - **Deploy.** `rustapex app deploy <package>` / `POST /api/v1/deployments`: verifies the package,
    takes a per-application lock (409 while another deployment runs), runs each datasource's
    pending migrations and then seed scripts in one transaction, recorded in that datasource's
    `rustapex_schema_history`, then creates the application or saves the document as its draft,
    checks the catalogue and publishes. Deploying the same package again changes nothing. A
    changed applied script, a new script numbered below an applied one, or a failing script stops
    the deployment with `422 deployment_failed` and rolls that datasource back.
  - **History.** `application_deployments` (migration `20261229000008_deployments`) keeps every
    deployment, failed ones too; `GET /api/v1/deployments?application=` and `rustapex app
    deployments` list them; audit actions `deploy` and `deploy_failed`.
  - **Rollback** restores metadata only; write migrations expand/contract.

- Environments, promotion and approval (E10-007, #67, ADR-0034):
  - **Environment.** `RUSTAPEX_ENVIRONMENT` names the server's environment (recorded on every
    deployment); `RUSTAPEX_DEPLOY_APPROVAL=required` makes it a protected environment.
    `GET /api/v1/environment`, `rustapex app environment`.
  - **Approval.** In a protected environment a deployment or rollback is stored as `pending` (202)
    and runs only when another user with the new permission `deployments:approve` (ADMIN) approves
    it (`POST /api/v1/deployments/{id}/approve`, `rustapex app approve <id> [--comment]`); nobody
    approves their own request. `reject` rejects or withdraws. One pending deployment per
    application. Creating, saving, generating, publishing and archiving applications directly are
    refused with 409 `protected_environment`; `rustapex app rollback` becomes a pending rollback.
  - **Promotion.** Deployments keep their package (`GET /api/v1/deployments/{id}/package`);
    `rustapex app promote <slug> --from <server>` deploys here exactly the package live there,
    verified again, and records `promoted_from`.
  - **History.** Migration `20261229000009_deployment_approval`: environment, kind, package,
    target revision, origin, requester and decision on `application_deployments`;
    `GET /api/v1/deployments/{id}`, filters `status` and `kind`, `rustapex app deployments --status`.

- Deploying from Git (E10-009, #68, ADR-0034):
  - **Reusable workflow** `.github/workflows/rustapex-app.yml`: validate, `migrate --check`,
    package (artifact), then deploy or promote, optionally in a GitHub Environment.
  - **`rustapex init`** writes a workflow that calls it (build on every push, QA on `main`,
    production on request) and `migrations/README.md`.
  - **Sample** `examples/git-deploy` (Release Notes). CI deploys it from Git to a development
    server, promotes it to an approval-protected production server, ships a second version and
    rolls back (`tests/deploy/git-deploy.sh`) — the Phase 4 acceptance criteria.

- Release pipeline (E01-007, #62, ADR-0035): pushing a tag `v<version>` publishes multi-arch
  (amd64, arm64) server and web images to GHCR (`ghcr.io/iwanhe/rustapex-server`,
  `rustapex-web`), CLI binaries for Linux (x86_64, aarch64), macOS (x86_64, aarch64) and Windows
  (x86_64), the Helm chart, and a GitHub release whose notes are the version's CHANGELOG section.
  A tag made by publishing a release on GitHub works too: that release gets the files and keeps
  its text. The tag must match `Cargo.toml`, the chart and a CHANGELOG section, or nothing is built. Pull
  requests that touch the release machinery run the same builds as a dry run. See
  `docs/RELEASING.md`.
- SBOM and signatures (E01-008, #63, ADR-0035): CycloneDX 1.6 SBOMs for the Rust crates and the
  web app's npm dependencies on every release; images and `SHA256SUMS` signed keylessly with
  cosign (Sigstore), GitHub build provenance attestations for images and files.
- Helm chart (E01-011, #72, ADR-0035): `deploy/helm/rustapex` with probes, secrets from existing
  Secrets, a pre-install/pre-upgrade migration Job, optional web app and Ingress, `environment`
  and `deployApproval`, and `helm test`. CI installs it on kind, tests, signs in and upgrades it
  (`tests/helm/install.sh`).

- Metrics and traces (E02-007, #64, ADR-0036): `RUSTAPEX_METRICS_BIND` serves Prometheus
  metrics on an internal address: `http_server_request_duration_seconds` per method, route
  template and status (a bucket at the 300 ms target), requests in flight, the platform database
  pool, the metadata cache and build info. `OTEL_EXPORTER_OTLP_ENDPOINT` exports OpenTelemetry
  spans over OTLP/HTTP; requests continue an incoming `traceparent`. A Grafana dashboard and the
  Compose profile `observability` (Prometheus, Grafana, Jaeger); the Helm chart opens the metrics
  port, with scrape annotations or a `ServiceMonitor`.
- Performance benchmark (E01-010, #71, ADR-0036): `tests/perf` (k6) seeds datasets of 100, 10k
  and 1M rows and 100 applications × 100 pages, and loads them with 50 and 100 users. NFR-001
  (p95 < 300 ms excluding database work) is a threshold: about 10 ms measured at 100 users.
  CI runs a smoke version on every pull request; the Benchmark workflow attaches the full
  results to each release. See `docs/BENCHMARKS.md`.
- OpenAPI document of the platform and runtime API (E11-006, #162, ADR-0036): 72 operations
  built from the handlers (`utoipa`), served at `GET /api/v1/openapi.json` and committed as
  `docs/api/openapi.json`, with security schemes for API tokens (scopes), sessions and CSRF.
  Routes are added only together with their operation; CI validates the document against the
  OpenAPI 3.1 schema and fails on an undocumented route or a stale committed copy.

- Editable grids (E06-010, #51, ADR-0037, schema 1.5):
  - **Metadata.** `editable_grid` regions with a table `source`, column `items` and `grid`
    options (`parent_column`, `insert`/`update`/`delete`, `max_rows`). Grid columns are not page
    items. Migration step 1.4 → 1.5 (no breaking change).
  - **Runtime.** `GET/POST /api/v1/runtime/apps/{slug}/regions/{region}/grid`: columns, rows and
    their versions; a batch of inserts, updates and deletes saved in one transaction, scoped to
    the master record the page opened and the viewer's row policies, locked and version-checked
    per row, audited per row, all or nothing. Validation errors name their row and column.
  - **Web.** The grid edits cells, adds rows and marks rows for deletion, checks required cells
    and saves with one button; values are always text.
- File items (E06-015, #54, ADR-0037, schema 1.5):
  - **Storage.** New crate `rustapex-storage`: a local directory or an S3-compatible bucket (AWS
    S3, MinIO; Signature Version 4), content sniffing, a ClamAV `INSTREAM` hook that fails closed,
    and HMAC-signed download links. Settings `RUSTAPEX_STORAGE`, `RUSTAPEX_STORAGE_PATH`,
    `RUSTAPEX_S3_*`, `RUSTAPEX_UPLOAD_MAX_BYTES` (10 MiB), `RUSTAPEX_CLAMAV_ADDR`,
    `RUSTAPEX_FILE_LINK_SECRET`, `RUSTAPEX_FILE_LINK_TTL_SECONDS`.
  - **Runtime.** `file` items (`max_size_mb`, `accept`) store a reference in their column.
    `POST /api/v1/runtime/apps/{slug}/files` checks and stores an upload (table `stored_files`);
    a page submit attaches it; `GET …/files/{id}?expires=…&signature=…` downloads it as an
    attachment. The page state gives each file item its link.
  - **Web.** A file chooser with the stored file as a download link; `/files/{slug}/{id}` passes
    downloads through with the same safe headers. The Compose stack keeps files in a `files`
    volume; the Helm chart takes `server.files.existingClaim`.
- Purchase Request demo 1.10.0: the request's lines in an editable grid
  (`purchase_request_lines`) and an attachment (`purchase_requests.attachment_id`), PDF or
  picture, 5 MiB at most. Run `schema.sql` again to add the table and the column.
- Dashboards (E06-011, #52, ADR-0038, schema 1.6):
  - **Metadata.** `chart` (bar, line, pie; `label_column`, up to 5 `value_columns`, `max_points`)
    and `kpi` (`value_column`, `caption_column`, a number `format_mask`) regions. Query builders
    take `group_by` and `aggregates` (`count`, `sum`, `avg`, `min`, `max`), rendered with quoted
    identifiers and bound operands only. Every named column is checked against the source.
  - **Runtime.** Charts and KPIs read the report rows endpoint, so authorization and row policies
    hold; a chart always reads its first `max_points` rows and a KPI one row, whatever the request
    asks. The web app draws charts as SVG from numbers, with an accessible name, a legend and a
    hidden data table; no chart library.
- Layout regions (E06-014, #53, ADR-0038, schema 1.6): `cards` (title, body, badge and up to 4 meta
  columns; pages like a report), `tabs` (each child region a tab, WAI-ARIA keyboard pattern) and
  `modal` (child regions in a dialog that keeps focus and closes with Escape).
- Themes (E12-002, #70, ADR-0038, schema 1.6): `themes` with eight colours, a font and a radius,
  chosen by `application.settings.theme`. Tokens only, no CSS; every text pair must meet WCAG AA
  contrast to validate. The runtime applies the theme as CSS custom properties; the shell and page
  responses carry the chosen theme as `application.theme`.
- Purchase Request demo 1.11.0: a Dashboard page (two KPIs, a bar and a pie chart, cards in tabs
  and a dialog), limited per department by its row policies, and the `harbor` theme. No database
  change.
- Action plugins over HTTP (E12-001, #69, ADR-0039, schema 1.7):
  - **Manifest.** `schema/plugin/v1/plugin.schema.json`: id, semver version, the RustAPEX versions
    it supports, permissions (`outbound_http`, `item_values`, `user_identity`), endpoint hosts and
    actions with typed inputs. New crate `rustapex-plugins`.
  - **Install.** `/api/v1/plugins` and `rustapex plugin list|show|install|update|enable|disable|
    remove|rotate-secret|invocations`. An administrator grants a subset of the declared
    permissions; the endpoint must pass the outbound policy and be on a declared host; the signing
    secret is shown once. Migration `20261230000001_plugins` (`plugins`, `plugin_invocations`).
  - **Metadata.** A `plugin` step in `submit` dynamic actions (`plugin`, `action`, `inputs` as
    binds or constants), at most 10 per page. Publish checks it against the installed plugins and
    their grants.
  - **Runtime.** After a successful submit, each step whose condition holds is queued as a
    `plugin.invoke` job (8 attempts) and sent as a Standard Webhooks signed request. The grant is
    read again before each attempt; invocations are recorded with their status and attempts.
  - **Example** `examples/plugins/notify`: WhatsApp and email actions with a Node receiver that
    verifies signatures.
- Page Designer (#130, ADR-0039): items and buttons move between regions by drag and drop or the
  tree's *Move to region* form; region ids, item names and button names are renamed in the
  inspector and every reference follows (validations, dynamic actions, cascading lists, query
  binds, filters, plugin inputs, submit steps). Each is one undo step.
- Inspector row editors (#131, ADR-0039): report sort, query builder columns and filters, and
  dynamic action steps, with choices from table discovery and the page; SQL sources stay read only.
- Draft preview with data (#132, ADR-0040): the Builder's preview shows report rows and opens
  records of the draft through `GET /api/v1/applications/{slug}/preview/regions/{region}/rows` and
  `…/preview/pages/{page}/state` (`apps:read`), read with the viewer's own application roles and row
  policies. It never writes: `POST …/preview/pages/{page}/submit` always answers
  `403 preview_read_only` and is audited; no page state, report settings, list searches or uploads.
- Undo and redo on the page list and in the menu editor (#133, ADR-0040), in the same per-tab
  history as the Page Designer: a deleted page comes back with its regions and ids.
- Master-detail pages from the CRUD generator (#134, ADR-0040): `detail` in the API,
  `--detail` in `rustapex app generate`, *Detail table* in the Builder. The form page lists the
  open record's detail rows, filtered by a hidden key item. Composite primary keys are still
  refused, now saying why (forms open a row by one key column).

### Changed

- The runtime binds a page's form before it reads the page's reports, so a report that reads page
  items sees the record just opened.
- New applications from the Builder start at schema 1.7 (1.6 → 1.7 only rewrites
  `schema_version`). Items can be placed in static regions as well as form regions.
- `Page::all_items()` no longer returns
  the columns of editable grids. The 1.5 → 1.6 migration resets a `settings.theme` other than
  `default`, which named nothing before; the look stays the same.
- Primary and danger buttons and the active menu entry use the theme's `primary`, `on_primary`
  and `danger` colours (the built-in look is unchanged).
- Request logs record the path (`path`) instead of the full URI: query strings can hold search
  text. Each request span also has `request_id`, `http.route` and `http.response.status_code`.

### Security

- New permission and token scope `apps:deploy` (ADMIN only): deploying runs SQL against application
  databases. Tokens created before this release do not have it; create a new token for CI.
- New permission and token scope `plugins:manage` (ADMIN only): plugins receive application data.
  A plugin gets only what an administrator granted from its manifest; a permission taken away
  stops calls already queued.
- New permission and token scope `deployments:approve` (ADMIN only), and protected environments
  (`RUSTAPEX_DEPLOY_APPROVAL=required`) where no single user changes an application.
- File uploads (E06-015): the type comes from the content; programs and HTML, SVG and XML are
  refused; the size limit holds on the server; downloads need a signed link that expires and are
  always attachments with a sandbox content security policy. Set `RUSTAPEX_FILE_LINK_SECRET` on
  every replica.

## [0.4.0] — 2026-12-29 — Enterprise Essentials (Phase 3)

### Security

- The check of SQL sources refuses `TABLE name` and functions that read tables or run SQL named in a
  string (`table_to_xml`, `schema_to_xml`, `database_to_xml`, `ts_stat`, `ts_rewrite`, `crosstab`,
  `connectby`, `xpath_table`). With them a published query could read system catalogues such as
  `pg_shadow`, as far as the datasource user may. **A published application that uses one of these
  stops running that query**; rewrite it as a plain `SELECT`.

### Added

- Custom REST endpoints (E11-002, #58, ADR-0032):
  - **Metadata.** `rest_api.endpoints` (schema 1.4): `name`, `version`, `description`,
    `deprecated`, a query `source` (SQL or query builder), typed `parameters` and
    `authorization`. Query-builder binds may name endpoint parameters.
  - **Endpoint.** `GET /api/v1/rest/{app}/v{version}/{name}`. Parameters come from the query
    string, are checked against their type and bound by name (`:customer`), never written into
    the SQL; `:APP_USER` is the caller. The report parameters page, sort, filter and search the
    rows. A deprecated version answers with `Deprecation: true`.
  - **Checks.** Same callers, roles, row policies and denial audit as resources. Publish checks
    binds and describes each query. Resource names may not look like a version (`v1`).
  - **OpenAPI.** Each version is an operation with its parameters and a row schema from the
    described columns.
  - **Demo 1.9.0:** endpoint `request_totals` (requests and amounts per department and status).
    Browser test `19-rest-api` covers it.

- Generated REST API with OpenAPI (E11-001, #57, ADR-0031):
  - **Metadata schema 1.4.** `rest_api.resources` declares tables as resources: `primary_key`
    and `columns` (required), `operations` (`list`, `get`, `create`, `update`, `delete`),
    `read_only_columns`, `authorization` (required) and `write_authorization`. Publish checks the
    tables, columns and roles. New Builder applications start at 1.4.
  - **Endpoints.** `GET/POST /api/v1/rest/{app}/{resource}` and
    `GET/PATCH/DELETE /api/v1/rest/{app}/{resource}/{key}`. Lists take the report parameters
    (`page`, `page_size`, `sort`, `filter`, `q`, `columns`, `total`). Create answers `201` with
    `Location`; an operation the resource does not offer answers `405`.
  - **Authorization.** A personal API token with the new scope `data:api`, or a session (CSRF for
    changes); never anonymous, even in public applications. Then the resource's application roles,
    row policies on every list, read and write, and audit for every change and denial.
  - **Writable columns.** Listed columns minus the key, read-only and database-generated ones; any
    other key in a body is refused with `400`.
  - **OpenAPI 3.1** per application at `GET /api/v1/rest/{app}/openapi.json`, built with
    `utoipa` from the metadata and the catalogue; tests validate it against the OpenAPI 3.1 JSON
    Schema.
  - **Tokens.** Every user may hold `data:api` (migration `20261229000007_data_api_scope`): an
    application user without a platform role can now create a token, with that scope only. New
    tokens of other users get it by default next to their platform scopes.
  - **Demo 1.8.0** (schema 1.4): `purchase_requests` (list, get, create, update; `status` read-only)
    and `departments` (list, get). Browser test `19-rest-api`.

- Interactive report features (E06-013, #50, ADR-0030):
  - **Column filters.** The toolbar's *Filter* form adds filters (equals, contains, is at least, is
    at most) on any source column; each shows as a chip that removes it. URL:
    `{region}_f=column:op:value`, repeated, at most 10.
  - **Column chooser.** *Columns* picks the shown columns (`{region}_col`, repeated). The rows
    endpoint takes `columns=a,b`, a subset of the source's columns, and lists all of them as
    `available`; the search looks only at the shown ones. At most 20 `filter` parameters.
  - **Saved settings per user.** *Save report* keeps the search, sort, filters and shown columns
    as the signed-in user's view; opening the page without view parameters shows it, *Reset*
    deletes it. `GET/PUT/DELETE /api/v1/runtime/apps/{slug}/regions/{region}/settings`, interactive
    reports only, the same access as the rows, CSRF for changes; a save runs the report once and
    refuses what it refuses (migration `20261229000006_report_settings`). Settings that no longer
    fit after a republish fall back to the defaults with a notice.
  - **Browser test** `18-interactive-report`.

- Row-level access policies (E07-012, #55, ADR-0029):
  - **Metadata schema 1.3.** `row_policies` limit the rows of a table by user attributes or user name;
    `bypass_roles` are not limited. `security.user_attributes` declares the attributes.
  - **Everywhere.** Reports, forms, table lists, SQL and query-builder sources (references to a
    protected table are rewritten) and workflow actions. Records outside a viewer's rows are not
    found; a create or update that would leave them is rolled back with `403`.
  - **User attributes.** `GET /api/v1/applications/{slug}/attributes`, `PUT/DELETE
    …/attributes/{name}/users/{username}` (`roles:manage`), `rustapex app attributes|set-attribute`,
    audited as `user_attribute_set` (migration `20261229000005_user_attributes`).
  - **Demo 1.7.0.** `andi` (IT) and the new user `hana` (HR) see their own department; `rina` and
    `fajar` see all. Browser test `17-row-policies`.
  - The Builder's version comparison lists changed row policies.

- Audit viewer (E07-013, #56):
  - **Builder page *Audit trail*** (`/builder/audit`, linked in the header for ADMIN and
    AUDITOR): the trail newest first, filtered by application, user, action (with suggestions),
    object type and date, 50 entries per page; each entry's old and new values, request id and
    user id as text.
  - **API.** `GET /api/v1/audit` (filters `application`, `actor`, `action`, `object_type`,
    `from`, `to`; cursor `before`; `limit` up to 200) and `GET /api/v1/audit/export` (CSV, at
    most 10,000 rows, `x-rustapex-truncated`). Dates are whole UTC days, `to` included.
  - **Permission `audit:read`** for ADMIN and AUDITOR (also a token scope); DEVELOPER and
    application users get `403`.
  - **Safety.** CSV cells that a spreadsheet would run as formulas get a `'` prefix; every
    export is audited as `audit_exported` with its filters and row count.
  - **Indexes** on the actor and action columns (migration `20261229000004_audit_viewer`).
  - **Demo.** `setup.sh` adds `nadia`, an AUDITOR. Browser test `16-audit-viewer`.

- Webhooks and outbound HTTP with SSRF protection (E11-003, #59, ADR-0028):
  - **New crate `rustapex-outbound`.** Every request to a user-chosen address goes through it:
    https only, no credentials in URLs, optional host allowlist, non-public addresses refused
    as literals (decimal, octal, hex and IPv4-mapped forms included) and after DNS, the
    connection pinned to the checked address, no redirects, no proxies, connect and total
    timeouts. `169.254.169.254` and private ranges are blocked by default.
  - **New crate `rustapex-webhooks`.** Webhooks per application: URL, events, description,
    enabled flag, secret (migration `20261229000003_webhooks`). Events:
    `workflow.submitted`, `.approved`, `.rejected`, `.returned`, `.cancelled`, `.escalated`.
  - **Delivery.** The engine enqueues `webhook.event` with the trail event, only when an
    enabled webhook subscribes. It fans out to one `webhook_deliveries` row and one
    `webhook.deliver` job per webhook, retried with backoff (8 attempts). Requests carry
    Standard Webhooks headers with an HMAC-SHA256 signature; payloads hold workflow facts,
    never record data.
  - **Administration.** `GET/POST /api/v1/applications/{slug}/webhooks`, `GET/PATCH/DELETE
    …/{id}`, `POST …/{id}/rotate-secret`, `POST …/{id}/ping`, `GET …/{id}/deliveries`, and
    `rustapex webhook list|create|enable|disable|delete|rotate-secret|ping|deliveries`. They need
    the new permission `webhooks:manage` (ADMIN). The secret is shown once; changes are audited
    without it.
  - **Configuration.** `RUSTAPEX_OUTBOUND_ALLOWED_HOSTS`, `RUSTAPEX_OUTBOUND_PRIVATE_HOSTS`
    (development and tests), `RUSTAPEX_OUTBOUND_TIMEOUT_SECONDS`.

- Email notifications (E11-005, #61, ADR-0027):
  - **New crate `rustapex-mail`.** Plain-text email over SMTP (`lettre`, rustls).
  - **Approval requests.** When a workflow task is created or escalated, the engine enqueues
    `mail.approval_request` in the same transaction. The job emails the task's users, the
    holders of its role and their active delegates. The message gives application, workflow,
    step, key, requester, due date and the inbox link. No HTML and no record data.
  - **Delivery record.** `notification_deliveries` records every recipient once, sent or
    skipped (no address, disabled), so retries do not duplicate (migration
    `20261229000002_notification_deliveries`).
  - **Configuration.** `RUSTAPEX_SMTP_URL`, `RUSTAPEX_SMTP_USERNAME`, `RUSTAPEX_SMTP_PASSWORD`,
    `RUSTAPEX_MAIL_FROM`, `RUSTAPEX_PUBLIC_URL`. Credentials are refused without TLS or inside
    the URL. DEPLOYMENT has a Google Workspace setup.
  - **Docker Compose.** The stack includes Mailpit (`127.0.0.1:8025`), the default mail target.
  - **Demo.** The demo users get `@example.test` addresses.
  - **Browser test.** `15-email-notification` reads the email through Mailpit's API.

- Background jobs (E11-004, #60, ADR-0026):
  - **New crate `rustapex-jobs`.** A PostgreSQL queue (migration `20261229000001_background_jobs`).
  - **Claiming.** Workers claim due jobs with `for update skip locked` under a lease, so each
    job runs once across replicas. `complete` / `fail` are fenced by the claim's attempt,
    so a worker that lost its lease cannot record a result.
  - **Retries.** Failures retry with exponential backoff (10 s doubling, at most 1 h) up to
    `max_attempts`. After that the job is `dead`, kept, and audited as `job_dead`. Jobs of a
    worker that stopped are given back after their lease.
  - **Schedules.** Every replica ticks the schedules; a dedupe key keeps one job per slot.
  - **Trail.** `job_events` records enqueued, started, succeeded, retry, expired and dead.
    Read it with `GET /api/v1/jobs` and `GET /api/v1/jobs/{id}` (any platform role).
  - **Server jobs.** The server runs `RUSTAPEX_JOB_WORKERS` workers (default 2; `0` for a
    web-only replica). Workflow escalation is now the scheduled job
    `workflow.escalate_overdue`, replacing the per-replica timer. A daily `jobs.prune` deletes
    succeeded jobs after `RUSTAPEX_JOBS_RETENTION_DAYS` (default 30).

- Delegation and SLA (E09-009, #48, ADR-0025):
  - **Step service level.** An approval step's `sla: { due_in: 2d | 48h, escalate_to?: { role } |
    { users } }` (schema 1.2) gives each task a due date.
  - **Escalation sweep.** `WorkflowEngine::escalate_overdue` marks each overdue task once and,
    with `escalate_to`, reassigns it, with an `escalate` event and a `workflow_escalate` audit
    entry. It uses `for update skip locked`, so several replicas can sweep together. Each replica
    sweeps every `RUSTAPEX_WORKFLOW_SWEEP_SECONDS` (default 60, `0` disables); this moves to the
    job queue with #60.
  - **Delegation.** Approvers delegate their tasks of an application to another active user for
    whole days, from the Inbox. While a delegation is active, the delegate's inbox lists the
    delegator's tasks (*On behalf of …*) and the delegate decides them. The trail, the history
    region and the audit record both names.
  - **Delegation rules.** A delegation is never transitive, never to oneself, at most 366 days,
    with no overlapping windows, and never for one's own request. Only the delegator revokes it.
    Delegations are audited (`workflow_delegate`, `workflow_delegation_revoke`).
  - **API.** `GET`/`POST /api/v1/runtime/apps/{slug}/delegations` and `POST …/delegations/{id}/revoke`.
    Inbox entries carry `due_at`, `overdue`, `escalated` and `on_behalf_of`.
  - **Migration.** `20261213000002_workflow_sla_delegation`.
  - **Demo.** The Purchase Request demo's department approval is due in 3 days (app version
    1.6.0).
  - **Browser test.** `14-delegation`.

- Approval history (E09-007, #47): region type **`workflow_history`** (schema 1.2, `workflow:
  <id>`) shows the trail of the record the page's form opened — every round (submit, cancel,
  resubmit, decisions) oldest first, with actor, action, time in the application's locale and time
  zone, from → to step and comment, all as text. Publish refuses an unknown or missing workflow, a
  source, items or buttons, and a page without a form on the workflow's subject. Engine
  `WorkflowEngine::history` (newest 1,000 events); runtime
  `GET /api/v1/runtime/apps/{slug}/page/workflow/history?path=&region=` (key from page state; the
  page, its form region and the history region's authorization are checked). Builder: the
  palette offers the region only on a page whose form is a workflow's subject and fills in the
  workflow; the Inspector picks it from the application's workflows. The Purchase Request demo
  shows *Approval History* on its form (app version 1.5.0). Browser test `13-approval-history`.

- Conditional routing and sequential approval verified end to end (E09-006, #46): browser test
  `12-conditional-routing` — a Purchase Request above Rp 50,000,000 goes from the department
  approver to finance review and only then is approved; exactly Rp 50,000,000 needs department
  approval only and never reaches finance. Engine test for the threshold boundary, for finance not
  taking the department step, and for routing on the row as submitted (lowering the amount after
  submit does not skip finance). The E2E helper `createAndOpen` moved to `specs/support.ts`.

- Approve, reject, return and cancel actions with audit (E09-004, #45): every workflow transition
  writes an `audit_logs` entry `workflow_submit` / `workflow_approve` / `workflow_reject` /
  `workflow_return` / `workflow_cancel` with the actor, comment, from and to step, new status, IP
  address and request ID, in the transition's transaction; replays and refused actions write none.
  Runtime `POST /api/v1/runtime/apps/{slug}/workflows/{workflow}/cancel` (`{key, comment?}`; only
  the initiator, 409 when nothing is running), submit takes an optional `comment`, and
  `GET`/`POST …/page/workflow` give the workflows of a form page and submit or cancel the record
  the page opened (key from server-side page state). Web: an **Approval** panel under the form of
  an open record shows the status and offers *Submit for approval* and *Cancel request* with a
  comment. Browser test `11-approval`.

- Task assignment and inbox (E09-003, #44): runtime `GET /api/v1/runtime/apps/{slug}/inbox` (open
  tasks assigned to the viewer by role, by name or by the record's assignee column, with the record
  as submitted), `POST …/tasks/{task}/decision` (`approve`, `reject`, `return`, optional comment;
  only the assignee, otherwise 403; tasks of other applications are 404) and
  `POST …/workflows/{workflow}/submit` (`{key}`). Web: **Inbox** page at `/apps/{slug}/inbox` with
  approve, reject and return, linked from the runtime navigation of applications with workflows;
  the runtime header and navigation moved into a shared `RuntimeChrome` component. The path
  `/inbox` is reserved in applications with workflows.

- Workflow engine (E09-002, #43, ADR-0024): new crate `rustapex-workflow` and migration
  `20261213000001_workflow_engine` (`workflow_instances`, `workflow_tasks`, append-only
  `workflow_events`). Submit, approve, reject, return and cancel run as one locked platform
  transaction each: invalid transitions are refused, a concurrent second decision on a task gets
  "already decided", and repeating the same action is idempotent (`replayed`). Instances keep the
  application version they started with and a snapshot of the submitted row, which route
  conditions and column assignees read; the step status is written to the record's status column
  before commit. Workflow `return_status` / `cancel_status` (schema 1.2). Publish checks workflow
  subjects (table, key, status column, assignee and condition columns) against the catalogue.

- Workflow metadata (E09-001, #42, ADR-0023): schema **1.2** adds `workflows` — a subject table
  row, a start step and its roles, `approval` steps (assignee by role, named users or a column of
  the row; `on_approve` / `on_reject` as a step id or conditional routes with a default) and
  `terminal` steps with an outcome, plus an optional status column. Publish refuses unknown and
  duplicate ids, undeclared roles, wrong fields for a step type, routes without a default, a step
  leading to itself, unreachable steps and loops. `rustapex_metadata::workflow` exposes the step
  graph. The Purchase Request example declares department approval with finance review above
  Rp 50,000,000 (app version 1.4.0).

- Dynamic actions run (E04-013, #49, ADR-0021): `change` and `load` actions show, hide, enable,
  disable and set items and show or hide regions in the browser on open and on every change;
  `click` actions run `alert`, `navigate`, `submit` and `refresh`. On submit the server evaluates
  the same rules, refuses (403) hidden or disabled items, applies `set_value` from `change`, `load`,
  `submit` and `before_save` actions, and skips validations of items an action hides. Rust and
  TypeScript share the conformance cases in `schema/metadata/v1/dynamic-actions.cases.json`.
- Optimistic locking (FR-DATA-012, #121): an update or delete of a record that changed since the
  page opened is refused with `409 conflict` and audited as `conflict`.
- Purchase Request demo 1.2.0: amounts over 50.000.000 show a finance notice (action
  `finance_threshold`); Playwright spec `09-dynamic-actions`.
- Builder inspector: publish issues on named paths (`regions[id]`, `items[name]`) are shown on their
  fields (#129).
- Query sources run (FR-DATA-005, #123, ADR-0022): publish describes every SQL and query-builder
  source on its datasource (prepared, never executed) and reports refused statements, untyped or
  unsupported binds and unusable column names; report regions read the query with paging, sorting
  and search. Binds come from the signed-in user's page state; `:APP_USER` is the signed-in
  username.
- Filter regions: a plain `region` with items and a `submit` button on a page without a sourced
  form keeps its values in the page state, and the page's reports read them after Apply.
- Query lists of values (#124): `lov: {datasource, query}` (schema 1.1), label first and value
  second, paged and searched like table lists; submitted values must be in the list.
- Cascading lists of values (#122): `lov.parents: [{item, column}]` filters a table list by other
  items; query lists cascade through their binds. The web app clears and reloads dependent lists
  when a parent changes; the list endpoint accepts a changed parent value only for items the
  viewer may submit.
- Purchase Request demo 1.3.0 (schema 1.1): page "Requests by Department" with a department list
  from a query, a status filter and an SQL report; Playwright spec `10-query-report`.

### Changed

- Metadata schema 1.4 is the latest version: `upgrade` produces 1.4 (only `schema_version`
  changes) and new applications from the Builder start at 1.4. 1.0 to 1.3 documents stay valid.
- **Breaking (publish):** dynamic actions the runtime cannot run are refused: steps not allowed for
  their event, wrong targets, missing `alert` messages or `submit` buttons, `refresh` on
  `change`/`load`, and `execute_query` (#49; it stays refused, ADR-0022).
- **Breaking (publish):** query sources are no longer refused as "not supported yet"; they are
  described on the datasource, so a statement with a missing table or column, an untyped bind or
  a duplicate or unnamed column is a `catalog` issue, and an unreachable datasource answers 503
  (#123).
- **Breaking (publish):** a table report may only sort by columns in its `columns` list, and
  `settings.timezone` must be an exact IANA time zone name (#129).
- Workspace and web package version 0.4.0.

## [0.3.0] — 2026-12-12 — Visual Builder MVP (Phase 2)

### Added

- Builder: create an application (name, slug, id, theme, time zone, locale, sign-in) as draft r1
  with a home page and a menu; slug and id messages come from the server (E08-002, #30).
- Builder: page list with number, name, path, type and regions; add, edit, duplicate (new region
  ids, binds follow the page number) and delete pages, choose the home page; menu editor with
  type, entries, order, edit and remove. Every change is saved to the draft and validated by the
  server; the Builder adds warnings for unreachable pages, an empty menu and pages without
  regions (E08-003, #31).
- Builder: publish with a confirmation step, rollback to a superseded revision from the version
  history, and a read-only Metadata tab with the YAML of the version being edited (E08-010, #38).
- `If-Match` on `PUT /api/v1/applications/{slug}/draft` and `POST /api/v1/applications/{slug}/publish`:
  a metadata checksum the save or publish must start from; a mismatch is `412
  precondition_failed` and changes nothing (ADR-0017). Optional; clients without it are unchanged.
- Playwright spec `05-builder`: create, duplicate slug, pages, publish, edit, publish, rollback.
- Page Designer at `/builder/apps/{slug}/pages/{id}`, opened from the page list (ADR-0018):
  - palette with Layout, Data, Items and Actions built from the schema's enums (generated by
    `npm run gen:types` into `schema-enums.generated.ts`, checked in CI); each entry says where it
    goes for the current selection or why it cannot be added, and fills in valid defaults (E08-004, #32);
  - canvas that is the runtime `PageRenderer` with selection outlines, checked against the runtime
    markup by a snapshot test (E08-005, #33);
  - component tree (regions with their child regions, items and buttons; validations; dynamic
    actions) synced with the canvas through `?sel=`, with move up/down and remove, refused while a
    validation or dynamic action still uses the component (E08-006, #34).
- Playwright spec `06-page-designer`: add a text item, see it on the canvas and in the tree, reload,
  move and remove it.
- Page Designer property inspector (E08-007, #35, ADR-0019): General, Appearance, Source, Behavior,
  Security and Advanced tabs generated from the JSON Schema (`schema-properties.generated.ts`, checked
  in CI); editors from types, enums and patterns; inline checks in the browser, then the whole tab
  is checked against the schema and cross-field rules before the server validates the draft;
  datasource, table and column pickers from schema discovery, with a text fallback.
- Page Designer drag and drop (E08-008, #36): palette rows and components dragged onto drop zones
  that accept them (items only into form regions, regions on the page or into containers); the
  palette buttons and move up/down remain the keyboard alternative.
- Draft preview (E08-009, #37) at `/builder/apps/{slug}/pages/{id}/preview` with desktop, tablet and
  mobile widths; the framed page `/preview/{slug}/{id}` is readable only with `apps:read`, so runtime
  users never see a draft, and only it may be framed by the same origin.
- Playwright spec `07-inspector-dnd-preview`: drag a text item in, edit its label and reload, a
  refused value, preview at three widths, no draft preview for a runtime user.
- Page Designer undo and redo (E08-011, #40, ADR-0020): snapshots of the whole draft per application
  and browser tab, saved back through the validated `If-Match` save, so undo restores the exact
  previous metadata; a change made elsewhere clears the history. Keyboard shortcuts Ctrl/⌘+Z,
  Ctrl/⌘+Shift+Z (Ctrl+Y), Ctrl/⌘+D (duplicate, with fresh names and ids), Delete and Ctrl/⌘+S, with
  Duplicate and Undo/Redo buttons as the accessible path.
- Compare two revisions (E08-013, #41, FR-APP-004) at `/builder/apps/{slug}/diff`: pages, regions,
  items, buttons, validations, dynamic actions, datasources and menu added, changed (with the
  changed properties) or removed, keyed by id, then the YAML text diff in hunks.
- CRUD page generator (E08-012, #39, ADR-0020): `POST /api/v1/applications/{slug}/generate`
  (`apps:write`, optional `If-Match`) adds a report page, a form page, a menu entry and table LOVs
  for single-column foreign keys to the draft from a table with a single-column primary key; it can
  declare the datasource with a `RUSTAPEX_DB_*` secret (other secrets are refused). Builder wizard
  "Generate from table" and `rustapex app generate <slug> --table <t>`.
- Schema discovery reports `has_default`, `generated` and `references` (single-column foreign key)
  for each column (additive).
- Playwright spec `08-generator-undo-diff`: generate pages from `purchase_requests` in a new
  application, undo and redo an edit, diff r1 against r2, publish and create a record through the
  generated form.

### Changed

- Workspace and web package version 0.3.0.

## [0.2.0] — 2026-12-11 — Runtime MVP (Phase 1)

### Added

- Runtime metadata cache (E04-010, #14, ADR-0016): published definitions are cached per server
  process; publish, rollback and archive notify every replica through `pg_notify`, entries older
  than `RUSTAPEX_METADATA_CACHE_TTL_MS` (default 5000) are revalidated against the published
  checksum. A cached page request needs no metadata query (benchmark: 51 → 2 statements for 50
  requests).
- `rustapex init <dir>` scaffolds an application project: `app.yaml`, Compose file, `.env.example`,
  README and a GitHub Actions workflow that validates the metadata (E10-001, #28).
- Purchase Request reference application (E04-014, #102, Phase 1 acceptance):
  `examples/purchase-request/{schema.sql,setup.sh,README.md}` with 40 demo requests, three roles
  and demo users; API acceptance test `tests/purchase_request.rs`.
- Browser end-to-end tests with Playwright in `tests/e2e` (sign-in/out, report paging/sorting/search,
  create/update/delete with validation, role-based 403), run in the compose CI job with traces and
  screenshots uploaded on failure (E01-009, #29).

- Metadata schema 1.1: report regions can read from a query source, either SQL text
  (`type: sql`, PostgreSQL dialect) or the database-neutral `query_builder`. SQL is parsed and
  refused unless it is a single safe query; `:P{n}_{ITEM}` binds must name an item on the page;
  builders render to quoted identifiers and positional parameters with golden SQL tests. 1.0
  documents stay valid and `rustapex_metadata::upgrade` migrates 1.0 → 1.1 as a no-op. Query
  sources are saved and validated but not published or executed yet (E03-011, #9, ADR-0015).
- Typed values (`rustapex_db::Value`) and parameterised `query`/`execute` on the adapter contract;
  PostgreSQL implementation with exact decimals, dates, timestamps, UUID, JSON, untyped NULL,
  `max_rows` truncation and classified constraint errors (E05-004, #3).
- `NamedQuery`: APEX-style `:P10_ITEM` bind variables rewritten to positional parameters, ignoring
  literals, identifiers, comments and dollar-quoted bodies (E05-004).
- Application datasources: lazy pools per `RUSTAPEX_DB_*` secret, `GET /api/v1/applications/{slug}/datasources`
  test-connection endpoint, datasource health in `/ready` (informational) (E05-011, #2).

- Transactions on the adapter contract (`begin` → `query`/`execute` → `commit`/`rollback`,
  rolled back when dropped) with a transaction-local statement timeout and `Timeout` error (E05-008, #6).
- Schema discovery: `list_tables` (tables and views, system schemas excluded) and
  `GET /api/v1/applications/{slug}/datasources/{name}/tables[/{table}]` (E05-005, #5).
- Publish and rollback verify every referenced table and column against the live datasource
  catalogue; mismatches are `catalog` issues (422) with exact paths, an unreachable datasource
  is 503 (E05-009, #4).

- `rustapex-data` crate: `FormAccess` CRUD by primary key (writable-column allowlist, primary key
  never updated, defaults/identity values returned) and `ReportAccess` paging, sorting and filtering
  on allowlisted columns; value coercion by catalogue type (E05-006, E05-007, #7, #8).
- `GET /api/v1/runtime/apps/{slug}/regions/{region}/rows` — read-only report rows with `page`,
  `page_size` (≤ 1000), `sort`, `filter=column:op:value`, `total` (E05-007).
- `PlatformAuditSink`: application data changes recorded in `audit_logs` with old/new values (ADR-0010).

- `rustapex-auth` crate: platform users (unique case-insensitively), Argon2id password hashing with
  OWASP parameters, rehash on login, password policy, timing-equalised unknown-user checks
  (E07-001, E07-002, #18, #19).
- Server-side sessions: 256-bit tokens stored as SHA-256, idle and absolute expiry, rotation,
  revocation on logout / password reset / disable / forced sign-out; `__Host-` cookie helpers;
  `GET /api/v1/auth/session`, `POST /api/v1/auth/logout` (E07-004, #21).
- CLI `rustapex user create|list|disable|enable|reset-password|sign-out` (passwords via stdin only);
  one-time initial user via `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME`/`_PASSWORD`; expired sessions purged
  at start-up.
- Migration `20261209000001_users_sessions`.

- Sign-in: `POST /api/v1/auth/login` (generic `401 invalid_credentials` for every failure, replaces
  any existing session) and a web `/login` page; protected runtime pages redirect there and back
  (E07-003, #20). The runtime shows the signed-in user and a sign-out button.
- CSRF protection: session-bound `X-CSRF-Token` for state-changing requests with a session cookie,
  Origin / `Sec-Fetch-Site` check for all state-changing requests (E07-007, #24).
- Sign-in throttling per username and per client IP with exponential back-off, global per-IP rate
  limit, `429` + `Retry-After`; `RUSTAPEX_TRUSTED_PROXIES`, `RUSTAPEX_ALLOWED_ORIGINS`,
  `RUSTAPEX_RATE_LIMIT_PER_SECOND`, `RUSTAPEX_RATE_LIMIT_BURST` (E07-008, #27). ADR-0011.
- Security event audit: `login`, `login_failed`, `logout`, `access_denied`, `session_revoked`, with
  IP, user agent and correlation id (E07-011, #26).

- RBAC (E07-005, #22): platform roles `ADMIN`, `DEVELOPER`, `AUDITOR` on the platform API and
  Builder; application roles synchronised from the published metadata on publish and rollback
  (retired, not deleted, when a version drops them) and assigned per user through
  `GET/PUT/DELETE /api/v1/applications/{slug}/roles[/{role}/users/{username}]`; the last active
  administrator cannot be removed. Migration `20261211000001_rbac_api_tokens`. ADR-0012.
- Object authorization (E07-006, #23): pages, regions, items and buttons with an `authorization`
  are checked against the user's application roles on every request (any-of); hidden objects are
  stripped server-side, direct page and region-rows requests answer 401 / 403, and denials are
  audited with the user.
- Personal API tokens (E07-010, #25): `rpx_` tokens stored as SHA-256, scopes `apps:read`,
  `apps:write`, `roles:manage`, effective rights = scopes ∩ the owner's platform roles, default
  expiry 90 days (max 365), revocation; `GET/POST /api/v1/auth/tokens`,
  `DELETE /api/v1/auth/tokens/{id}` (session + CSRF only).
- CLI: `rustapex user grant|revoke <user> <ROLE>`, roles in `user list`,
  `rustapex token create|list|revoke`, `rustapex app roles|assign|unassign`; `RUSTAPEX_TOKEN` /
  `--token` for API commands.
- `RUSTAPEX_BOOTSTRAP_API_TOKEN` registers a non-expiring automation token for the bootstrap user
  (used by the Compose `seed` job); at every start the bootstrap user is granted `ADMIN` when no
  active administrator exists.
- Audit rows carry `actor_id`; events `platform_role_grant`, `platform_role_revoke`, `role_assign`,
  `role_unassign`, `roles_sync`, `api_token_create`, `api_token_revoke`.

- Validation engine (E04-012, #12): `required`, `min_length`, `max_length`, `greater_than`,
  `less_than`, `range`, `pattern` (whole-value match, linear-time `regex`, ≤ 500 characters) and
  `email`, with exact decimal and date comparison, one error per item and default messages in
  English and Indonesian (`settings.locale`). The same rules are served to the browser
  (`validation_rules`) for instant feedback.
- Format masks for numbers (`999G999D00`, locale separators) and dates (`DD-MON-YYYY`): values are
  formatted for display and parsed strictly on submit.
- Item binding (E04-007, #10): `GET /api/v1/runtime/apps/{slug}/page/state?path=&key=` binds a page to
  a record or to a new record (defaults) and keeps the canonical values server-side per session,
  application and page. Migration `20261212000001_page_session_state`.
- Page submit pipeline (E04-011, #11): `POST /api/v1/runtime/apps/{slug}/page/submit` with
  `{path, button, items}`: button, page and region authorization, refusal of changes to hidden,
  read-only, display-only or unauthorized items (403, audited), validation (`422 validation_failed`
  with per-item errors), create / update of changed columns / delete / cancel, audit with the user,
  redirect to the button's `target_page`. ADR-0013.
- Runtime forms with a table source are editable in the web app (`?key=` opens a record), validate
  in the browser and submit through a Server Action with the session's CSRF token.
- Report regions with data (E06-009, #16): rows with paging, column sorting and a search across the
  returned columns, state in the page URL (`{region}_page`, `{region}_sort`, `{region}_q`); report
  rows API takes `q` and returns row `keys` for regions with a `row_link`. ADR-0014.
- Metadata: `row_link: {page, label}` on report regions opens a row's record in a form page
  (`?key=`); publish checks the target page has a form region with a source.
- Table LOVs (E06-012, #17): `rustapex_data::LovAccess` (bounded, ordered by label, literal search),
  `lovs` in the page state (with the current value's label), `GET …/page/lov?path&item&search&limit`
  for long lists, a search box on long select/LOV items, and submit refuses values that are not in
  the item's table or static list (`422`, validation `lov`).
- Forms (E06-008, #15): delete is offered only for an existing record; required items carry
  `aria-required`.
- Runtime status codes (E04-009, #13): the web app's proxy checks every runtime document with
  `GET /api/v1/runtime/apps/{slug}/access?path=` before it streams and answers 404, 401 (with a
  sign-in link), 403, 500 and 503 with real status codes and a status page showing the request id.
  Runtime responses carry `x-request-id`, shared with the Rust server's logs; in-page error panels
  show it too.

### Changed

- `examples/purchase-request/app.yaml` 1.1.0: reads the real `purchase_requests` and `departments`
  tables, department is a table LOV, roles `APP_USER`/`APPROVER`/`FINANCE`. The hidden
  finance-approval items and their dynamic action were removed: dynamic actions arrive in Phase 3.

- Applications with `security.authentication: true` are now served to signed-in users (previously
  always 401); role-guarded objects are evaluated against the user's application roles.
- **Breaking:** the platform API accepts a signed-in session (with CSRF for writes) or a personal
  API token instead of the shared admin token; the Builder signs in through `/login` instead of
  HTTP Basic auth and forwards the user's session. ADR-0009 is superseded by ADR-0012.
- `SessionStore::revoke_user` takes the acting user (recorded in the `session_revoked` event).
- Compose pins the web container to `172.31.250.10` on a fixed `172.31.250.0/24` network so the
  server can trust exactly that proxy.
- Publishing requires the draft that was verified (checksum match); a draft edited during
  verification is refused with 409.
- **Breaking:** publish and validate refuse validation parameters that are missing or of the wrong
  kind (`min > max`, non-numeric limits, patterns that do not compile or use backreferences /
  look-around), unsupported format masks or masks that do not fit the item type, duplicate button
  names on a page (previously per region) and more than one form region with a source per page.
- `pattern` validations match the whole value (previously undefined).
- A database constraint violation during a data change answers 409 instead of 500.
- **Breaking:** submitting a select or LOV item with a value that is not in its list is refused
  (`422`, validation `lov`); previously any value the column accepted was saved.
- Runtime documents for a missing app or page now answer 404, and protected apps 401 for anonymous
  visitors (previously 200 with an in-page message or a redirect from inside the stream).
- Rust toolchain 1.100 (`rust-toolchain.toml`, server Dockerfile); unused `subtle` workspace
  dependency removed. Workspace and web package version 0.2.0.

### Removed

- **Breaking:** `RUSTAPEX_ADMIN_TOKEN` (server, web, CLI) and `RUSTAPEX_BUILDER_PASSWORD`. A server
  that still has `RUSTAPEX_ADMIN_TOKEN` set logs a warning and ignores it. Upgrade: set
  `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME` to an existing user (it becomes `ADMIN` on start) or run
  `rustapex user grant <user> ADMIN`, then create a token with `rustapex token create`.

### Fixed

- `rustapex-db-postgres` now rebuilds when a migration is added (`build.rs` `rerun-if-changed`),
  so stale builds can no longer miss new migrations.

### Security

- serde 1.0.229 was yanked; updated to 1.0.230.
- Data changes are audited before commit; if the audit record cannot be written the change is
  rolled back (ADR-0010).
- serde_json 1.0.154 → 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650 and a map-key advisory).
- `Dialect::quote_ident`: the single function allowed to put identifiers into generated SQL
  (exact quoting, embedded quotes doubled, empty/NUL/over-long names rejected) (E05-009).
- Datasource secrets must start with `RUSTAPEX_DB_` (metadata validation and server), so
  applications can never reference platform secrets such as `DATABASE_URL`.

## [0.0.1] — WP-00 Project Foundation

### Added

- Cargo workspace: `rustapex-core`, `rustapex-metadata`, `rustapex-db`, `rustapex-db-postgres`,
  `rustapex-server`, `rustapex-cli` (binary `rustapex`).
- Metadata schema v1.0 (JSON Schema 2020-12), typed Rust model, semantic validation, canonical
  SHA-256 checksum, YAML/JSON import and export.
- Platform database migration: workspaces, applications, application versions (one draft, one live,
  immutable after publish), append-only audit log.
- HTTP server: `/health`, `/ready`, platform API (create, draft, publish, rollback, archive, export,
  validate) protected by an admin bearer token, runtime API serving published metadata with
  server-side authorization filtering, security headers and request IDs.
- CLI: `server`, `db migrate`, `app validate|import|export|publish|rollback|list`, `schema`, `doctor`.
- Next.js web app: runtime UI rendering pages through an allowlisted component registry, read-only
  Builder dashboard behind HTTP Basic auth, TypeScript types generated from the JSON Schema.
- Examples: `hello-world`, `purchase-request`.
- Docker images (distroless server, Next.js standalone web), Docker Compose stack with health checks
  and idempotent sample seed.
- GitHub Actions CI with an end-to-end Docker Compose smoke test; cargo-deny; Dependabot.
- Documentation: product vision, FRS, architecture, metadata schema, ERD, Page Designer, security,
  deployment, AI architecture, ADR-0001…0009.

[Unreleased]: https://github.com/iwanhe/rustapex/compare/v0.7.0...HEAD
[0.7.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.7.0
[0.6.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.6.0
[0.5.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.5.0
[0.4.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.4.0
[0.3.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.3.0
[0.2.0]: https://github.com/iwanhe/rustapex/releases/tag/v0.2.0
