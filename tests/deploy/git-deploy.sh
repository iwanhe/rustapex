#!/usr/bin/env bash
# Phase 4 acceptance (E10-006, E10-007, E10-009; ADR-0033, ADR-0034): the sample project in
# examples/git-deploy goes from Git to a development server and is promoted to a production
# server that requires approval; a new version follows; production rolls back; production
# refuses direct changes. CI runs it against the Compose server (development) and a second
# server container (production); see the "Deploy from Git" step of .github/workflows/ci.yml.
#
# Environment:
#   WORK            empty directory, the CLI's working directory (holds project/ and packages)
#   RX              command that runs the rustapex CLI with WORK as its working directory
#   PROD_SQL        command that runs one SQL statement (last argument) on production's database
#   DEV_URL, PROD_URL               server addresses as the CLI reaches them
#   DEV_TOKEN, PROD_TOKEN           tokens with apps:deploy (PROD_TOKEN may approve too, but
#                                   not its own requests)
#   APPROVER_TOKEN                  another production user's token with deployments:approve
set -euo pipefail

here=$(cd "$(dirname "$0")/../.." && pwd)
: "${WORK:?}" "${RX:?}" "${PROD_SQL:?}" "${DEV_URL:?}" "${PROD_URL:?}"
: "${DEV_TOKEN:?}" "${PROD_TOKEN:?}" "${APPROVER_TOKEN:?}"

rm -rf "$WORK/project"
cp -r "$here/examples/git-deploy" "$WORK/project"
chmod -R a+rwX "$WORK"
cd "$WORK"

fail() { echo "::error::$*"; exit 1; }
# rx <url> <token> <args…>: the CLI against one server.
rx() { local url=$1 token=$2; shift 2; RUSTAPEX_URL=$url RUSTAPEX_TOKEN=$token $RX "$@"; }
sql() { $PROD_SQL "$1" | tr -d '[:space:]'; }
deployment_id() { grep -o 'deployment [0-9a-f-]\{36\}' <<<"$1" | tail -1 | cut -d' ' -f2; }
live_revision() {
   sql "select v.revision from applications a join application_versions v on v.id = a.published_version_id where a.slug = 'release-notes'"
}

echo "== 1. Validate and package from Git (what the reusable workflow does)"
$RX app validate project/app.yaml
$RX app migrate --check project/app.yaml
$RX app package project --output v1.rpx.json

echo "== 2. Deploy to development"
out=$(rx "$DEV_URL" "$DEV_TOKEN" app deploy v1.rpx.json); echo "$out"
grep -q "r1 is live in development" <<<"$out" || fail "development did not publish r1"

echo "== 3. Promote to production: waits for approval"
out=$(RUSTAPEX_FROM_URL=$DEV_URL RUSTAPEX_FROM_TOKEN=$DEV_TOKEN rx "$PROD_URL" "$PROD_TOKEN" app promote release-notes); echo "$out"
grep -q "waits for approval in production" <<<"$out" || fail "promotion did not wait for approval"
id=$(deployment_id "$out")
test "$(sql "select to_regclass('release_notes') is null")" = t || fail "ran before approval"
if rx "$PROD_URL" "$PROD_TOKEN" app approve "$id"; then fail "the requester approved their own deployment"; fi

echo "== 4. Another user approves"
out=$(rx "$PROD_URL" "$APPROVER_TOKEN" app approve "$id" --comment "tested in development"); echo "$out"
grep -q "r1 is live in production" <<<"$out" || fail "production did not publish r1"
test "$(sql "select count(*) from release_notes")" = 2 || fail "seed rows missing in production"
test "$(sql "select promoted_from->>'environment' from application_deployments where id = '$id'")" = development \
   || fail "promotion source not recorded"

echo "== 5. Version 1.1.0: a new migration, the same way"
sed -i 's/^  version: 1.0.0$/  version: 1.1.0/; s/columns: \[product, version, title, released_on\]/columns: [product, version, title, audience, released_on]/' project/app.yaml
grep -q 'version: 1.1.0' project/app.yaml || fail "could not raise the version"
printf "alter table release_notes add column audience varchar(100) not null default 'everyone';\n" \
   > project/migrations/0002_add_audience.sql
$RX app package project --output v2.rpx.json
rx "$DEV_URL" "$DEV_TOKEN" app deploy v2.rpx.json | tee /dev/stderr | grep -q "r2 is live" || fail "development did not publish r2"
out=$(RUSTAPEX_FROM_URL=$DEV_URL RUSTAPEX_FROM_TOKEN=$DEV_TOKEN rx "$PROD_URL" "$PROD_TOKEN" app promote release-notes); echo "$out"
rx "$PROD_URL" "$APPROVER_TOKEN" app approve "$(deployment_id "$out")" | tee /dev/stderr | grep -q "1 script(s) applied" \
   || fail "production did not apply only the new migration"
test "$(live_revision)" = 2 || fail "production is not on r2"

echo "== 6. Production refuses direct changes"
if out=$(rx "$PROD_URL" "$PROD_TOKEN" app publish release-notes 2>&1); then fail "direct publish accepted"; fi
grep -q "approved deployments" <<<"$out" || fail "unexpected refusal: $out"

echo "== 7. Roll production back to r1 (metadata only), approved"
out=$(rx "$PROD_URL" "$PROD_TOKEN" app rollback release-notes --revision 1); echo "$out"
grep -q "rollback of release-notes to r1 waits for approval" <<<"$out" || fail "rollback did not wait"
test "$(live_revision)" = 2 || fail "rolled back before approval"
rx "$PROD_URL" "$APPROVER_TOKEN" app approve "$(deployment_id "$out")"
test "$(live_revision)" = 1 || fail "production is not back on r1"
test "$(sql "select count(*) from information_schema.columns where table_name = 'release_notes' and column_name = 'audience'")" = 1 \
   || fail "the rollback touched the data model"

rx "$PROD_URL" "$PROD_TOKEN" app deployments release-notes
echo "✔ deployed from Git, promoted with approval, rolled back"
