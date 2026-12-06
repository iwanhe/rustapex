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
| `RUST_LOG` | `info,tower_http=info,sqlx=warn` | Log filter. |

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
| `GET /ready` | DB reachable **and** all migrations applied | readiness, load-balancer checks |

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
