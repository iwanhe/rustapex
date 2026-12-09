# RustAPEX

**An open-source, metadata-driven enterprise application platform.**
Build enterprise applications visually. Run them on Rust. Connect to any database.

RustAPEX is a low-code / high-productivity platform inspired by Oracle APEX, redesigned around a
modern, open, database-agnostic and AI-ready architecture. Applications are **versioned,
schema-validated metadata**; a single Rust runtime serves any number of them.

> **Status: `0.0.1` — WP-00 Project Foundation.** The metadata engine, platform database,
> versioned publish/rollback lifecycle, runtime API and metadata-driven rendering work end to end.
> Forms and reports render their structure; data binding, CRUD and sign-in arrive in the
> [Runtime MVP](ROADMAP.md). Not for production use yet.

## What works today

| Capability | Where |
|---|---|
| Metadata schema v1 (JSON Schema 2020-12) with semantic validation | [`schema/metadata/v1`](schema/metadata/v1/application.schema.json), [`docs/METADATA-SCHEMA.md`](docs/METADATA-SCHEMA.md) |
| Platform database: workspaces, applications, immutable versions, append-only audit | [`migrations/`](migrations), [`docs/ERD.md`](docs/ERD.md) |
| Draft → publish → rollback lifecycle, idempotent import, YAML/JSON export | `rustapex app …`, `/api/v1/applications` |
| Runtime API serving only published metadata, with server-side authorization filtering | `/api/v1/runtime` |
| Next.js runtime UI rendering pages from metadata via an allowlisted component registry | `apps/web` → `/apps/{slug}` |
| Read-only Builder dashboard (applications, version history) | `apps/web` → `/builder` |
| `/health` and `/ready` probes, Docker Compose stack, CI with an end-to-end smoke test | [`deploy/`](deploy), [`.github/workflows`](.github/workflows) |

## Quick start (Docker)

```bash
cp .env.example .env
# fill POSTGRES_PASSWORD, RUSTAPEX_ADMIN_TOKEN and RUSTAPEX_BUILDER_PASSWORD
# (e.g. `openssl rand -hex 32` for each)
docker compose -f deploy/compose/compose.yaml --env-file .env up -d --build
```

Then open:

- <http://localhost:3000/apps/hello> — the sample application, rendered from metadata
- <http://localhost:3000/builder> — Builder dashboard (user `admin`, password `RUSTAPEX_BUILDER_PASSWORD`)
- <http://localhost:8080/ready> — server readiness

## Quick start (local development)

Prerequisites: Rust (the toolchain in `rust-toolchain.toml` installs automatically), Node.js 22+,
PostgreSQL 16+.

```bash
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/rustapex
export RUSTAPEX_ADMIN_TOKEN=$(openssl rand -hex 32)

cargo run -p rustapex-cli -- server --migrate          # http://localhost:8080
cargo run -p rustapex-cli -- app import examples/hello-world/app.yaml --publish

npm install
RUSTAPEX_BUILDER_PASSWORD=dev npm run dev              # http://localhost:3000
```

See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for tests, conventions and the full command list.

## The `rustapex` CLI

```text
rustapex server [--migrate]                 run the HTTP server
rustapex db migrate                         apply platform migrations
rustapex app validate <files…>              validate metadata offline (exit 1 on errors)
rustapex app import <file> [--publish]      create or update an application (idempotent)
rustapex app export <slug> [-o file]        export published (or latest draft) metadata
rustapex app publish <slug>                 publish the current draft
rustapex app rollback <slug> --revision n   make an earlier revision live again
rustapex app list                           list applications
rustapex user create|list|disable|enable|reset-password|sign-out   platform users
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
                │ server-side only (admin token never reaches the browser)
                ▼
            Rust server — Axum/Tokio, modular monolith     crates/rustapex-server
            ├─ Platform API   /api/v1/applications          (admin token until E07)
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
| [Deployment](docs/DEPLOYMENT.md) | Docker Compose, configuration, environments |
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
