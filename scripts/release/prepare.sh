#!/usr/bin/env bash
# Release preparation (E01-007, ADR-0035): checks that a version can be released and writes
# its release notes.
#
#   scripts/release/prepare.sh <version> <notes-file>      e.g. 0.5.0 (from the tag v0.5.0)
#   scripts/release/prepare.sh --dry-run <notes-file>      the workspace version, [Unreleased]
#
# A release needs: the workspace version in Cargo.toml, the Helm chart's version and appVersion
# all equal to <version>, and a `## [<version>]` section in CHANGELOG.md, whose text becomes the
# release notes. Prints `version=…` and `prerelease=true|false` for $GITHUB_OUTPUT.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
dry_run=false
if [ "${1:-}" = "--dry-run" ]; then dry_run=true; shift; set -- "" "$@"; fi
want=${1:-}; notes=${2:?notes file}

workspace=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$root/Cargo.toml" | head -1)
chart="$root/deploy/helm/rustapex/Chart.yaml"
chart_version=$(sed -n 's/^version: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$chart")
chart_app=$(sed -n 's/^appVersion: *"\{0,1\}\([^"]*\)"\{0,1\}$/\1/p' "$chart")
$dry_run && want=$workspace

fail() { echo "::error::$*" >&2; exit 1; }
[[ $want =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]] || fail "\`$want\` is not a semantic version"
[ "$workspace" = "$want" ] || fail "Cargo.toml has version $workspace, the tag says $want"
[ "$chart_version" = "$want" ] || fail "Chart.yaml has version $chart_version, the tag says $want"
[ "$chart_app" = "$want" ] || fail "Chart.yaml has appVersion $chart_app, the tag says $want"

# The section `## [<version>] …` up to the next `## [`, without its heading.
section() {
   awk -v v="$1" '
      index($0, "## [" v "]") == 1 { on = 1; next }
      on && /^## \[/ { exit }
      on { print }
   ' "$root/CHANGELOG.md"
}
text=$(section "$want")
if [ -z "${text//[[:space:]]/}" ]; then
   $dry_run || fail "CHANGELOG.md has no section \`## [$want]\`"
   text=$(section "Unreleased")
fi
{
   echo "$text" | sed -e '/./,$!d'
   echo
   echo "Container images: \`ghcr.io/iwanhe/rustapex-server:$want\`, \`ghcr.io/iwanhe/rustapex-web:$want\`."
   echo "Verify downloads with \`SHA256SUMS\` and its Sigstore bundle; see docs/RELEASING.md."
} > "$notes"

echo "version=$want"
if [[ $want == *-* ]]; then echo "prerelease=true"; else echo "prerelease=false"; fi
