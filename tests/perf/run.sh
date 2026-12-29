#!/usr/bin/env bash
# Runs the performance benchmark (E01-010) against a running server: seeds the datasets and
# applications, then runs k6 once per concurrency level. Method and results: docs/BENCHMARKS.md.
#
#   URL=http://localhost:8080 TOKEN=rpx_… PSQL="psql postgres://…/app" tests/perf/run.sh
#
# Settings (environment): VUS_LEVELS ("50 100"), DURATION (60s), APPS (100), PAGES (100),
# ROWS (1000000, the largest dataset), DATASETS ("100,10k,1m"), RESULTS (perf-results),
# K6 (the k6 command, default `k6`; it gets `run …` and must see tests/perf as perf/),
# K6_URL (the server address as k6 sees it, default URL), PYTHON (python3), TARGET_MS (300,
# the p95 target for metadata requests), ROWS_MS (2000, the regression guard for report rows).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
url=${URL:?URL of the server}
token=${TOKEN:?TOKEN with apps:read and apps:write}
psql=${PSQL:?PSQL command for the application datasource}
results=${RESULTS:-perf-results}
k6=${K6:-k6}
python=${PYTHON:-python3}
mkdir -p "$results"

"$python" "$here/seed.py" --sql-only --rows "${ROWS:-1000000}" | $psql -q -v ON_ERROR_STOP=1
"$python" "$here/seed.py" --url "$url" --token "$token" --apps "${APPS:-100}" --pages "${PAGES:-100}"

# Warm the metadata cache once per application, as a running system has it.
for n in $(seq "${APPS:-100}"); do
   curl -fsS -o /dev/null "$url/api/v1/runtime/apps/bench-$(printf %03d "$n")"
done

status=0
for vus in ${VUS_LEVELS:-50 100}; do
   # k6 writes the summary files relative to its working directory.
   K6_NO_USAGE_REPORT=true $k6 run --quiet --no-usage-report \
      -e BASE_URL="${K6_URL:-$url}" -e VUS="$vus" -e DURATION="${DURATION:-60s}" \
      -e APPS="${APPS:-100}" -e PAGES="${PAGES:-100}" -e DATASETS="${DATASETS:-100,10k,1m}" \
      -e TARGET_MS="${TARGET_MS:-300}" -e ROWS_MS="${ROWS_MS:-2000}" \
      -e LABEL="$vus concurrent users" -e OUT="${K6_OUT_PREFIX:-$results}/bench-$vus" \
      "${K6_SCRIPT:-$here/bench.js}" || status=$?
done
cat "$results"/environment.md "$results"/bench-*.md > "$results/summary.md" 2>/dev/null || true
exit "$status"
