#!/usr/bin/env bash
# Sets up the Purchase Request reference application on the Docker Compose stack
# (deploy/compose). Run from the repository root once the stack is up:
#
#   DEMO_PASSWORD='at-least-12-characters' examples/purchase-request/setup.sh
#
# It is safe to run again. Steps:
#   1. create the demo tables and 40 sample requests (schema.sql; rows only into an empty table)
#   2. import and publish app.yaml with the bootstrap API token (the compose `seed` service)
#   3. create the demo users andi (APP_USER), rina (APPROVER) and fajar (FINANCE), each with
#      an @example.test address (approval emails land in the stack's Mailpit)
#   4. assign their application roles with a short-lived token of the admin user, revoked after
#
# Needs RUSTAPEX_DB_PRIMARY in .env pointing at the stack's database (see .env.example).
set -euo pipefail

: "${DEMO_PASSWORD:?set DEMO_PASSWORD (at least 12 characters) for the demo users}"
ENV_FILE=${ENV_FILE:-.env}
COMPOSE_FILE=${COMPOSE_FILE:-deploy/compose/compose.yaml}
ADMIN=${RUSTAPEX_BOOTSTRAP_ADMIN_USERNAME:-admin}
here=$(cd "$(dirname "$0")" && pwd)

dc() { docker compose -f "$COMPOSE_FILE" --env-file "$ENV_FILE" "$@"; }
cli() { dc run --rm --no-deps -T server "$@"; }

echo "→ demo tables"
dc exec -T postgres psql -q -U rustapex -d rustapex -v ON_ERROR_STOP=1 <"$here/schema.sql"

echo "→ import and publish"
dc run --rm -T seed app import /opt/rustapex/examples/purchase-request/app.yaml --publish

echo "→ demo users"
existing=$(cli user list | awk '{print $1}')
for user in andi hana rina fajar nadia; do
   if grep -qx "$user" <<<"$existing"; then
      echo "  $user exists"
   else
      printf '%s\n' "$DEMO_PASSWORD" | cli user create "$user" --email "$user@example.test" --password-stdin
   fi
done

echo "→ platform roles"
# nadia audits: she reads the audit trail in the Builder and has no application role.
cli user grant nadia AUDITOR

echo "→ application roles"
# The bootstrap token cannot manage roles; mint a one-day token of the admin user instead.
log=$(mktemp)
token=$(cli token create "$ADMIN" --name purchase-request-setup --scope apps:write --scope roles:manage \
   --expires-days 1 2>"$log") || { cat "$log" >&2; rm -f "$log"; exit 1; }
created=$(cat "$log")
rm -f "$log"
token_id=$(sed -nE 's/.*created token ([0-9a-f-]{36}).*/\1/p' <<<"$created")
revoke() { cli token revoke "$token_id" >/dev/null; }
trap revoke EXIT
assign() { dc run --rm -T -e RUSTAPEX_TOKEN="$token" seed app assign purchase-request "$1" "$2"; }
assign APP_USER andi
assign APP_USER hana
assign APPROVER rina
assign FINANCE fajar

echo "→ departments (row policies)"
# andi and hana see and change only the requests of their own department.
department() { dc run --rm -T -e RUSTAPEX_TOKEN="$token" seed app set-attribute purchase-request "$1" department "$2"; }
department andi IT
department hana HR

echo "✔ Purchase Request is ready: http://localhost:${RUSTAPEX_WEB_PORT:-3000}/apps/purchase-request"
echo "  sign in as andi (requester, IT), hana (requester, HR), rina (approver), fajar (finance) or nadia (auditor) with DEMO_PASSWORD"
