#!/bin/bash
# Adds a Mac download (.dmg) to a GitHub release that already exists, draft
# or published, and puts its line in the release's SHA256SUMS.txt (replacing
# any older .dmg). Used by the build workflows on GitHub:
#   bash packaging/attach-mac.sh <tag> <file.dmg>
# Needs the `gh` tool with GH_TOKEN (and GH_REPO) set.
set -euo pipefail
tag="$1"
dmg="$2"
name="$(basename "$dmg")"
work="$(mktemp -d)"

gh release upload "$tag" "$dmg" --clobber

# The checksums: keep the other files' lines, swap in this .dmg's.
if gh release view "$tag" --json assets --jq '.assets[].name' | grep -qx SHA256SUMS.txt; then
    gh release download "$tag" --pattern SHA256SUMS.txt --dir "$work"
else
    touch "$work/SHA256SUMS.txt"
fi
(cd "$(dirname "$dmg")" && sha256sum "$name") > "$work/mac.txt"
grep -v '\.dmg$' "$work/SHA256SUMS.txt" > "$work/others.txt" || true
mkdir -p "$work/new"
cat "$work/others.txt" "$work/mac.txt" | sort -k 2 > "$work/new/SHA256SUMS.txt"
cat "$work/new/SHA256SUMS.txt"
gh release upload "$tag" "$work/new/SHA256SUMS.txt" --clobber
echo "Added $name to $tag."
