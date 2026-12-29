# ADR-0036: Metrics on an internal port, OTLP traces, a k6 benchmark and an OpenAPI document built from the handlers

- Status: Accepted
- Date: 2026-12-29

## Context

Session 24 of Phase 4 covers E02-007 (#64: Prometheus metrics on an internal port, OpenTelemetry
trace export, an example dashboard; latency histogram per route), E01-010 (#71: a benchmark with
100 / 10k / 1M rows, 50 / 100 users and 100 apps × 100 pages that documents NFR-001, p95 < 300 ms
excluding database work) and E11-006 (#162: an OpenAPI 3.1 document of the platform and runtime
API, built from the handlers, validated in CI, with a check that fails when a route is not
documented). Until now the server had structured logs and request IDs only (NFR-010), and only
application REST APIs had OpenAPI documents (ADR-0031).

## Decision

1. **Metrics live on their own address.** `RUSTAPEX_METRICS_BIND` (e.g. `0.0.0.0:9464`; empty
   serves none) starts a second listener with only `GET /metrics`; the public router never
   serves it. Metrics reveal route usage and pool state, so they stay on the cluster network.
2. **Route templates, not paths.** A middleware on every route (and the fallback) records
   `http_server_request_duration_seconds{method,route,status}` with axum's matched path
   (`/api/v1/applications/{slug}`); requests no route matched are `route="unmatched"`. Series
   are bounded by the routes, and no slug, key or search text becomes a label. Buckets include
   0.3 s, the NFR-001 target. Gauges cover requests in flight, the platform database pool and
   the build; a counter covers the metadata cache.
3. **Our own exposition, no metrics crate.** The registry is a few fixed-bucket histograms
   rendered in the Prometheus text format (0.0.4). It needs no new dependency tree, its output
   is tested line by line, and OpenMetrics or OTLP metrics can be added later without changing
   the labels.
4. **Traces through OpenTelemetry's standard configuration.** When
   `OTEL_EXPORTER_OTLP_ENDPOINT` (or `…_TRACES_ENDPOINT`) is set, a `tracing-opentelemetry`
   layer exports spans over OTLP/HTTP (protobuf; rustls), configured by the usual `OTEL_*`
   variables; the service name defaults to `rustapex`. The request span continues an incoming
   W3C `traceparent`, is named `METHOD route` and carries `http.route` and the status. Nothing
   is exported, and nothing changes, without an endpoint. The request log records the path,
   no longer the full URI: query strings can hold search text.
5. **Dashboards as files.** `deploy/observability` holds a Prometheus scrape configuration and
   a provisioned Grafana dashboard (latency p95 per route against the 300 ms target, rate,
   status, pool, cache); the Compose profile `observability` runs Prometheus, Grafana and
   Jaeger. The Helm chart opens the metrics port, adds scrape annotations and optionally a
   `ServiceMonitor`.
6. **The benchmark measures the target where it applies.** `tests/perf` seeds the datasets and
   the catalogue and runs k6 with a weighted mix of runtime requests, tagged by kind. NFR-001's
   threshold applies to the requests answered from published metadata (page, shell, access,
   health); report rows are the database's work and only guarded against regressions. CI runs a
   short smoke version on every pull request (and proves that a breach fails it); the Benchmark
   workflow runs the full one for each version tag and attaches the results to the release.
   `docs/BENCHMARKS.md` records the method and results.
7. **Routes and their documentation are one thing.** Every handler carries a
   `#[utoipa::path]` operation and the routers add routes only through `utoipa_axum::routes!`,
   which takes method and path from that operation. `openapi::finish` adds what is common
   (path parameters, error responses, the `api_token`, `session` and `csrf` security schemes,
   tags). The server serves the document at `GET /api/v1/openapi.json` without credentials;
   `docs/api/openapi.json` is the committed copy. Tests validate it against the OpenAPI 3.1
   schema, call every documented operation on the real router (none may meet the fallback or a
   405, and undocumented methods must), and fail on any plain `.route(` in the server's
   sources; they also fail when the committed copy is stale.

## Consequences

- Operators get latency per route, pool saturation and cache behaviour without new
  infrastructure beyond Prometheus; traces need only an OTLP endpoint.
- A new route cannot ship without its operation, and an operation cannot outlive its route. The
  committed document changes with the version, so the version bump regenerates it
  (`RUSTAPEX_UPDATE_OPENAPI=1 cargo test -p rustapex-server --test openapi`).
- Request and response bodies are described as JSON objects, not field by field; typed schemas
  can be added per operation later.
- Benchmark numbers on shared CI runners vary; the release series, not one run, is the record.
