# Deployment

## MVP topology

Single node, Docker Compose: **PostgreSQL** + **RustAPEX server** + **web app** (+ a one-shot
`seed` job that imports the sample application).

```bash
cp .env.example .env    # set POSTGRES_PASSWORD, RUSTAPEX_ADMIN_TOKEN, RUSTAPEX_BUILDER_PASSWORD
docker compose -f deploy/compose/compose.yaml --env-file .env up -d --build
docker compose -f deploy/compose/compose.yaml --env-file .env ps
```

| Service | Image | Port (host) | Health |
|---|---|---|---|
| `postgres` | `postgres:17-alpine` | — (internal) | `pg_isready` |
| `server` | `deploy/docker/server.Dockerfile` (distroless, non-root) | `127.0.0.1:8080` | `rustapex doctor --health-only` |
| `web` | `deploy/docker/web.Dockerfile` (Next.js standalone, non-root) | `127.0.0.1:3000` | HTTP `/` |
| `seed` | same as `server` | — | exits 0 |

Start-up order: postgres healthy → server runs migrations (`server --migrate`) and becomes healthy →
`seed` and `web` start. Re-running `seed` is safe: an unchanged application is left untouched.

## Configuration

### Server (`rustapex server`)

| Variable | Default | Description |
|---|---|---|
| `DATABASE_URL` | — (required) | Platform database URL. Never logged. |
| `RUSTAPEX_BIND` | `0.0.0.0:8080` | Listen address. |
| `RUSTAPEX_MIGRATE` | `false` | Apply migrations at start-up (`--migrate`). |
| `RUSTAPEX_ADMIN_TOKEN` | unset | Platform API bearer token (≥ 32 chars). Unset disables the platform API. |
| `RUSTAPEX_LOG_FORMAT` | `pretty` (`json` in the image) | Log format. |
| `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME` / `RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD` | unset | Initial user created on first start when no users exist; ignored afterwards. Password from a secret, never logged. Empty values count as unset; a password without a username is a startup error. |
| `RUSTAPEX_TRUSTED_PROXIES` | empty | Comma-separated IPs/CIDRs whose `X-Forwarded-For` is believed (the web app, load balancers). Without it, every user behind a proxy shares one address for rate limits and audit. Compose sets the Docker network range. |
| `RUSTAPEX_ALLOWED_ORIGINS` | empty | Extra browser origins allowed to send state-changing requests directly to the server (same-host is always allowed). |
| `RUSTAPEX_RATE_LIMIT_PER_SECOND` / `RUSTAPEX_RATE_LIMIT_BURST` | `50` / `100` | Global per-client-IP request limit (`429` + `Retry-After`); `0` disables. Per instance. |
| `RUST_LOG` | `info,tower_http=info,sqlx=warn` | Log filter. |

### Application datasources

Each datasource in metadata names a secret, e.g. `connection_secret: RUSTAPEX_DB_PRIMARY`. Set
that variable on the **server** to a PostgreSQL URL. Only names starting with `RUSTAPEX_DB_` are
accepted. Pools are created lazily on first use (a database that is down never blocks start-up)
and shared per secret; a changed value takes effect after a restart.

```bash
RUSTAPEX_DB_PRIMARY=postgres://app_user:***@db.internal:5432/purchasing
```

Publishing an application verifies its tables and columns against the datasource, so the
datasource must be reachable at publish time (otherwise 503 `datasource_unavailable`).

Check connectivity with `GET /api/v1/applications/{slug}/datasources` (admin), which reports each
datasource as `ok` (with database name and server version) or `unavailable` — never the secret value.

### Web app

| Variable | Default | Description |
|---|---|---|
| `RUSTAPEX_API_URL` | `http://localhost:8080` | Rust server URL (server-side only). |
| `RUSTAPEX_ADMIN_TOKEN` | unset | Used server-side for Builder reads. |
| `RUSTAPEX_BUILDER_PASSWORD` | unset | Basic-auth password for `/builder`; unset disables the Builder. |

### CLI

| Variable | Description |
|---|---|
| `RUSTAPEX_URL` | Server base URL for `app` and `doctor` commands. |
| `RUSTAPEX_ADMIN_TOKEN` | Platform API token. |

## Probes

| Endpoint | Meaning | Use for |
|---|---|---|
| `GET /health` | Process is up; never touches the DB | liveness |
| `GET /ready` | DB reachable **and** all migrations applied; also lists application datasource pools (informational, never affects readiness) | readiness, load-balancer checks |

## Environment configuration and secrets

Environment-specific configuration never goes into application metadata. Datasources name a secret:

```yaml
datasources:
  primary:
    connection_secret: RUSTAPEX_DB_PRIMARY
```

and the actual value is supplied by the environment (env var, Docker/Kubernetes secret).

## Environments and promotion

```text
Development → QA → UAT → Production
```

Metadata flows through Git: export (`rustapex app export`) → pull request → CI validation
(`rustapex app validate`) → import + publish per environment (`rustapex app import --publish`) →
rollback with `rustapex app rollback --revision n`. Packaged deployments and environment promotion
are E10 (P1).

## Production notes

- Terminate TLS at a reverse proxy (Caddy, Nginx, Traefik, a cloud load balancer); expose only the
  web app and, if needed, the runtime API.
- Keep the platform API (`/api/v1/applications`, `/api/v1/metadata`) on an internal network.
- Back up the PostgreSQL volume; application versions and the audit log are the system of record.
- The server is stateless: scale horizontally behind a load balancer (migrations run once; extra
  replicas can start without `--migrate`).

## Deployment targets

| Target | Priority |
|---|---|
| Local development, Docker Compose, Linux server, VPS, cloud VM | P0 |
| Kubernetes, AWS, OCI, Azure | P1 |
| Windows native | P2 |
