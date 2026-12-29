# Performance benchmark

NFR-001 asks for **p95 < 300 ms, excluding database workload**, for the runtime. The benchmark
(E01-010, [ADR-0036](adr/0036-observability-benchmark-and-platform-openapi.md)) measures it
instead of claiming it: a k6 load test against a running server, with fixed datasets and an
application catalogue, at 50 and 100 concurrent users.

## Method

**Data and applications** (`tests/perf/seed.py`):

| What | Size |
|---|---|
| Report datasets in the application datasource | `bench_rows_100`, `bench_rows_10k`, `bench_rows_1m` (100, 10 000 and 1 000 000 rows, primary key and an index on `category`) |
| Application `bench-data` | one report page per dataset, 25 rows a page, ordered by the key |
| Catalogue | 100 published applications (`bench-001` … `bench-100`) with 100 pages each: 10 000 pages |

All applications are public (no sign-in), so the numbers contain no session work.

**Load** (`tests/perf/bench.js`): each virtual user loops without pauses over a weighted mix of
runtime requests, choosing the application, page or row page at random:

| Kind | Share | Request | Served from |
|---|---|---|---|
| `page` | 45 % | `GET /api/v1/runtime/apps/{slug}/page?path=…` | published metadata (cache) |
| `shell` | 15 % | `GET /api/v1/runtime/apps/{slug}` | published metadata (cache) |
| `access` | 10 % | `GET /api/v1/runtime/apps/{slug}/access?path=…` | published metadata (cache) |
| `health` | 2 % | `GET /health` | the process |
| `rows` | 28 % | `GET …/regions/{region}/rows?page=…` over one of the three datasets, any page | the application database |

**What the target covers.** "Excluding database workload" means the requests whose answer the
server builds from the published metadata: `page`, `shell`, `access` and `health`. Their p95 must
stay under 300 ms; k6 fails the run otherwise. Report rows are the database's work (and that of
everything sharing its CPU): they are measured per dataset size and only guarded against
regressions (p95 < 2 s).

**Conditions.** The metadata cache is warmed once per application before measuring, as on a
running system. The global rate limit is off for the benchmark server, because all load comes
from one address. Latency is measured at the client (k6), so it includes the HTTP stack; the
server's own view of the same requests is in `/metrics` (`http_server_request_duration_seconds`).

## Running it

```bash
# Against any running server (an API token with apps:read and apps:write; psql reaches the
# database that RUSTAPEX_DB_PRIMARY names):
URL=http://localhost:8080 TOKEN=rpx_… PSQL="psql postgres://…/rustapex" tests/perf/run.sh

# With the Compose stack's images (what CI and the Benchmark workflow run):
set -a; source .env; set +a
tests/perf/docker-bench.sh
```

`DURATION` (60s), `VUS_LEVELS` ("50 100"), `APPS` (100), `PAGES` (100) and `ROWS` (1000000)
change the run; results go to `perf-results/` (`summary.md`, and k6's full JSON per level).

- **Every pull request** (CI compose job) runs a 20-second smoke version: 10 applications × 20
  pages, 100 000 rows, 50 users, with the same thresholds; a second run with an impossible target
  proves that a breach fails the job.
- **Every release**: the Benchmark workflow runs the full benchmark for the version tag and
  attaches `benchmark-<version>.md` to the GitHub release. It can also be started by hand
  (Actions → Benchmark → Run workflow).

## Results

Development run, Dec 29, 2026, before 0.5.0: release build, server, PostgreSQL 16 and k6 on the
same machine (4 CPUs), 60 seconds per level.

### 50 concurrent users

| Requests | Count | Median ms | p95 ms | p99 ms | Max ms | Threshold |
|---|---|---|---|---|---|---|
| Page definition (metadata) | 33321 | 0.7 | 9.3 | 16.9 | 70.5 | pass |
| Application shell (metadata) | 10836 | 1.0 | 10.1 | 17.7 | 55.3 | pass |
| Page access check (metadata) | 7339 | 0.7 | 9.4 | 17.0 | 48.5 | pass |
| Liveness | 1477 | 0.7 | 9.0 | 16.2 | 45.8 | pass |
| Report rows, 100 rows (database) | 6788 | 109.0 | 191.3 | 234.9 | 289.0 | pass |
| Report rows, 10k rows (database) | 6910 | 109.8 | 193.4 | 235.7 | 292.5 | pass |
| Report rows, 1m rows (database) | 6793 | 182.4 | 325.8 | 392.0 | 504.2 | pass |

Throughput 1221 requests/s, 0.00 % failed.

### 100 concurrent users

| Requests | Count | Median ms | p95 ms | p99 ms | Max ms | Threshold |
|---|---|---|---|---|---|---|
| Page definition (metadata) | 34842 | 0.7 | 9.3 | 18.4 | 88.5 | pass |
| Application shell (metadata) | 11814 | 0.9 | 10.0 | 18.4 | 58.2 | pass |
| Page access check (metadata) | 7766 | 0.7 | 9.1 | 20.0 | 95.3 | pass |
| Liveness | 1590 | 0.7 | 9.1 | 17.7 | 45.0 | pass |
| Report rows, 100 rows (database) | 7337 | 240.1 | 337.3 | 375.9 | 478.0 | pass |
| Report rows, 10k rows (database) | 7155 | 240.2 | 338.3 | 374.8 | 476.2 | pass |
| Report rows, 1m rows (database) | 7442 | 310.1 | 446.5 | 515.9 | 693.2 | pass |

Throughput 1293 requests/s, 0.00 % failed.

**Reading the numbers.** Metadata requests stay around 10 ms at p95 with 10 000 pages
published, far inside the 300 ms target, and do not grow from 50 to 100 users. Report rows are
the same for 100 and 10 000 rows, so the table size is not what they wait for; they grow with
load because the database, the server and k6 share four CPUs, and deep pages of the 1M-row table
(offsets up to a million) add the database's paging work. Release runs on GitHub's runners are
the comparable series.
