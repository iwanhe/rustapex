#!/usr/bin/env bash
# Helm chart acceptance test (E01-011): installs deploy/helm/rustapex into the current
# Kubernetes context (CI: a kind cluster with the locally built images loaded), waits for the
# migration job and the pods, runs `helm test`, upgrades, and checks the bootstrap login.
#
#   SERVER_IMAGE=rustapex/runtime:dev WEB_IMAGE=rustapex/web:dev tests/helm/install.sh
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
chart="$root/deploy/helm/rustapex"
ns=${NAMESPACE:-rustapex-test}
release=${RELEASE:-rx}
server_image=${SERVER_IMAGE:?SERVER_IMAGE, e.g. rustapex/runtime:dev}
web_image=${WEB_IMAGE:?WEB_IMAGE, e.g. rustapex/web:dev}

# docker.io/<repository>:<tag>, the name kind gives a loaded image.
split() { local ref=$1; echo "${ref%:*}" "${ref##*:}"; }
read -r server_repo server_tag < <(split "$server_image")
read -r web_repo web_tag < <(split "$web_image")
[ "$server_tag" = "$web_tag" ] || { echo "server and web images need the same tag" >&2; exit 1; }

helm lint "$chart" --strict --set database.existingSecret=rustapex-database
# The chart refuses an installation without a database and an unknown approval mode.
if helm template "$release" "$chart" > /dev/null 2>&1; then
   echo "::error::chart rendered without a database" >&2; exit 1
fi
if helm template "$release" "$chart" --set database.existingSecret=x --set deployApproval=maybe > /dev/null 2>&1; then
   echo "::error::chart accepted deployApproval=maybe" >&2; exit 1
fi

kubectl create namespace "$ns" --dry-run=client -o yaml | kubectl apply -f -
kubectl -n "$ns" apply -f "$root/tests/helm/postgres.yaml"
kubectl -n "$ns" rollout status deploy/postgres --timeout=180s

password=$(openssl rand -hex 16)
kubectl -n "$ns" create secret generic rustapex-bootstrap \
   --from-literal=RUSTAPEX_BOOTSTRAP_ADMIN_PASSWORD="$password" \
   --dry-run=client -o yaml | kubectl apply -f -

install() {
   helm upgrade --install "$release" "$chart" -n "$ns" --wait --timeout 5m \
      --set image.registry=docker.io \
      --set image.server="$server_repo" --set image.web="$web_repo" \
      --set image.tag="$server_tag" --set image.pullPolicy=Never \
      --set database.existingSecret=rustapex-database \
      --set bootstrap.existingSecret=rustapex-bootstrap \
      --set environment=production --set deployApproval=required \
      "$@"
}
install
helm test "$release" -n "$ns" --logs

# The server reports the environment the chart set.
kubectl -n "$ns" port-forward "svc/$release-rustapex-server" 18090:8080 > /dev/null 2>&1 &
forward=$!
trap 'kill $forward 2>/dev/null || true' EXIT
for _ in $(seq 30); do curl -fs http://127.0.0.1:18090/health > /dev/null && break; sleep 1; done
login=$(curl -fsS -c /tmp/rx-cookies -H 'content-type: application/json' \
   -d "{\"username\":\"admin\",\"password\":\"$password\"}" http://127.0.0.1:18090/api/v1/auth/login)
echo "$login" | grep -q '"username":"admin"' || { echo "::error::bootstrap login failed: $login" >&2; exit 1; }
environment=$(curl -fsS -b /tmp/rx-cookies http://127.0.0.1:18090/api/v1/environment)
echo "$environment" | grep -q '"name":"production"' || { echo "::error::unexpected environment: $environment" >&2; exit 1; }
echo "$environment" | grep -q '"deploy_approval":"required"' || { echo "::error::approval not required: $environment" >&2; exit 1; }

# Prometheus metrics on the separate metrics port (E02-007), with the requests above.
kubectl -n "$ns" port-forward "svc/$release-rustapex-server" 19464:9464 > /dev/null 2>&1 &
metrics_forward=$!
trap 'kill $forward $metrics_forward 2>/dev/null || true' EXIT
for _ in $(seq 30); do curl -fs http://127.0.0.1:19464/metrics > /tmp/rx-metrics && break; sleep 1; done
grep -q 'http_server_request_duration_seconds_count{method="POST",route="/api/v1/auth/login",status="200"}' /tmp/rx-metrics \
   || { echo "::error::no login latency in /metrics" >&2; head -40 /tmp/rx-metrics >&2; exit 1; }
# The public port does not serve them.
status=$(curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:18090/metrics)
[ "$status" = 404 ] || { echo "::error::/metrics answered $status on the public port" >&2; exit 1; }

# An upgrade runs the migration job again (idempotent) and keeps the server ready.
install --set server.replicas=2
kubectl -n "$ns" rollout status "deploy/$release-rustapex-server" --timeout=180s
helm test "$release" -n "$ns"
echo "Helm chart test passed."
