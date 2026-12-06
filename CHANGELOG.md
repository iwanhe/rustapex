# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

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
