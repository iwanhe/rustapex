#!/usr/bin/env bash
# Runs the benchmark (E01-010) with the Compose stack's images: a dedicated server container
# on the stack's network (its own database, rate limit off, no background jobs) and k6 in a
# container. The stack's PostgreSQL must be running. Used by CI (a short smoke run) and by the
# Benchmark workflow (the full run published with each release).
#
#   set -a; source .env; set +a
#   tests/perf/docker-bench.sh                      # full run: 100 apps × 100 pages, 1M rows
#   APPS=10 PAGES=20 ROWS=100000 DURATION=20s VUS_LEVELS=50 tests/perf/docker-bench.sh
#
# Settings as for run.sh, plus RESULTS (perf-results), IMAGE (rustapex/runtime:dev),
# K6_IMAGE (grafana/k6:1.8.3), NETWORK (rustapex_default).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
compose="docker compose -f $root/deploy/compose/compose.yaml --env-file $root/.env"
net=${NETWORK:-rustapex_default}
image=${IMAGE:-rustapex/runtime:dev}
k6_image=${K6_IMAGE:-grafana/k6:1.8.3}
results=$(mkdir -p "${RESULTS:-perf-results}" && cd "${RESULTS:-perf-results}" && pwd)
: "${POSTGRES_PASSWORD:?source .env first}"

db="postgres://rustapex:$POSTGRES_PASSWORD@postgres:5432/rustapex_bench"
$compose exec -T postgres psql -U rustapex -d rustapex -q \
   -c 'drop database if exists rustapex_bench' -c 'create database rustapex_bench'
token="rpx_$(openssl rand -hex 32)"
docker rm -f rustapex-bench > /dev/null 2>&1 || true
trap 'docker rm -f rustapex-bench > /dev/null 2>&1 || true' EXIT
docker run -d --name rustapex-bench --network "$net" -p 127.0.0.1:18180:8080 \
   -e DATABASE_URL="$db" -e RUSTAPEX_DB_PRIMARY="$db" \
   -e RUSTAPEX_RATE_LIMIT_PER_SECOND=0 -e RUSTAPEX_JOB_WORKERS=0 -e RUST_LOG=warn \
   -e RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME=bench \
   -e RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD="$(openssl rand -hex 16)" \
   -e RUSTAPEX_BOOTSTRAP_API_TOKEN="$token" \
   "$image" server --migrate > /dev/null
for _ in $(seq 60); do
   docker exec rustapex-bench rustapex doctor --url http://127.0.0.1:8080 > /dev/null 2>&1 && break
   sleep 2
done
docker exec rustapex-bench rustapex doctor --url http://127.0.0.1:8080

export URL=http://127.0.0.1:18180 TOKEN="$token" K6_URL=http://rustapex-bench:8080
export PSQL="$compose exec -T postgres psql -U rustapex -d rustapex_bench"
export K6="docker run --rm --network $net -u $(id -u) -v $here:/perf:ro -v $results:/results $k6_image"
export K6_SCRIPT=/perf/bench.js K6_OUT_PREFIX=/results RESULTS="$results"
{
   echo "Server image \`$image\`, k6 \`$k6_image\`, $(nproc) CPUs, $(date -u +%Y-%m-%dT%H:%MZ)."
   echo
} > "$results/environment.md"
"$here/run.sh"
