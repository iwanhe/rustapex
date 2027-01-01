# Architecture Decision Records

Short records of decisions that shape the architecture. Format: context → decision → consequences.
Add a new numbered file for every new decision; supersede rather than rewrite old ones.

| ADR | Title | Status |
|---|---|---|
| [0001](0001-modular-monolith.md) | Modular monolith for the MVP | Accepted |
| [0002](0002-rust-axum-tokio-sqlx.md) | Rust backend on Axum, Tokio and SQLx | Accepted |
| [0003](0003-postgresql-platform-database.md) | PostgreSQL as platform database; other databases as adapters | Accepted |
| [0004](0004-versioned-metadata-document.md) | Application metadata as one versioned JSONB document | Accepted |
| [0005](0005-no-executable-metadata.md) | No executable code or raw HTML in metadata | Accepted |
| [0006](0006-single-nextjs-web-app.md) | One Next.js app for Builder, Runtime UI and Admin | Accepted |
| [0007](0007-apache-2-license.md) | Apache License 2.0 | Accepted |
| [0008](0008-sql-safety.md) | SQL safety: static platform SQL, bound parameters, no concatenation | Accepted |
| [0009](0009-interim-admin-authentication.md) | Interim admin authentication until E07 | Superseded by [0012](0012-rbac-and-personal-api-tokens.md) |
| [0010](0010-audit-before-commit.md) | Application data changes are audited before they are committed | Accepted |
| [0011](0011-sign-in-csrf-rate-limiting.md) | Sign-in through the web app, derived CSRF tokens, per-instance rate limits | Accepted |
| [0012](0012-rbac-and-personal-api-tokens.md) | Roles, object authorization and personal API tokens | Accepted |
| [0013](0013-page-submit-pipeline.md) | Server-side page state, validation and the page submit pipeline | Accepted |
| [0014](0014-runtime-data-regions-lov-status-pages.md) | Report and form data, table LOVs and runtime status codes | Accepted |
| [0015](0015-query-sources.md) | Query sources: validated SQL text and the query builder | Accepted; decision 4 superseded by [0022](0022-runtime-query-sources-and-cascading-lists.md) |
| [0016](0016-runtime-metadata-cache.md) | Runtime metadata cache with notifications and a TTL bound | Accepted |
| [0017](0017-builder-edits-and-if-match.md) | Builder edits as whole-document drafts, guarded by `If-Match` | Accepted |
| [0018](0018-page-designer-canvas.md) | Page Designer canvas on the runtime renderer, palette from the schema | Accepted |
| [0019](0019-inspector-drag-drop-preview.md) | Schema-driven inspector, constrained drag and drop, draft preview | Accepted |
| [0020](0020-undo-diff-crud-generator.md) | Undo and redo from draft snapshots, structural diff, server-side CRUD generator | Accepted |
| [0021](0021-dynamic-actions-and-optimistic-locking.md) | Dynamic actions as shared state rules, re-checked on submit; optimistic locking | Accepted |
| [0022](0022-runtime-query-sources-and-cascading-lists.md) | Runtime query sources, query lists of values and cascading lists | Accepted |
| [0023](0023-workflow-metadata.md) | Workflow metadata: a loop-free step graph over one table row | Accepted |
| [0024](0024-workflow-engine.md) | Workflow engine: locked, idempotent transitions over a pinned definition | Accepted |
| [0025](0025-workflow-sla-delegation.md) | Workflow due dates, escalation sweep and delegation windows | Accepted |
| [0026](0026-background-jobs.md) | Background jobs on a PostgreSQL queue: leases, backoff, schedules, trail | Accepted |
| [0027](0027-email-notifications.md) | Email notifications as background jobs, plain text only | Accepted |
| [0028](0028-webhooks-and-outbound-http.md) | Signed webhooks over a guarded outbound HTTP client | Accepted |
| [0029](0029-row-policies.md) | Row policies over user attributes, enforced on every path to the data | Accepted |
| [0030](0030-interactive-reports.md) | Interactive reports keep their view in the URL and save it per user | Accepted |
| [0031](0031-generated-rest-api.md) | Generated REST API from declared resources, with the runtime's authorization | Accepted |
| [0032](0032-custom-rest-endpoints.md) | Custom REST endpoints are versioned queries with bound parameters | Accepted |
| [0033](0033-deployment-packages.md) | Deployment packages with forward-only data-model migrations | Accepted |
| [0034](0034-environments-and-approved-deployments.md) | One server per environment, promotion of the same package, approval on the server | Accepted |
| [0035](0035-release-pipeline-and-helm-chart.md) | Releases from a maintainer's tag, signed keylessly, and a Helm chart without a database | Accepted |
| [0036](0036-observability-benchmark-and-platform-openapi.md) | Metrics on an internal port, OTLP traces, a k6 benchmark and an OpenAPI document built from the handlers | Accepted |
| [0037](0037-editable-grids-and-file-storage.md) | Editable grids saved in one transaction, and files stored by reference with signed links | Accepted |
| [0038](0038-dashboards-layout-regions-and-themes.md) | Dashboards read rows like reports, layout regions hold regions, and themes are tokens | Accepted |
| [0039](0039-action-plugins-over-http.md) | Action plugins are signed HTTP calls, declared in a manifest and granted by an administrator | Accepted |
| [0040](0040-preview-data-shared-undo-master-detail.md) | The preview reads data as its viewer would, undo covers the whole Builder, and the generator lists detail rows | Accepted |
| [0041](0041-oracle-adapter.md) | Oracle datasources go through Oracle's pure-Rust driver and are read-only | Accepted |
| [0042](0042-ai-drafts.md) | AI drafts metadata through a provider trait, the same validation, and a human save | Accepted |
| [0043](0043-ai-review-in-the-builder.md) | The Builder reviews an AI change as a diff, and the reviewed document is what is saved | Accepted |
| [0044](0044-apex-export-analyzer.md) | The APEX analyzer reads the SQL export without running it and reports in five categories | Accepted |
| [0045](0045-apex-importer.md) | The APEX importer writes a draft that always validates and lists what it left out | Accepted |
| [0046](0046-migration-report-contract.md) | The migration report is a versioned JSON contract with a schema, an example and a checker | Accepted |
| [0047](0047-read-and-write-row-policies.md) | Read and write row policies, operators and fixed values | Accepted |
| [0048](0048-writing-and-process-endpoints.md) | Writing and process REST endpoints run a declared process like a form submit | Accepted |
| [0049](0049-application-jobs.md) | Application jobs run a declared process on a schedule or from an endpoint | Accepted |
| [0050](0050-webhook-retention-and-rate-limits.md) | Webhook deliveries are kept for a retention period and sent within a rate limit | Accepted |

Template: [`0000-template.md`](0000-template.md).
