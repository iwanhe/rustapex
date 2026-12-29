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
export RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME=admin RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD=dev-password-123
export RUSTAPEX_BOOTSTRAP_API_TOKEN=rpx_$(openssl rand -hex 32)
export RUSTAPEX_TOKEN=$RUSTAPEX_BOOTSTRAP_API_TOKEN    # used by `rustapex app …`
createdb -h localhost -U postgres rustapex

cargo run -p rustapex-cli -- server --migrate                       # terminal 1
cargo run -p rustapex-cli -- app import examples/hello-world/app.yaml --publish
cargo run -p rustapex-cli -- app import examples/purchase-request/app.yaml

npm install
npm run dev                                                          # terminal 2
```

Open <http://localhost:3000/apps/hello> and <http://localhost:3000/builder> (sign in as `admin` /
`dev-password-123`; the bootstrap user holds the ADMIN platform role).

## Platform users

```bash
echo 'a-long-password' | cargo run -q -p rustapex-cli -- user create budi --email budi@example.com --password-stdin
cargo run -q -p rustapex-cli -- user list
cargo run -q -p rustapex-cli -- user disable budi          # also ends all of budi's sessions
echo 'a-new-long-password' | cargo run -q -p rustapex-cli -- user reset-password budi --password-stdin
cargo run -q -p rustapex-cli -- user sign-out budi         # forced sign-out
cargo run -q -p rustapex-cli -- user grant budi DEVELOPER   # platform roles: ADMIN, DEVELOPER, AUDITOR
cargo run -q -p rustapex-cli -- user revoke budi DEVELOPER

# Personal API tokens (secret printed once; scopes apps:read, apps:write, apps:deploy, roles:manage, webhooks:manage, audit:read, data:api)
cargo run -q -p rustapex-cli -- token create budi --name laptop --scope apps:read --scope apps:write
cargo run -q -p rustapex-cli -- token list budi
cargo run -q -p rustapex-cli -- token revoke <token-id>

# Application roles (through the API; needs roles:manage, i.e. an ADMIN token)
cargo run -q -p rustapex-cli -- app roles purchase-request
cargo run -q -p rustapex-cli -- app assign purchase-request APPROVER budi
cargo run -q -p rustapex-cli -- app unassign purchase-request APPROVER budi
# User attributes, which row policies compare with (same permission; no value removes it)
cargo run -q -p rustapex-cli -- app set-attribute purchase-request budi department IT OPS
cargo run -q -p rustapex-cli -- app attributes purchase-request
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
| RBAC | `crates/rustapex-server/tests/rbac.rs` | role matrix for pages/regions/items/buttons, assignment changes, roles per published version, platform roles, last administrator, bootstrap, token scopes/expiry/revocation, Builder session + CSRF |
| API | `crates/rustapex-server/tests/api.rs` | probes, token auth, full lifecycle with draft isolation and rollback, export round trip, idempotent import, DB-enforced immutability, append-only audit, runtime auth and server-side filtering |
| Renderer | `apps/web/src/components/renderer/*.test.tsx` | registry allowlist, HTML escaping, items/LOV/report/buttons/layout |
| Metadata cache | `crates/rustapex-server/tests/metadata_cache.rs` | cache hits, invalidation on publish/rollback/archive, other replicas (notification and TTL bound), statement-count benchmark |
| Purchase Request | `crates/rustapex-server/tests/purchase_request.rs` | the reference app end to end at the API level: report, LOV, validation, CRUD with audit, role-based 403 with audit, sign-out |
| CLI | `crates/rustapex-cli/tests/init.rs` | `rustapex init` output validates; a second run refuses to overwrite |
| Compose | `.github/workflows/ci.yml` (`compose` job) | full stack start-up, seed idempotency, runtime and builder reachable |
| Browser E2E | `tests/e2e` (Playwright, run in the `compose` job) | Purchase Request in Chromium: sign-in/out, report, create/update/delete, roles. See [`tests/e2e/README.md`](../tests/e2e/README.md) |

## Working on the metadata schema

See [CONTRIBUTING.md](../CONTRIBUTING.md#changing-the-metadata-schema). Always regenerate the
TypeScript types with `npm run gen:types`.

## Useful API calls

```bash
H="Authorization: Bearer $RUSTAPEX_TOKEN"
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
# report rows (anonymous for public apps; signed-in apps need the session cookie): page, page_size, sort (-col = desc), filter=col:op:value, q, columns=a,b, total
curl -s 'localhost:8080/api/v1/runtime/apps/reports/regions/requests/rows?sort=-amount&filter=department:eq:IT&total=true' | jq
curl -s 'localhost:8080/api/v1/runtime/apps/hello/page?path=/about' | jq
# application REST API (E11-001): a token with the data:api scope; the OpenAPI document describes the rest
curl -s -H "Authorization: Bearer $DATA_TOKEN" localhost:8080/api/v1/rest/purchase-request/openapi.json | jq .paths
curl -s -H "Authorization: Bearer $DATA_TOKEN" 'localhost:8080/api/v1/rest/purchase-request/purchase_requests?sort=-amount&total=true' | jq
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
