#!/usr/bin/env bash
# Publishes the GitHub release of a pushed tag (E01-007, ADR-0035):
#   scripts/release/publish.sh <tag> <version> <prerelease> <notes-file> <dist-dir>
#
# Without a release for the tag it creates one. When the maintainer made the tag by publishing
# a release on GitHub, it completes that release: the files are attached, an empty description
# gets the release notes, and the title and any text the maintainer wrote stay. Running it again
# replaces the files. Needs GH_TOKEN with `contents: write` and GH_REPO or a checkout.
set -euo pipefail

tag=${1:?tag}; version=${2:?version}; prerelease=${3:?true or false}
notes=${4:?notes file}; dist=${5:?dist dir}
[[ $prerelease == true || $prerelease == false ]] || { echo "::error::prerelease must be true or false" >&2; exit 1; }

# A failed lookup for another reason than "not found" ends in `create`, which refuses a
# release that exists, so nothing is overwritten by mistake.
if body=$(gh release view "$tag" --json body --jq .body); then
   echo "Release $tag exists; completing it"
   gh release upload "$tag" "$dist"/* --clobber
   flags=(--draft=false "--prerelease=$prerelease")
   [ -n "${body//[[:space:]]/}" ] || flags+=(--notes-file "$notes")
   gh release edit "$tag" "${flags[@]}"
else
   gh release create "$tag" "$dist"/* --verify-tag --title "RustAPEX $version" \
      --notes-file "$notes" "--prerelease=$prerelease"
fi
