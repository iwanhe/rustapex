#!/usr/bin/env bash
# Tests for scripts/release/prepare.sh (E01-007): a release only starts when the tag, Cargo.toml,
# the Helm chart and CHANGELOG.md agree.
set -euo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failures=0

# A fake repository: version files at <cargo>/<chart>/<app>, a CHANGELOG with 1.2.0 and Unreleased.
fixture() {
   rm -rf "$work/repo"
   mkdir -p "$work/repo/scripts/release" "$work/repo/deploy/helm/rustapex"
   cp "$root/scripts/release/prepare.sh" "$work/repo/scripts/release/"
   printf '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "%s"\nedition = "2024"\n' "$1" > "$work/repo/Cargo.toml"
   printf 'apiVersion: v2\nname: rustapex\nversion: %s\nappVersion: "%s"\n' "$2" "$3" > "$work/repo/deploy/helm/rustapex/Chart.yaml"
   cat > "$work/repo/CHANGELOG.md" <<'MD'
# Changelog

## [Unreleased]

- Something new.

## [1.2.0] — 2027-01-01 — Name

### Added

- Feature A.

## [1.1.0] — 2026-12-01

- Old.
MD
}
run() { "$work/repo/scripts/release/prepare.sh" "$@" 2> "$work/err"; }
pass() { echo "ok   $1"; }
fail() { echo "FAIL $1"; failures=$((failures + 1)); }
expect_ok() {
   local name=$1; shift
   if run "$@" > "$work/out"; then pass "$name"; else fail "$name: $(cat "$work/err")"; fi
}
expect_error() {
   local name=$1 message=$2; shift 2
   if run "$@" > "$work/out"; then fail "$name: accepted"
   elif grep -q "$message" "$work/err"; then pass "$name"
   else fail "$name: wrong error: $(cat "$work/err")"; fi
}

fixture 1.2.0 1.2.0 1.2.0
expect_ok "matching tag" 1.2.0 "$work/notes"
grep -qx 'version=1.2.0' "$work/out" && grep -qx 'prerelease=false' "$work/out" || fail "outputs: $(cat "$work/out")"
grep -q 'Feature A.' "$work/notes" || fail "notes miss the version's section"
grep -q 'Old.' "$work/notes" && fail "notes run into the next section"
grep -q 'rustapex-server:1.2.0' "$work/notes" || fail "notes miss the image names"

expect_ok "dry run uses the workspace version" --dry-run "$work/notes"
grep -qx 'version=1.2.0' "$work/out" || fail "dry run version: $(cat "$work/out")"

expect_error "tag differs from Cargo.toml" "Cargo.toml has version 1.2.0" 1.3.0 "$work/notes"
expect_error "not a semantic version" "not a semantic version" 1.2 "$work/notes"
expect_error "version with shell characters" "not a semantic version" '1.2.0;rm' "$work/notes"

fixture 1.2.0 1.1.0 1.2.0
expect_error "chart version differs" "Chart.yaml has version 1.1.0" 1.2.0 "$work/notes"
fixture 1.2.0 1.2.0 1.1.0
expect_error "chart appVersion differs" "Chart.yaml has appVersion 1.1.0" 1.2.0 "$work/notes"

fixture 1.3.0 1.3.0 1.3.0
expect_error "no CHANGELOG section" "no section" 1.3.0 "$work/notes"
expect_ok "dry run falls back to Unreleased" --dry-run "$work/notes"
grep -q 'Something new.' "$work/notes" || fail "dry run notes miss Unreleased"

fixture 1.3.0-rc.1 1.3.0-rc.1 1.3.0-rc.1
sed -i 's/## \[Unreleased\]/## [1.3.0-rc.1] — 2027-02-01/' "$work/repo/CHANGELOG.md"
expect_ok "pre-release" 1.3.0-rc.1 "$work/notes"
grep -qx 'prerelease=true' "$work/out" || fail "pre-release flag: $(cat "$work/out")"

# The real repository is consistent (what the dry run on pull requests checks).
if "$root/scripts/release/prepare.sh" --dry-run "$work/real-notes" > /dev/null; then pass "repository versions agree"
else fail "repository versions disagree"; fi

[ "$failures" -eq 0 ] || { echo "$failures failure(s)"; exit 1; }
echo "All release preparation tests passed."
