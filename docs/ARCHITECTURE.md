# Architecture

## Overview

```text
┌──────────────────────────── Browser ─────────────────────────────┐
│  Builder (/builder)          Runtime UI (/apps/{slug}/…)          │
└───────────────────────────────┬──────────────────────────────────┘
                                │ HTML / RSC
┌───────────────────── Next.js web app (apps/web) ─────────────────┐
│  Proxy: status pages for runtime documents (ADR-0014).           │
│  Server Components fetch from the Rust server, forwarding the    │
│  user's session cookie. Allowlisted component registry.          │
└───────────────────────────────┬──────────────────────────────────┘
                                │ JSON over HTTP
┌──────────────── Rust server (crates/rustapex-server) ────────────┐
│  Axum · Tokio · tower-http (request id, security headers, limits)│
│  ├─ Probes        /health  /ready                                │
│  ├─ Platform API  /api/v1/applications   /api/v1/metadata        │
│  ├─ Jobs API      /api/v1/jobs (read-only; workers in-process)   │
│  └─ Runtime API   /api/v1/runtime/apps/{slug}[/page?path=]       │
│                   …/page/state  …/page/submit  (ADR-0013)        │
│                   …/page/lov  …/regions/{id}/rows  …/access      │
├───────────────────────────────────────────────────────────────────┤
│  Metadata engine (rustapex-metadata): parse → JSON Schema →       │
│  semantic checks → canonical document + SHA-256                   │
│  Platform store (server::store): versions, publish, audit (SQLx)  │
│  Adapter layer (rustapex-db trait, rustapex-db-postgres, -oracle) │
└───────────────────────────────┬──────────────────────────────────┘
                                ▼
                   PostgreSQL — platform database
```

Planned layers that slot into the same process: **platform services** (security, workflow, audit,
jobs) and an **integration engine** (REST, database, events, webhooks), see the roadmap.

## Design decisions

The MVP is a **modular monolith** ([ADR-0001](adr/0001-modular-monolith.md)): one Rust process,
module boundaries enforced by crates. It is faster to build, simpler to deploy (no Kubernetes
needed), easier to test, and services can still be split later along crate boundaries.

All decisions: [`docs/adr/`](adr).

## Cargo workspace

| Crate | Responsibility | WP-00 |
|---|---|---|
| `rustapex-core` | Shared types (Slug), UUIDv7 identity, version | ✅ |
| `rustapex-metadata` | Typed application definition, JSON Schema + semantic validation, checksum, YAML/JSON I/O | ✅ |
| `rustapex-db` | `DatabaseAdapter` trait: health, table discovery, parameterised `query`/`execute`; typed `Value`s; `NamedQuery` (`:NAME` → positional); transactions in E05-008 | ✅ |
| `rustapex-db-postgres` | PostgreSQL adapter, connection pool, embedded platform migrations | ✅ |
| `rustapex-db-oracle` | Read-only Oracle adapter (E05-010, ADR-0041): Oracle's pure-Rust driver `oracledb` (no client libraries) on Tokio's blocking pool, own pool with acquire timeout, queries only, read-only transactions, `ALL_*` discovery; read-only `type: oracle` datasources in the runtime (schema 1.8) | ◐ |
| `rustapex-auth` | Platform users, Argon2id password hashing + policy, server-side sessions (hashed tokens, idle/absolute expiry, rotation, revocation), session cookie helpers | ✅ |
| `rustapex-workflow` | Workflow engine (E09-002): instances, tasks and the append-only event trail in the platform database; submit, approve, reject, return and cancel as locked, idempotent transactions; route conditions on the submitted row; status written to the subject row through a `SubjectResolver` | ✅ |
| `rustapex-jobs` | Background jobs (E11-004, ADR-0026): PostgreSQL queue claimed with `for update skip locked` under a lease, fenced completion, exponential backoff and dead jobs, slot schedules deduplicated across replicas, `job_events` trail, workers with handler timeouts | ✅ |
| `rustapex-outbound` | Outbound HTTP with SSRF protection (E11-003, ADR-0028): https only, optional host allowlist, non-public addresses refused as literals and after DNS, connection pinned to the checked address, no redirects or proxies, timeouts | ✅ |
| `rustapex-webhooks` | Outgoing webhooks (E11-003, ADR-0028): registrations per application, fan-out of workflow events through the job queue, Standard Webhooks signatures, delivery records, per-webhook rate limits and retention (E11-008, ADR-0050) | ✅ |
| `rustapex-mail` | Email (E11-005, ADR-0027): plain-text messages over SMTP (`lettre`, rustls), settings checked at start-up (no credentials without TLS), header-safe single-line values, approval-request template, in-memory mailer for tests | ✅ |
| `rustapex-plugins` | Action plugins (E12-001, ADR-0039): manifest model and checks (semver compatibility, permissions, hosts, typed inputs), install/grant/rotate store with audit, publish-time checks of `plugin` steps, invocations queued as signed `plugin.invoke` jobs with the grant read again before each request | ✅ |
| `rustapex-storage` | File storage (E06-015, ADR-0037): local directory and S3-compatible backends (Signature Version 4, MinIO), content sniffing that refuses programs and markup, ClamAV `INSTREAM` hook that fails closed, HMAC-signed expiring download links | ✅ |
| `rustapex-data` | Data engine: `FormAccess` (CRUD by primary key, writable-column allowlist, audit before commit) and `ReportAccess` (paging, sort/filter allowlist); value coercion by catalogue type; validation engine (`validate`) shared with the browser as client rules; row rules every plan requires (ADR-0029) | ✅ |
| `rustapex-server` | HTTP server, platform store, datasource registry, platform audit sink, platform + runtime + auth API, security middleware (client context, rate limit, `access_denied` audit, CSRF), probes | ✅ |
| `rustapex-ai` | AI drafts of metadata (E13-001, ADR-0042): `Provider` trait with Anthropic (official SDK, streaming, cached instructions, server-side fallbacks), OpenAI-compatible and fake providers; the validate-guard-correct loop (schema, semantic and catalogue issues back to the model with their paths, three attempts); guards on what AI may not change | ◐ |
| `rustapex-apex` | Oracle APEX migration (E13-002, E13-003, ADR-0044, ADR-0045): reads an APEX SQL export (one file or split) without running it, maps each component to RustAPEX, writes the migration report (JSON `rustapex-apex-analysis` v1 with its JSON Schema in `schema/apex-analysis/v1`, ADR-0046; Markdown) in five categories, and imports the export as a draft that always validates, with SQL rewritten to binds | ◐ |
| `rustapex-cli` | `rustapex` binary: server, migrations, metadata tooling | ✅ |

Crates from the blueprint that are added **when their epic starts** (an empty crate adds build time
and no value): `runtime`, `renderer`, `components`, `security`, `auth`,
`session`, `actions`, `validation`, `workflow`, `rest`, `audit`, `storage`,
`observability`, `schema`. Today the JSON Schema lives in `/schema` and is embedded by
`rustapex-metadata`; audit writes live in the platform store.

## Repository layout

```text
rustapex/
├── crates/            Rust workspace members
├── apps/web/          Next.js: Builder + Runtime UI (ADR-0006)
├── schema/metadata/   JSON Schema — the metadata contract
├── migrations/        Platform database migrations (embedded into the binary)
├── examples/          Sample applications (hello-world, purchase-request)
├── deploy/            Dockerfiles and Docker Compose
├── docs/              Specifications, ADRs
└── .github/           CI, templates, Dependabot
```

## Metadata lifecycle

```text
YAML/JSON ──parse──► JSON value ──JSON Schema──► typed model ──semantic──► canonical JSON + sha256
                                                                                │
             POST /applications (r1 draft) · PUT /{slug}/draft (replace or new revision)
                                                                                ▼
   draft ──publish──► published ──(next publish)──► superseded ──rollback──► published
```

- At most **one draft** and **one published** version per application (partial unique indexes).
- Published and superseded versions are **immutable** — enforced by a database trigger, not only by
  application code.
- Saving a document identical to the open draft or the live version is a **no-op**, so imports are
  idempotent.
- The runtime only ever reads the version referenced by `applications.published_version_id`.
- Publish and rollback verify the version against the datasource catalogue first; the publish
  carries the verified draft's checksum, so a draft edited mid-verification is refused (409).
- Saves and publishes may send `If-Match: "<checksum>"` of the version they start from; when it
  no longer matches, nothing changes and the answer is `412 precondition_failed` (ADR-0017).
  The Builder always sends it.

## Runtime request lifecycle

```text
User  ─► Web proxy  GET /apps/hello/about                 (x-request-id: kept or new UUID)
Proxy ─► Rust GET /api/v1/runtime/apps/hello/access?path=/about
     ◄─ 204 → render  |  401 / 403 / 404 / 5xx → status page with the request id (ADR-0014)
Web  ─► Rust GET /api/v1/runtime/apps/hello              (shell: navigation, page index)
Web  ─► Rust GET /api/v1/runtime/apps/hello/page?path=/about
Rust ─► resolve slug → published version only
     ─► session → application roles; application and page authorization (401 / 403)
     ─► strip regions, items and buttons the viewer's roles do not allow
     ◄─ page definition + revision + checksum
Web  ─► Rust GET …/page/state (form binding, table LOV entries) and …/regions/{id}/rows (reports)
Web  ─► PageRenderer → componentRegistry[region.type] → React (text always escaped)
```

Published definitions are cached in each server process ([ADR-0016](adr/0016-runtime-metadata-cache.md)):
publish, rollback and archive notify every replica through `pg_notify`, and an entry older than
`RUSTAPEX_METADATA_CACHE_TTL_MS` is revalidated against the published checksum. Sessions and roles
are still read per request.

## Data engine (`rustapex-data`)

```text
region source + items + catalogue ──► FormAccess   fetch / create / update / delete by primary key
                                  ├─► ReportAccess  page · sort · filter · search (allowlisted columns only)
item lov + catalogue ─────────────└─► LovAccess     bounded entries by label · search · exact lookup
```

- Writable columns = items with a `source` that are neither `read_only` nor `display_only`; the
  primary key is never updated; anything else in a request is rejected (`NotAllowed`).
- Values are coerced with the column's catalogue type before binding (`coerce_str`/`coerce_json`).
- Every change: lock old row → DML `returning` → audit (platform DB) → commit ([ADR-0010](adr/0010-audit-before-commit.md)).
- Report pages use offset paging with the primary key appended to `ORDER BY` for a stable order;
  `contains` filters escape LIKE wildcards; totals are opt-in.

## Save process ([ADR-0013](adr/0013-page-submit-pipeline.md))

```text
GET  …/page/state?path=&key=  → bind page to record (or new record), store canonical values in
                                page_session_state (per session, application, page)
POST …/page/submit {path, button, items}
  → session (401) → CSRF (403) → authorize page, button, regions (403, audited)
  → bind items: unknown 400, not changeable 403 (audited) → parse masks → validate
      ─invalid→ 422 validation_failed {items: [{item, validation, message}]}, nothing written
      │ valid
      ▼
    begin transaction → DML on changed writable columns (typed binds) → audit → commit
  → {operation, key, items, redirect}
```

The browser repeats the validations from `validation_rules` for instant feedback; the server's
result is authoritative. The web form calls a Server Action that forwards the session cookie and
the session's CSRF token.

## Dynamic SQL policy

SQLx compile-time checking is used for static platform queries; metadata-driven queries are dynamic.
The platform therefore separates static platform SQL, dynamic execution for application metadata,
typed parameter binding, SQL validation, query allowlisting and adapter abstraction. **Dynamic SQL
is never built by concatenating user or metadata values** ([ADR-0008](adr/0008-sql-safety.md)).

Cross-database queries use a declarative query builder that each adapter renders in its own
dialect; raw SQL sources declare their dialect explicitly:

```yaml
query:
  type: query_builder
  source: { table: employees }
  select: [employee_id, employee_name]
  filters:
    - { column: department_id, operator: equals, bind: P10_DEPARTMENT }
```

## Component rendering model

The frontend never receives arbitrary HTML from metadata. Metadata selects a component type from an
allowlist and configures it; `componentRegistry` maps each type to a React component. Unknown types
render a neutral placeholder. See [ADR-0005](adr/0005-no-executable-metadata.md).

## Frontend stack

Next.js (App Router, Cache Components), React, TypeScript (strict), Tailwind CSS. Planned with the
Builder: shadcn/ui, TanStack Query/Table, React Hook Form, Zod, designer state on the server with undo snapshots in `sessionStorage` (ADR-0020), React Flow
(workflow designer). TypeScript metadata types are **generated from the JSON Schema**
(`npm run gen:types`) and CI fails if they drift.
