# Deployment

## MVP topology

Single node, Docker Compose: **PostgreSQL** + **RustAPEX server** + **web app** (+ a one-shot
`seed` job that imports the sample application).

```bash
cp .env.example .env    # set POSTGRES_PASSWORD, RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD, RUSTAPEX_BOOTSTRAP_API_TOKEN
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
| `RUSTAPEX_LOG_FORMAT` | `pretty` (`json` in the image) | Log format. |
| `RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME` / `RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD` | unset | Initial user created on first start when no users exist. Password from a secret, never logged. Empty values count as unset; a password without a username is a startup error. At every start, if no active user holds ADMIN, the bootstrap user (if it exists and is active) is granted ADMIN; this is also the upgrade path from the interim admin token. |
| `RUSTAPEX_BOOTSTRAP_API_TOKEN` | unset | Personal API token (`rpx_` + 64 hex) registered for the bootstrap user with scopes `apps:read`, `apps:write` and no expiry, for automation such as the Compose `seed` job. Stored as SHA-256 only; never logged. Revoke it with `rustapex token revoke` and unset it once no longer needed. |
| `RUSTAPEX_ENVIRONMENT` | `development` | Name of the environment this server serves (`qa`, `production` …), recorded on every deployment and shown by `rustapex app environment`. |
| `RUSTAPEX_DEPLOY_APPROVAL` | `none` | `required`: deployments and rollbacks wait for another user's approval, and applications cannot be created, saved, generated, published or archived directly (409 `protected_environment`). Use it in production. |
| `RUSTAPEX_TRUSTED_PROXIES` | empty | Comma-separated IPs/CIDRs whose `X-Forwarded-For` is believed (the web app, load balancers). Without it, every user behind a proxy shares one address for rate limits and audit. Compose sets the Docker network range. |
| `RUSTAPEX_ALLOWED_ORIGINS` | empty | Extra browser origins allowed to send state-changing requests directly to the server (same-host is always allowed). |
| `RUSTAPEX_RATE_LIMIT_PER_SECOND` / `RUSTAPEX_RATE_LIMIT_BURST` | `50` / `100` | Global per-client-IP request limit (`429` + `Retry-After`); `0` disables. Per instance. |
| `RUSTAPEX_WORKFLOW_SWEEP_SECONDS` | `60` | How often the job `workflow.escalate_overdue` (step `sla`) is scheduled. Every replica may schedule; each slot becomes one job. `0` schedules none from that replica ([ADR-0025](adr/0025-workflow-sla-delegation.md), [ADR-0026](adr/0026-background-jobs.md)). |
| `RUSTAPEX_JOB_WORKERS` | `2` | Background job workers on the replica. `0` runs and schedules no jobs there, for a web-only replica; at least one replica needs workers ([ADR-0026](adr/0026-background-jobs.md)). The workers also queue and run the applications' own jobs: every 30 seconds each replica queues the next slot of the published applications' scheduled jobs, once across replicas ([ADR-0049](adr/0049-application-jobs.md)). |
| `RUSTAPEX_JOBS_RETENTION_DAYS` | `30` | Succeeded jobs and their trail are deleted by the daily `jobs.prune` after this many days; dead jobs are kept. |
| `RUSTAPEX_WEBHOOK_RETENTION_DAYS` | `30` | Finished webhook deliveries (delivered, skipped or failed) are deleted by the daily `webhook.prune` after this many days without change; pending or retrying deliveries are kept ([ADR-0050](adr/0050-webhook-retention-and-rate-limits.md)). |
| `RUSTAPEX_WEBHOOK_RATE_LIMIT_PER_MINUTE` | `60` | Requests per minute a webhook receives when it sets no `rate_limit_per_minute` of its own (1–600). Deliveries over the limit wait for their slot and are sent later ([ADR-0050](adr/0050-webhook-retention-and-rate-limits.md)). |
| `RUSTAPEX_SMTP_URL` | — | SMTP server for email notifications: `smtp://host:port?tls=required` (STARTTLS) or `smtps://host:465`. Unset: no email is sent. The compose stack defaults to its Mailpit ([ADR-0027](adr/0027-email-notifications.md)). |
| `RUSTAPEX_SMTP_USERNAME` / `RUSTAPEX_SMTP_PASSWORD` | — | SMTP credentials; refused over an unencrypted connection and inside the URL. Never logged. |
| `RUSTAPEX_MAIL_FROM` | — | Sender, `Name <address>`; required with `RUSTAPEX_SMTP_URL`. |
| `RUSTAPEX_PUBLIC_URL` | — | The web app's public address, for the inbox link in emails (`https://apps.example.com`). |
| `RUSTAPEX_OUTBOUND_ALLOWED_HOSTS` | empty | Hosts outbound requests such as webhooks may reach: comma-separated names, `*.example.com` patterns or IP addresses. Empty: any public HTTPS host ([ADR-0028](adr/0028-webhooks-and-outbound-http.md)). |
| `RUSTAPEX_OUTBOUND_PRIVATE_HOSTS` | empty | Hosts that may resolve to private, loopback or link-local addresses and may use plain `http`. For development and tests only; leave empty in production. |
| `RUSTAPEX_OUTBOUND_TIMEOUT_SECONDS` | `10` | Seconds before an outbound request is abandoned (1–60). |
| `RUSTAPEX_METADATA_CACHE_TTL_MS` | `5000` | How long a replica trusts a cached published definition before checking its checksum. Publishes reach every replica at once through PostgreSQL notifications; this is the bound when one is lost. `0` disables the cache ([ADR-0016](adr/0016-runtime-metadata-cache.md)). |
| `RUSTAPEX_METRICS_BIND` | empty | Internal address for Prometheus metrics, e.g. `0.0.0.0:9464` (see Observability). Empty: no metrics. Never publish it. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | empty | OTLP/HTTP collector for traces, e.g. `http://otel-collector:4318`; empty exports nothing. The other standard `OTEL_*` variables apply (`OTEL_SERVICE_NAME`, default `rustapex`). |
| `RUSTAPEX_STORAGE` | `local` | Where uploaded files of file items go: `local` (a directory) or `s3` (an S3-compatible bucket). See *File storage*. |
| `RUSTAPEX_STORAGE_PATH` | `data/files` (`/var/lib/rustapex/files` in the image) | Directory of `local` storage; share it between replicas (a volume) or use S3. |
| `RUSTAPEX_S3_ENDPOINT`, `RUSTAPEX_S3_BUCKET`, `RUSTAPEX_S3_REGION` | —, —, `us-east-1` | S3 storage: endpoint (`https://s3.eu-central-1.amazonaws.com`, `http://minio:9000`), bucket and region. |
| `RUSTAPEX_S3_ACCESS_KEY_ID`, `RUSTAPEX_S3_SECRET_ACCESS_KEY` | — | S3 credentials (never logged). |
| `RUSTAPEX_S3_PATH_STYLE`, `RUSTAPEX_S3_PREFIX` | `true`, empty | `true`: `endpoint/bucket/key` (MinIO); `false`: `bucket.endpoint/key` (AWS). Objects are stored under the prefix. |
| `RUSTAPEX_UPLOAD_MAX_BYTES` | `10485760` | Largest upload (10 MiB); a file item's `max_size_mb` can only lower it. Above 10 MiB, also raise the web app's Server Action limit (`apps/web/next.config.ts`). |
| `RUSTAPEX_CLAMAV_ADDR` | empty | ClamAV daemon (`host:3310`) that scans every upload. When set and unreachable, uploads are refused. |
| `RUSTAPEX_FILE_LINK_SECRET` | random per process | Secret (32 bytes or more) that signs download links. Set the same value on every replica, or links from one replica fail on another. |
| `RUSTAPEX_FILE_LINK_TTL_SECONDS` | `300` | How long a download link is valid (30 s – 24 h). |
| `RUSTAPEX_AI_PROVIDER` | `off` | AI drafts of metadata ([ADR-0042](adr/0042-ai-drafts.md)): `anthropic` (Claude through Anthropic's SDK; the credential comes from `ANTHROPIC_API_KEY`), `openai` (any OpenAI-compatible Chat Completions API: OpenAI, Azure OpenAI, Ollama, vLLM), or `off`. Wrong settings stop the server at start. |
| `RUSTAPEX_AI_MODEL` | empty | The model. Empty: `claude-opus-5-6` for `anthropic` (it needs an Anthropic organization with 30-day data retention; under zero data retention use `claude-opus-5-5`); required for `openai`. |
| `RUSTAPEX_AI_EFFORT` | `medium` | `anthropic` only: `low`, `medium`, `high`, `xhigh` or `max`. |
| `RUSTAPEX_AI_BASE_URL`, `RUSTAPEX_AI_API_KEY` | — | `openai` only: the API's base address (`https://api.openai.com/v1`, `http://ollama:11434/v1`) and its key, if it needs one (never logged). |
| `RUSTAPEX_AI_TIMEOUT_SECONDS` | `300` | Seconds one request to the provider may take (10–1800). |
| `RUST_LOG` | `info,tower_http=info,sqlx=warn` | Log filter. |

### Email (Google Workspace)

Approval requests go out as plain-text email through the job queue (ADR-0027). The compose
stack sends everything to Mailpit (<http://127.0.0.1:8025>) unless you configure a server. For
Google Workspace, in `.env`:

```bash
RUSTAPEX_SMTP_URL=smtp://smtp.gmail.com:587?tls=required
RUSTAPEX_SMTP_USERNAME=you@your-domain.com
RUSTAPEX_SMTP_PASSWORD=<app password>
RUSTAPEX_MAIL_FROM=RustAPEX <you@your-domain.com>
RUSTAPEX_PUBLIC_URL=https://apps.your-domain.com
```

- The password is an **app password** of that account, which needs 2-Step Verification. Never
  use the account's own password.
- Alternatively, use the Workspace **SMTP relay** (`smtp-relay.gmail.com`), configured by the
  Workspace administrator.
- The sender must be the signed-in account or one of its aliases; Google rewrites other senders.
- Users receive email only when their platform account has an address
  (`rustapex user create … --email`).
- Every message is recorded in `notification_deliveries`, sent or skipped with the reason.

### Webhooks

Webhooks send workflow events to other systems (ADR-0028). An ADMIN registers them per
application with the API or the CLI (a token with the `webhooks:manage` scope):

```bash
rustapex webhook create purchase-request --url https://erp.your-domain.com/rustapex \
   --event workflow.approved --event workflow.rejected   # prints the signing secret once
rustapex webhook ping purchase-request <id>              # test the endpoint
rustapex webhook deliveries purchase-request <id>        # status, attempts, last error
```

- Each request is a JSON `POST` with the headers `webhook-id`, `webhook-timestamp` and
  `webhook-signature` ([Standard Webhooks](https://www.standardwebhooks.com/)). Verify the
  signature with the secret and reject old timestamps and repeated ids.
- A response other than 2xx, a timeout or a connection error is retried with backoff, 8 attempts
  in about 20 minutes. `rustapex webhook disable` stops deliveries; `rotate-secret` replaces the
  secret at once.
- Only public HTTPS hosts are reached. To restrict them further, set
  `RUSTAPEX_OUTBOUND_ALLOWED_HOSTS` (for example `erp.your-domain.com,*.partner.example`).
- A receiver on your internal network needs its host name in `RUSTAPEX_OUTBOUND_PRIVATE_HOSTS`.
  This weakens the SSRF protection for that host; prefer exposing the receiver over HTTPS.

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

Check connectivity with `GET /api/v1/applications/{slug}/datasources` (platform role ADMIN or DEVELOPER), which reports each
datasource as `ok` (with database name and server version) or `unavailable` — never the secret value.

### File storage

File items (schema 1.5, [ADR-0037](adr/0037-editable-grids-and-file-storage.md)) store their files
outside the application tables; a row keeps only the file's id. Every upload is checked on the
server: its size against `RUSTAPEX_UPLOAD_MAX_BYTES` and the item's limit, its type from its
content (programs, HTML, SVG and XML are always refused), and, with `RUSTAPEX_CLAMAV_ADDR`, by
ClamAV. Downloads go through RustAPEX with a signed link that expires, and are always saved as an
attachment.

- **Local** (default): a directory. The Compose stack mounts the `files` volume at
  `/var/lib/rustapex/files`; the Helm chart uses `server.files.existingClaim` or a pod-local
  directory. With more than one replica the directory must be shared, or use S3.
- **S3 or MinIO**: a private bucket; RustAPEX signs every request (Signature Version 4) and the
  bucket is never exposed to browsers.

```bash
RUSTAPEX_STORAGE=s3
RUSTAPEX_S3_ENDPOINT=http://minio:9000        # or https://s3.<region>.amazonaws.com
RUSTAPEX_S3_BUCKET=rustapex-files
RUSTAPEX_S3_PATH_STYLE=true                    # false for AWS virtual-hosted style
RUSTAPEX_S3_ACCESS_KEY_ID=…
RUSTAPEX_S3_SECRET_ACCESS_KEY=…
RUSTAPEX_FILE_LINK_SECRET=$(openssl rand -hex 32)   # the same on every replica
RUSTAPEX_CLAMAV_ADDR=clamav:3310               # optional virus scanning
```

### Web app

| Variable | Default | Description |
|---|---|---|
| `RUSTAPEX_API_URL` | `http://localhost:8080` | Rust server URL (server-side only). The Builder uses the signed-in user's session; the web app holds no platform credential. |

### CLI

| Variable | Description |
|---|---|
| `RUSTAPEX_URL` | Server base URL for `app` and `doctor` commands. |
| `RUSTAPEX_TOKEN` | Personal API token for `app` commands (create one with `rustapex token create`). |

## Probes

| Endpoint | Meaning | Use for |
|---|---|---|
| `GET /health` | Process is up; never touches the DB | liveness |
| `GET /ready` | DB reachable **and** all migrations applied; also lists application datasource pools (informational, never affects readiness) | readiness, load-balancer checks |

## Observability

([ADR-0036](adr/0036-observability-benchmark-and-platform-openapi.md), E02-007)

**Metrics.** With `RUSTAPEX_METRICS_BIND` set, `GET /metrics` on that address (only there)
answers in the Prometheus text format:

| Metric | Type | Labels |
|---|---|---|
| `http_server_request_duration_seconds` | histogram (5 ms … 10 s, one bucket at 300 ms) | `method`, `route` (template, e.g. `/api/v1/applications/{slug}`; `unmatched` for no route), `status` |
| `http_server_active_requests` | gauge | — |
| `rustapex_db_pool_connections`, `rustapex_db_pool_max_connections` | gauge | `state` (`idle`, `used`) |
| `rustapex_metadata_cache_events_total` | counter | `event` (`hit`, `load`, `revalidation`, `invalidation`) |
| `rustapex_build_info` | gauge (1) | `version`, `environment` |
| `process_start_time_seconds` | gauge | — |

The p95 per route, e.g. against the 300 ms target:
`histogram_quantile(0.95, sum by (le, route) (rate(http_server_request_duration_seconds_bucket[5m])))`.

**Traces.** Set `OTEL_EXPORTER_OTLP_ENDPOINT`: each request becomes a server span named
`METHOD route` with `http.route` and the status, continuing the caller's W3C `traceparent`.

**Dashboards.** `deploy/observability` has a Prometheus configuration and a Grafana dashboard
(`grafana/dashboards/rustapex-overview.json`). With Compose:

```bash
docker compose -f deploy/compose/compose.yaml --env-file .env --profile observability up -d
# Grafana http://127.0.0.1:3001 · Prometheus http://127.0.0.1:9090 · Jaeger http://127.0.0.1:16686
# (traces: OTEL_EXPORTER_OTLP_ENDPOINT=http://jaeger:4318 in .env)
```

In Kubernetes the chart serves metrics on port `metrics` (9464) with scrape annotations, or a
`ServiceMonitor` with `server.metrics.serviceMonitor.enabled=true`.

**API description.** `GET /api/v1/openapi.json` (no credentials) is the OpenAPI 3.1 document of
the platform and runtime API, also committed as `docs/api/openapi.json` (E11-006). Each
application's REST API has its own at `/api/v1/rest/{slug}/openapi.json`.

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

Each environment has its own RustAPEX server and platform database (and its own application
databases); `RUSTAPEX_ENVIRONMENT` names it. The same package travels through them: it is built
once from Git, deployed to development or QA, and **promoted**: `rustapex app promote <slug>
--from <QA server>` fetches the package that produced what is live on QA and deploys exactly that
package to the server in `RUSTAPEX_URL`, recording where it came from ([ADR-0034](adr/0034-environments-and-approved-deployments.md)).

A server started with `RUSTAPEX_DEPLOY_APPROVAL=required` (production) never changes an
application on one person's word:

- `rustapex app deploy` / `promote` and `rustapex app rollback` create a **pending** deployment
  (202) that runs nothing; at most one waits per application;
- another user with `deployments:approve` (ADMIN) runs `rustapex app approve <id> [--comment …]`,
  which runs it; the requester cannot approve their own, even as ADMIN;
- `rustapex app reject <id>` rejects it (an approver) or withdraws it (the requester);
- creating, saving, generating, publishing and archiving through the Builder or the API are
  refused with 409 `protected_environment`; role assignment, user attributes and webhooks stay
  available.

Every request and decision is audited (`deploy_requested`, `deploy_approved`, `deploy_rejected`,
`deploy`, `deploy_failed`) and listed by `rustapex app deployments [slug] [--status pending]`.
Rollback restores metadata only (expand/contract migrations, ADR-0033).

### Deploying from Git (E10-009)

`.github/workflows/rustapex-app.yml` is a reusable GitHub Actions workflow for application
repositories. Every call validates the metadata, checks it is at the latest schema version
(`rustapex app migrate --check`) and builds the package (artifact `rustapex-package`); with
`deploy: true` it deploys it to `url`, or with `promote-from-url` promotes the package live there.
`environment` applies a GitHub Environment's protection rules first, a second gate next to the
server's approval. `rustapex init` writes a workflow that calls it (build on every push, QA on
`main`, production on request), and [`examples/git-deploy`](../examples/git-deploy) is a complete
sample. CI runs that sample from Git to a development server and through an approved promotion
and rollback on a production server (`tests/deploy/git-deploy.sh`). The workflow
itself runs on that sample too (`.github/workflows/rustapex-app-test.yml`): its packaging job, with
the CLI built from the commit under test, and a check of the uploaded artifact. Its deploy job needs
a reachable server, so the script above covers that part.

Tokens, one per server: `rustapex token create <user> --name ci-deploy --scope apps:read --scope
apps:write --scope apps:deploy` (with Compose: `docker compose exec server rustapex token create …`).
Approvers use their own token with `deployments:approve`.

### Deployment packages (E10-006, [ADR-0033](adr/0033-deployment-packages.md))

A project directory holds the metadata and the application's data model:

```text
app.yaml
migrations/0001_create_requests.sql      # data model, forward only, run once each
migrations/0002_add_amount.sql
seed/0001_departments.sql                # reference data, run once each, after the migrations
```

With several datasources, put each datasource's scripts in its own subdirectory
(`migrations/<datasource>/…`). Script names are `<number>_<words>.sql`; never edit a script that
has been deployed, add a new one with a higher number.

```bash
rustapex app package .                    # → dist/<slug>-<version>.rpx.json, prints the digest
rustapex app deploy dist/my-app-1.2.0.rpx.json   # needs a token with apps:deploy (ADMIN)
rustapex app deployments my-app           # history, failed deployments included
```

A deployment takes a per-application lock, runs each datasource's pending scripts in one
transaction (recorded in that datasource's `rustapex_schema_history` table), then creates the
application or saves the metadata as its draft, checks it against the catalogue and publishes
it. Deploying the same package twice changes nothing. A changed script, a new script numbered
below an applied one, or a failing script stops the deployment (`422 deployment_failed`) and rolls
that datasource back; the failure is recorded. Rollback (`rustapex app rollback`) restores
**metadata only**: write migrations expand/contract (add, backfill, switch, then drop in a later
version) so the previous version keeps working on the newer data model. A package is a JSON file
of at most 2 MiB; load large data sets outside packages. The datasource user runs the scripts, so
give it rights on the application's schema only.

## Kubernetes (Helm)

The chart in `deploy/helm/rustapex` ([ADR-0035](adr/0035-release-pipeline-and-helm-chart.md))
runs the server and the web app; PostgreSQL is yours to provide (a managed service, or an
operator such as CloudNativePG). Each release publishes it to `oci://ghcr.io/iwanhe/charts`.

```bash
kubectl create namespace rustapex
kubectl -n rustapex create secret generic rustapex-database \
  --from-literal=DATABASE_URL='postgres://rustapex:…@db.example.internal:5432/rustapex'
kubectl -n rustapex create secret generic rustapex-bootstrap \
  --from-literal=RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD="$(openssl rand -hex 16)"
helm install rustapex oci://ghcr.io/iwanhe/charts/rustapex --version 0.5.0 -n rustapex \
  --set database.existingSecret=rustapex-database \
  --set bootstrap.existingSecret=rustapex-bootstrap \
  --set environment=production --set deployApproval=required \
  --set ingress.enabled=true --set ingress.host=apps.example.com
helm test rustapex -n rustapex
```

| Value | Meaning |
|---|---|
| `database.existingSecret` / `database.url` | Secret with the key `DATABASE_URL` (recommended), or a URL the chart stores in a Secret. One is required. |
| `bootstrap.existingSecret` / `bootstrap.password`, `bootstrap.username` | First administrator, created when no user exists; the Secret may also hold `RUSTAPEX_BOOTSTRAP_API_TOKEN`. |
| `datasourcesSecret` | Secret whose keys are datasource secret names (`RUSTAPEX_DB_PRIMARY: postgres://…`). |
| `environment`, `deployApproval` | `RUSTAPEX_ENVIRONMENT`, `RUSTAPEX_DEPLOY_APPROVAL` (see Environments and promotion). |
| `server.env`, `web.env` | Further settings, e.g. `RUSTAPEX_PUBLIC_URL`, `RUSTAPEX_SMTP_URL`. |
| `server.trustedProxies` | Pod network of the web app (CIDR), so client addresses survive the hop. |
| `server.metrics.*` | Metrics port (9464), scrape annotations, optional `ServiceMonitor` (see Observability). |
| `server.replicas`, `web.replicas`, `ingress.*`, `image.*`, `*.resources` | As usual. |

- **Migrations** run in a Job before every install and upgrade (`rustapex db migrate`); a failed
  migration fails the release and the running pods stay as they were. The server starts without
  `--migrate`, so any number of replicas can start together.
- **Probes:** startup and liveness on `/health`, readiness on `/ready`.
- **Hardening:** non-root, all capabilities dropped, read-only root file system for the server,
  no service account token mounted.
- CI installs the chart on kind, runs `helm test`, signs in and upgrades it
  (`tests/helm/install.sh`).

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
| Kubernetes (Helm chart), AWS, OCI, Azure | P1 |
| Windows native | P2 |
