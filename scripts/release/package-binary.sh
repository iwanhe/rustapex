#!/usr/bin/env bash
# Packages the `rustapex` binary of one target for a release (E01-007):
#   scripts/release/package-binary.sh <target> <version> <out-dir>
# Writes rustapex-<version>-<target>.tar.gz (.zip for Windows) with LICENSE and README.md,
# plus its .sha256.
set -euo pipefail

target=${1:?target}; version=${2:?version}; out=${3:?out dir}
root=$(cd "$(dirname "$0")/../.." && pwd)
name="rustapex-$version-$target"
exe=rustapex
[[ $target == *windows* ]] && exe=rustapex.exe

stage=$(mktemp -d)
mkdir -p "$stage/$name" "$out"
cp "$root/target/$target/release/$exe" "$stage/$name/"
cp "$root/LICENSE" "$root/README.md" "$stage/$name/"

if [[ $target == *windows* ]]; then
   archive="$name.zip"
   (cd "$stage" && 7z a -tzip -bd "$archive" "$name" > /dev/null)
else
   archive="$name.tar.gz"
   tar -C "$stage" -czf "$stage/$archive" "$name"
fi
mv "$stage/$archive" "$out/"
cd "$out"
if command -v sha256sum > /dev/null; then sha256sum "$archive" > "$archive.sha256"
else shasum -a 256 "$archive" > "$archive.sha256"; fi
cat "$archive.sha256"
