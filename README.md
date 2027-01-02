# RustAPEX

**An open-source, metadata-driven enterprise application platform.**
Build enterprise applications visually. Run them on Rust. Connect to any database.

RustAPEX is a low-code / high-productivity platform inspired by Oracle APEX, redesigned around a
modern, open, database-agnostic and AI-ready architecture. Applications are **versioned,
schema-validated metadata**; a single Rust runtime serves any number of them.

> **Status: `0.7.0` — Security, Integration & Jobs.** Applications are built in the browser
> (pages, menu, Page Designer, CRUD generator, publish and roll back) and run with sign-in, roles,
> row policies, real PostgreSQL data, validation, LOVs, dynamic actions, approval workflows, audit
> and a REST API, deployed from Git with environments, approval and rollback. They can read Oracle
> data, start from an Oracle APEX export, and be drafted with AI (off by default, never
> published). 0.7.0 added separate read and write row policies with a Builder screen, REST
> endpoints that write records and run approvals, scheduled application jobs, and webhook
> retention and rate limits. The beta is next ([roadmap](ROADMAP.md)). Not for production use yet.

## What works today

| Capability | Where |
|---|---|
| Metadata schema v1 (JSON Schema 2020-12) with semantic validation | [`schema/metadata/v1`](schema/metadata/v1/application.schema.json), [`docs/METADATA-SCHEMA.md`](docs/METADATA-SCHEMA.md) |
| Platform database: workspaces, applications, immutable versions, append-only audit | [`migrations/`](migrations), [`docs/ERD.md`](docs/ERD.md) |
| Draft → publish → rollback lifecycle, idempotent import, YAML/JSON export | `rustapex app …`, `/api/v1/applications` |
| Runtime API serving only published metadata, with server-side authorization filtering | `/api/v1/runtime` |
| Next.js runtime UI rendering pages from metadata via an allowlisted component registry | `apps/web` → `/apps/{slug}` |
| Builder: applications, pages and menu, Page Designer (palette, canvas, tree, inspector, drag and drop, preview with data, undo/redo), CRUD generator with master-detail, revision diff, publish and rollback, behind sign-in | `apps/web` → `/builder`, `rustapex app generate`, [`docs/PAGE-DESIGNER.md`](docs/PAGE-DESIGNER.md) |
| Users, sessions, CSRF, rate limits; platform and application roles; personal API tokens | `rustapex user …`, `rustapex token …`, [`docs/SECURITY.md`](docs/SECURITY.md) |
| Approval workflows: submit, approve, reject, return, cancel, conditional and sequential routing, history, delegation and SLA, task inbox | `/apps/{slug}/inbox`, [`docs/adr/0024-workflow-engine.md`](docs/adr/0024-workflow-engine.md) |
| Row policies for reading and writing with a Builder *Security* tab, audit viewer, interactive reports (filters, column chooser, saved settings) | [`docs/adr/0047-read-and-write-row-policies.md`](docs/adr/0047-read-and-write-row-policies.md), `/builder/audit`, [`docs/adr/0030-interactive-reports.md`](docs/adr/0030-interactive-reports.md) |
| Background and scheduled application jobs with a Builder *Jobs* screen, approval emails, webhooks with SSRF protection, retention and rate limits | `rustapex server --job-workers`, `rustapex jobs`, [`docs/adr/0049-application-jobs.md`](docs/adr/0049-application-jobs.md), [`docs/adr/0028-webhooks-and-outbound-http.md`](docs/adr/0028-webhooks-and-outbound-http.md) |
| REST API: generated resources and versioned custom endpoints that read, write, run approvals or queue jobs, OpenAPI 3.1 per application | `/api/v1/rest/{slug}`, [`docs/METADATA-SCHEMA.md`](docs/METADATA-SCHEMA.md) |
| Deployment: schema migration chain, packages, environments, promotion with approval for production, rollback, reusable Git workflow | `rustapex app migrate`, `package`, `deploy`, `promote`, `approve`, [`examples/git-deploy`](examples/git-deploy), [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) |
| Releases: images on GHCR, CLI binaries, Helm chart, CycloneDX SBOMs, keyless signatures | [`docs/RELEASING.md`](docs/RELEASING.md), [`deploy/helm/rustapex`](deploy/helm/rustapex) |
| Prometheus metrics, OpenTelemetry tracing, k6 benchmark, OpenAPI document of the platform API | `RUSTAPEX_METRICS_BIND`, [`docs/BENCHMARKS.md`](docs/BENCHMARKS.md), [`docs/api/openapi.json`](docs/api/openapi.json) |
| Editable grids, file upload and storage, charts and KPIs, tabs, cards and modals, themes, action plugins over HTTP | [`docs/adr/0037-editable-grids-and-file-storage.md`](docs/adr/0037-editable-grids-and-file-storage.md), [`docs/adr/0038-dashboards-layout-regions-and-themes.md`](docs/adr/0038-dashboards-layout-regions-and-themes.md), [`docs/adr/0039-action-plugins-over-http.md`](docs/adr/0039-action-plugins-over-http.md) |
| Oracle datasources, read-only: reports, interactive reports, charts, KPIs, cards and lists of values over Oracle tables (23ai and 21c tested) | [`docs/adr/0041-oracle-adapter.md`](docs/adr/0041-oracle-adapter.md) |
| AI drafts of applications and pages through the API, `rustapex app ai` and the Builder, with a diff to review; off by default, never published | [`docs/adr/0042-ai-drafts.md`](docs/adr/0042-ai-drafts.md), [`docs/adr/0043-ai-review-in-the-builder.md`](docs/adr/0043-ai-review-in-the-builder.md) |
| Oracle APEX migration: export analyzer with a report in five categories, importer to a valid draft, JSON report contract for APEX2NEXT | `rustapex apex analyze`, `import`, `check`, [`docs/APEX-MIGRATION.md`](docs/APEX-MIGRATION.md) |
| Purchase Request reference application: report, form, table LOV, validation, roles, audit | [`examples/purchase-request`](examples/purchase-request/README.md) |
| `/health` and `/ready` probes, Docker Compose stack, CI with an end-to-end smoke test and Playwright browser tests | [`deploy/`](deploy), [`.github/workflows`](.github/workflows), [`tests/e2e`](tests/e2e) |

## Quick start (Docker)

```bash
cp .env.example .env
# fill POSTGRES_PASSWORD, RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD (≥ 12 characters) and
# RUSTAPEX_BOOTSTRAP_API_TOKEN (`echo rpx_$(openssl rand -hex 32)`)
docker compose -f deploy/compose/compose.yaml --env-file .env up -d --build
```

Then open:

- <http://localhost:3000/apps/hello> — the sample application, rendered from metadata
- <http://localhost:3000/builder> — Builder dashboard (sign in as `admin` with `RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD`)
- <http://localhost:8080/ready> — server readiness

## Quick start (local development)

Prerequisites: Rust (the toolchain in `rust-toolchain.toml` installs automatically), Node.js 22+,
PostgreSQL 16+.

```bash
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/rustapex
export RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME=admin RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD=dev-password-123
export RUSTAPEX_BOOTSTRAP_API_TOKEN=rpx_$(openssl rand -hex 32)
export RUSTAPEX_TOKEN=$RUSTAPEX_BOOTSTRAP_API_TOKEN

cargo run -p rustapex-cli -- server --migrate          # http://localhost:8080
cargo run -p rustapex-cli -- app import examples/hello-world/app.yaml --publish

npm install
npm run dev                                            # http://localhost:3000
```

See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for tests, conventions and the full command list.

## The `rustapex` CLI

```text
rustapex server [--migrate]                 run the HTTP server
rustapex db migrate                         apply platform migrations
rustapex init <dir> [--slug s] [--name n]   scaffold an application project (app.yaml, Compose, CI)
rustapex app validate <files…>              validate metadata offline (exit 1 on errors)
rustapex app import <file> [--publish]      create or update an application (idempotent)
rustapex app export <slug> [-o file]        export published (or latest draft) metadata
rustapex app publish <slug>                 publish the current draft
rustapex app rollback <slug> --revision n   make an earlier revision live again
rustapex app migrate <files…> [--write|--check]  upgrade metadata to the latest schema version
rustapex app package [dir] [-o file]        build <slug>-<version>.rpx.json (metadata + SQL scripts)
rustapex app deploy <package>               run pending migrations and seed scripts, then publish
rustapex app deployments [slug]             list deployments, newest first
rustapex app promote <slug> --from <url>    deploy here the package live on another server
rustapex app approve|reject <id>            decide a pending deployment (approval environments)
rustapex app environment                    the server's environment and approval policy
rustapex app generate <slug> --table t      add report and form pages for a table to the draft (--detail: its detail rows)
rustapex app list                           list applications
rustapex app roles|assign|unassign <slug> …  application roles and assignments
rustapex user create|list|disable|enable|reset-password|sign-out   platform users
rustapex user grant|revoke <user> <ROLE>    platform roles (ADMIN, DEVELOPER, AUDITOR)
rustapex token create|list|revoke           personal API tokens
rustapex schema                             print the metadata JSON Schema
rustapex doctor                             check /health and /ready of a running server
```

## A metadata-defined application

```yaml
schema_version: "1.0"
application:
  id: app_hello
  name: Hello RustAPEX
  slug: hello
  version: 0.0.1
  security:
    authentication: false
pages:
  - id: home
    page_number: 1
    name: Home
    path: /
    regions:
      - id: welcome
        type: region
        title: Hello from RustAPEX
        text: This page was rendered from metadata.
```

## Architecture at a glance

```text
Browser ──► Next.js web app (Builder · Runtime UI)         apps/web
                │ server-side only (session cookie forwarded; no platform credential)
                ▼
            Rust server — Axum/Tokio, modular monolith     crates/rustapex-server
            ├─ Platform API   /api/v1/applications          (session or personal API token + platform role)
            ├─ Runtime API    /api/v1/runtime               (published metadata only)
            └─ Probes         /health /ready
                │
            Metadata engine — schema + semantic validation crates/rustapex-metadata
            Adapter layer — DatabaseAdapter trait          crates/rustapex-db(-postgres)
                ▼
            PostgreSQL — platform DB (metadata, versions, audit)
```

Details: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) · decisions: [`docs/adr/`](docs/adr).

## Documentation

| Document | Purpose |
|---|---|
| [Product vision](docs/PRODUCT-VISION.md) | Why RustAPEX exists, positioning, principles |
| [Functional requirements](docs/FRS.md) | FR/NFR catalogue with priorities and WP-00 status |
| [Architecture](docs/ARCHITECTURE.md) | Components, crates, request lifecycle |
| [Metadata schema](docs/METADATA-SCHEMA.md) | The application definition format |
| [ERD](docs/ERD.md) | Platform database model |
| [Page Designer](docs/PAGE-DESIGNER.md) | Builder UX specification (Phase 2) |
| [Security](docs/SECURITY.md) | Threat model, controls, release gate |
| [Deployment](docs/DEPLOYMENT.md) | Docker Compose, Kubernetes (Helm), configuration, environments |
| [Releasing](docs/RELEASING.md) | Release artifacts, cutting a release, verifying signatures |
| [Benchmarks](docs/BENCHMARKS.md) | Performance method, how to run it, results (NFR-001) |
| [Platform API](docs/api/openapi.json) | OpenAPI 3.1 document of the platform and runtime API (also `GET /api/v1/openapi.json`) |
| [AI architecture](docs/AI-ARCHITECTURE.md) | AI-assisted metadata generation |
| [Roadmap](ROADMAP.md) | Phases, milestones, acceptance criteria |

## Contributing

Contributions are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md). Please report security issues
privately as described in [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE). Applications you build with RustAPEX are yours; the license does not
require you to publish their source.

*Oracle and Oracle APEX are trademarks of Oracle and/or its affiliates. RustAPEX is an independent
project and is not affiliated with or endorsed by Oracle.*
