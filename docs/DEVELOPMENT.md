# Development Guide

## Prerequisites

| Tool | Version | Notes |
|---|---|---|
| Rust | pinned in `rust-toolchain.toml` | rustup installs it automatically |
| Node.js | 22+ | npm workspaces |
| PostgreSQL | 16+ | local install or `docker run -p 5432:5432 -e POSTGRES_PASSWORD=postgres postgres:17-alpine` |
| Docker (optional) | with Compose v2 | full stack |

## First run

```bash
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/rustapex
export RUSTAPEX_ADMIN_TOKEN=$(openssl rand -hex 32)
createdb -h localhost -U postgres rustapex

cargo run -p rustapex-cli -- server --migrate                       # terminal 1
cargo run -p rustapex-cli -- app import examples/hello-world/app.yaml --publish
cargo run -p rustapex-cli -- app import examples/purchase-request/app.yaml

npm install
RUSTAPEX_BUILDER_PASSWORD=dev npm run dev                            # terminal 2
```

Open <http://localhost:3000/apps/hello> and <http://localhost:3000/builder> (`admin` / `dev`).

## Platform users

```bash
echo 'a-long-password' | cargo run -q -p rustapex-cli -- user create budi --email budi@example.com --password-stdin
cargo run -q -p rustapex-cli -- user list
cargo run -q -p rustapex-cli -- user disable budi          # also ends all of budi's sessions
echo 'a-new-long-password' | cargo run -q -p rustapex-cli -- user reset-password budi --password-stdin
cargo run -q -p rustapex-cli -- user sign-out budi         # forced sign-out
```

Passwords are only read from stdin (never as arguments, which end up in shell history and process
lists). Policy: at least 12 characters, at most 1024 bytes, not blank, must not contain the username.

## Tests

```bash
# Rust unit + integration tests. Integration tests create one throw-away database per test
# (#[sqlx::test]) through DATABASE_URL, so the role needs CREATEDB.
DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres cargo test --workspace

npm run test          # Vitest + Testing Library (renderer, builder auth)
npm run typecheck     # next typegen && tsc
npm run lint
```

| Suite | Location | Covers |
|---|---|---|
| Metadata | `crates/rustapex-metadata/src/tests.rs` | examples valid, schema rejections (unknown types, scripts/HTML, inline URLs, injection-shaped identifiers), semantic checks, checksum stability |
| API | `crates/rustapex-server/tests/api.rs` | probes, token auth, full lifecycle with draft isolation and rollback, export round trip, idempotent import, DB-enforced immutability, append-only audit, runtime auth and server-side filtering |
| Renderer | `apps/web/src/components/renderer/*.test.tsx` | registry allowlist, HTML escaping, items/LOV/report/buttons/layout |
| Compose | `.github/workflows/ci.yml` (`compose` job) | full stack start-up, seed idempotency, runtime and builder reachable |

## Working on the metadata schema

See [CONTRIBUTING.md](../CONTRIBUTING.md#changing-the-metadata-schema). Always regenerate the
TypeScript types with `npm run gen:types`.

## Useful API calls

```bash
H="Authorization: Bearer $RUSTAPEX_ADMIN_TOKEN"
curl -s localhost:8080/ready | jq
curl -s -H "$H" localhost:8080/api/v1/applications | jq
curl -s -H "$H" -H 'content-type: application/yaml' --data-binary @examples/hello-world/app.yaml \
     localhost:8080/api/v1/metadata/validate | jq
curl -s -H "$H" -X POST localhost:8080/api/v1/applications/hello/publish | jq
curl -s -H "$H" 'localhost:8080/api/v1/applications/hello/export?format=yaml'
curl -s -H "$H" localhost:8080/api/v1/applications/purchase-request/datasources | jq
curl -s -H "$H" localhost:8080/api/v1/applications/purchase-request/datasources/primary/tables | jq
curl -s -H "$H" localhost:8080/api/v1/applications/purchase-request/datasources/primary/tables/purchase_requests | jq
curl -s localhost:8080/api/v1/runtime/apps/hello | jq
# report rows (public apps only until E07): page, page_size, sort (-col = desc), filter=col:op:value, total
curl -s 'localhost:8080/api/v1/runtime/apps/reports/regions/requests/rows?sort=-amount&filter=department:eq:IT&total=true' | jq
curl -s 'localhost:8080/api/v1/runtime/apps/hello/page?path=/about' | jq
```

Error responses always look like:

```json
{ "error": { "code": "invalid_metadata", "message": "metadata validation failed",
             "issues": [ { "kind": "schema", "path": "/pages/0/path", "message": "…" } ] } }
```

## Conventions

- Rust: Clippy clean with `-D warnings`; no `unwrap()` outside tests; one module per concern.
- SQL: static statements with `$n` binds only; lowercase; 3-space indentation in migrations.
- Migrations are append-only: never edit a migration that has been merged; add a new one.
- Web: data fetching in Server Components wrapped in `<Suspense>` and preceded by `connection()`;
  anything touching tokens imports `server-only`.
- Commits: Conventional Commits. Architecture decisions: new ADR in `docs/adr`.
