# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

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

### Changed

- Publishing requires the draft that was verified (checksum match); a draft edited during
  verification is refused with 409.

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
