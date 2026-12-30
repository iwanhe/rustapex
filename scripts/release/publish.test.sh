#!/usr/bin/env bash
# Tests scripts/release/publish.sh against a stub `gh` that records its calls.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/dist"
touch "$tmp/dist/a.tgz" "$tmp/dist/SHA256SUMS"; echo notes > "$tmp/notes.md"
cat > "$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "$*" >> "$CALLS"
case "$1 $2" in
   "release view") [ -n "${BODY+set}" ] || { echo "release not found" >&2; exit 1; }; echo "$BODY" ;;
   "release ${FAIL:-none}") exit 1 ;;
esac
STUB
chmod +x "$tmp/bin/gh"
export CALLS="$tmp/calls" PATH="$tmp/bin:$PATH"

run() { : > "$CALLS"; "$here/publish.sh" "$1" "${1#v}" "$2" "$tmp/notes.md" "$tmp/dist" > /dev/null 2>&1; }
has() { grep -qF -- "$1" "$CALLS" || { echo "FAIL: $name: no \`$1\` in:"; cat "$CALLS"; exit 1; }; }
hasnt() { ! grep -qF -- "$1" "$CALLS" || { echo "FAIL: $name: unexpected \`$1\` in:"; cat "$CALLS"; exit 1; }; }

name="no release: create it"
run v1.2.3 false
has "release create v1.2.3"; has "--verify-tag"; has "--notes-file"; has "--prerelease=false"
has "dist/SHA256SUMS"; hasnt "release upload"; hasnt "release edit"

name="existing release without text: attach files and fill in the notes"
BODY=$' \n' run v1.2.3 false
has "release upload v1.2.3"; has "--clobber"; has "release edit v1.2.3 --draft=false"
has "--notes-file"; hasnt "release create"

name="existing release with text: keep it"
BODY="My notes" run v1.2.3 false
has "release upload v1.2.3"; has "release edit v1.2.3"
hasnt "--notes-file"; hasnt "--title"; hasnt "release create"

name="a pre-release tag marks an existing release"
BODY="My notes" run v1.2.3-rc.1 true
has "--prerelease=true"

name="a failed upload fails the job and does not touch the release"
if BODY="" FAIL=upload run v1.2.3 false; then echo "FAIL: $name"; exit 1; fi
hasnt "release edit"

name="an invalid prerelease value is refused"
if run v1.2.3 maybe; then echo "FAIL: $name"; exit 1; fi
[ ! -s "$CALLS" ]

echo "publish.sh: all tests passed"
